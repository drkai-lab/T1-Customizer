//! Hold-and-twist preset switching for the dial, and the preset →
//! LED-effect mapping.
//!
//! The gesture decision lives here, away from the resident's event
//! loop, so it can be unit-tested: the resident feeds knob press and
//! rotation events in and gets preset steps and tap notifications
//! out. One rotation event is one step, matching the granularity the
//! volume handling already uses (direction only, magnitude ignored).
//!
//! A second gesture feeds the same tracker: while the knob is held,
//! a KEY1..KEY3 press jumps straight to that preset (`key_jump`).
//! The tracker is source-agnostic about how the resident recognised
//! the physical key — in practice only the sentinel interception
//! (shared with pair chords) can, because the T1 sends nothing but
//! its burned combos, so a physical key is identifiable (and its
//! output suppressible) only while it carries a sentinel. KEY1..KEY3
//! carry one while pair mode has them in a pair, or while the
//! dedicated preset-jump toggle (`preset_jump.enabled`) is on. See
//! docs/preset-gesture.md.
//!
//! Why LED *effects* and not the colours this feature was requested
//! with (preset 1 red, 2 blue, 3 green): the vendor protocol has no
//! colour command at all. The LED report (`protocol::led_report`) is
//! `[0xB0, (layer << 4) | 8, mode]` — a firmware effect preset is the
//! only thing it carries, and the effect is stored per layer on the
//! device. The byte-verified reconstruction of the vendor app
//! (jgt87/Macropad `PROTOCOL.md`, "LED backlight") states it
//! outright: "There is no colour/brightness/per-LED command." The
//! firmware effects are 0 = off, 1 = one LED steady (fixed white),
//! 2 = colour-cycle chase across all LEDs, 3 = pulse/breathing
//! frozen on the cycle's current colour. Arbitrary or per-key RGB
//! would require custom firmware. So each preset gets a distinct
//! effect instead of a colour.
//!
//! Which effect belongs to which preset is the user's pick, in the
//! app's own LED names: preset 1 = Static (the steady effect,
//! mode 1), preset 2 = Breathing (mode 3), preset 3 = Wave (mode 2 —
//! the firmware's colour-cycle chase, which the app's LED naming
//! has always called "Wave"). All three are plain firmware effects:
//! the resident applies the active preset's effect at startup and
//! on every switch, and the firmware runs it from there (breathing
//! and the chase are cyclic by definition; static is steady). There
//! is no host-driven LED animation anymore — the earlier preset-1
//! blink loop was removed when preset 1 became plain Static.

use serde_json::Value;

use crate::settings::Settings;

pub const PRESET_COUNT: u8 = 3;

/// The app's current preset (1..=3): the persisted `layer` setting
/// the GUI's preset tabs also read and write, so the gesture, the
/// GUI and the device all agree on one value.
pub fn active_preset(settings: &Settings) -> u8 {
    settings
        .get("layer")
        .and_then(Value::as_i64)
        .unwrap_or(1)
        .clamp(1, i64::from(PRESET_COUNT)) as u8
}

/// LED effect mode written for a preset, in the app's LED names:
/// preset 1 = Static (firmware steady, mode 1), preset 2 =
/// Breathing (mode 3), preset 3 = Wave (the firmware's colour-cycle
/// chase, mode 2). See the module docs for why these are effects,
/// not the requested red/blue/green.
pub fn preset_led_mode(preset: u8) -> u8 {
    match preset.clamp(1, PRESET_COUNT) {
        2 => 3,
        3 => 2,
        _ => 1,
    }
}

/// Short name of a preset's LED pattern, for logs, in the same
/// names the mapping above uses.
pub fn preset_led_effect(preset: u8) -> &'static str {
    match preset.clamp(1, PRESET_COUNT) {
        2 => "breathing",
        3 => "wave",
        _ => "static",
    }
}

/// Outcome of releasing the knob.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Release {
    /// Not held (no matching press was seen); nothing to do.
    NotHeld,
    /// Held and acted on (twisted, or a KEY1..KEY3 jump): the press
    /// was consumed by a preset gesture and must not also cycle the
    /// volume mode.
    Acted,
    /// Held and released without any gesture action: a plain tap,
    /// which keeps its historic meaning (cycle the volume mode).
    Tap,
}

/// Hold-and-gesture state for one dial. The resident's input model
/// has a single dial (one learned push code, one set of rotate
/// codes), so a single tracker covers every knob the OS reports
/// that way.
#[derive(Clone, Debug)]
pub struct PresetGesture {
    preset: u8,
    held: bool,
    acted: bool,
}

impl PresetGesture {
    pub fn new(preset: u8) -> Self {
        Self {
            preset: preset.clamp(1, PRESET_COUNT),
            held: false,
            acted: false,
        }
    }

    pub fn preset(&self) -> u8 {
        self.preset
    }

    pub fn is_held(&self) -> bool {
        self.held
    }

    /// Re-sync the tracked preset from settings (the GUI preset tabs
    /// write the same `layer` value). Held/acted state survives, so
    /// a settings reload mid-hold does not lose the gesture.
    pub fn sync_preset(&mut self, preset: u8) {
        self.preset = preset.clamp(1, PRESET_COUNT);
    }

    pub fn press_down(&mut self) {
        if !self.held {
            self.held = true;
            self.acted = false;
        }
    }

    /// One rotation event while held: step the preset (positive →
    /// next, negative → previous, wrapping within 1..=3) and return
    /// the new preset. When not held (or the event carries no
    /// movement), returns None and changes nothing, so plain rotation
    /// keeps driving the volume.
    pub fn rotate(&mut self, value: i32) -> Option<u8> {
        if !self.held || value == 0 {
            return None;
        }
        self.acted = true;
        self.preset = if value > 0 {
            self.preset % PRESET_COUNT + 1
        } else if self.preset <= 1 {
            PRESET_COUNT
        } else {
            self.preset - 1
        };
        Some(self.preset)
    }

    /// One KEY1..KEY3 press while held: jump straight to that
    /// preset and return it. Returns None — and changes nothing —
    /// when not held or when the key is outside 1..=3 (KEY4..KEY6
    /// keep their normal behaviour while held). A press on the
    /// already-active preset also returns None (there is nothing to
    /// switch), but any in-range press while held counts as a
    /// gesture action either way: the press was consumed, so the
    /// release must not read as a tap. Repeated presses while held
    /// keep jumping.
    pub fn key_jump(&mut self, key: u8) -> Option<u8> {
        if !self.held || !(1..=PRESET_COUNT).contains(&key) {
            return None;
        }
        self.acted = true;
        if key == self.preset {
            return None;
        }
        self.preset = key;
        Some(key)
    }

    pub fn press_up(&mut self) -> Release {
        if !self.held {
            return Release::NotHeld;
        }
        self.held = false;
        if self.acted {
            self.acted = false;
            Release::Acted
        } else {
            Release::Tap
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn plain_tap_is_a_tap() {
        let mut gesture = PresetGesture::new(1);
        gesture.press_down();
        assert_eq!(gesture.press_up(), Release::Tap);
        assert_eq!(gesture.preset(), 1);
    }

    #[test]
    fn release_without_press_is_not_held() {
        let mut gesture = PresetGesture::new(2);
        assert_eq!(gesture.press_up(), Release::NotHeld);
    }

    #[test]
    fn twist_steps_and_consumes_the_press() {
        let mut gesture = PresetGesture::new(1);
        gesture.press_down();
        assert_eq!(gesture.rotate(1), Some(2));
        // The release after a twist must not read as a tap (which
        // would also cycle the volume mode).
        assert_eq!(gesture.press_up(), Release::Acted);
        assert_eq!(gesture.preset(), 2);
    }

    #[test]
    fn rotation_without_hold_does_not_step() {
        let mut gesture = PresetGesture::new(1);
        assert_eq!(gesture.rotate(1), None);
        assert_eq!(gesture.rotate(-1), None);
        assert_eq!(gesture.preset(), 1);
        // And a later plain press is still a tap.
        gesture.press_down();
        assert_eq!(gesture.press_up(), Release::Tap);
    }

    #[test]
    fn steps_wrap_around_both_ends() {
        let mut gesture = PresetGesture::new(3);
        gesture.press_down();
        assert_eq!(gesture.rotate(1), Some(1), "3 + right wraps to 1");
        assert_eq!(gesture.rotate(-1), Some(3), "1 + left wraps to 3");
        assert_eq!(gesture.rotate(-1), Some(2));
        assert_eq!(gesture.press_up(), Release::Acted);
    }

    #[test]
    fn each_detent_event_is_one_step() {
        let mut gesture = PresetGesture::new(1);
        gesture.press_down();
        assert_eq!(gesture.rotate(1), Some(2));
        assert_eq!(gesture.rotate(1), Some(3));
        assert_eq!(gesture.rotate(1), Some(1));
        assert_eq!(gesture.rotate(-1), Some(3));
        gesture.press_up();
        // A fresh hold starts un-twisted again.
        gesture.press_down();
        assert_eq!(gesture.press_up(), Release::Tap);
    }

    #[test]
    fn held_key_press_jumps_straight_to_that_preset() {
        let mut gesture = PresetGesture::new(2);
        gesture.press_down();
        assert_eq!(gesture.key_jump(1), Some(1));
        assert_eq!(gesture.key_jump(3), Some(3));
        assert_eq!(gesture.key_jump(2), Some(2));
        assert_eq!(gesture.preset(), 2);
        // The jumps consumed the press: the release is not a tap.
        assert_eq!(gesture.press_up(), Release::Acted);
    }

    #[test]
    fn key_jump_to_the_current_preset_still_consumes_the_press() {
        let mut gesture = PresetGesture::new(2);
        gesture.press_down();
        assert_eq!(gesture.key_jump(2), None, "already there: no switch");
        // But the key press was a gesture action, so the release
        // must not cycle the volume mode as a tap.
        assert_eq!(gesture.press_up(), Release::Acted);
        assert_eq!(gesture.preset(), 2);
    }

    #[test]
    fn key_jump_needs_the_hold_and_a_key_in_range() {
        let mut gesture = PresetGesture::new(1);
        assert_eq!(gesture.key_jump(2), None, "not held: no jump");
        assert_eq!(gesture.preset(), 1);
        gesture.press_down();
        for key in [0, 4, 5, 6] {
            assert_eq!(gesture.key_jump(key), None, "KEY{key} has no jump");
        }
        assert_eq!(gesture.preset(), 1);
        // Out-of-range presses are not gesture actions: a release
        // after only those is still a plain tap.
        assert_eq!(gesture.press_up(), Release::Tap);
    }

    #[test]
    fn jump_then_twist_steps_from_the_new_preset() {
        let mut gesture = PresetGesture::new(1);
        gesture.press_down();
        assert_eq!(gesture.key_jump(3), Some(3));
        assert_eq!(gesture.rotate(1), Some(1), "twist wraps from 3");
        assert_eq!(gesture.key_jump(2), Some(2));
        assert_eq!(gesture.press_up(), Release::Acted);
        // A fresh hold starts un-acted again.
        gesture.press_down();
        assert_eq!(gesture.press_up(), Release::Tap);
    }

    #[test]
    fn sync_preset_keeps_hold_state() {
        let mut gesture = PresetGesture::new(1);
        gesture.press_down();
        gesture.sync_preset(2);
        assert!(gesture.is_held());
        assert_eq!(gesture.rotate(1), Some(3));
        assert_eq!(gesture.press_up(), Release::Acted);
    }

    #[test]
    fn active_preset_reads_the_layer_setting() {
        let mut settings = Settings::new();
        assert_eq!(active_preset(&settings), 1, "missing layer means 1");
        settings.insert("layer".into(), json!(2));
        assert_eq!(active_preset(&settings), 2);
        settings.insert("layer".into(), json!(9));
        assert_eq!(active_preset(&settings), 3, "clamped to the top preset");
        settings.insert("layer".into(), json!(0));
        assert_eq!(active_preset(&settings), 1, "clamped to the first preset");
    }

    #[test]
    fn preset_led_modes_follow_the_static_breathing_wave_mapping() {
        // The user's mapping, in the app's LED names: preset 1 =
        // Static (firmware steady), 2 = Breathing, 3 = Wave (the
        // firmware's colour-cycle chase).
        assert_eq!(preset_led_mode(1), 1, "Static is the steady effect");
        assert_eq!(preset_led_mode(2), 3, "Breathing is mode 3");
        assert_eq!(preset_led_mode(3), 2, "Wave is the chase, mode 2");
        assert_eq!(preset_led_effect(1), "static");
        assert_eq!(preset_led_effect(2), "breathing");
        assert_eq!(preset_led_effect(3), "wave");
        // Out-of-range presets clamp to the ends, like the gesture.
        assert_eq!(preset_led_mode(0), 1);
        assert_eq!(preset_led_mode(9), 2);
        assert_eq!(preset_led_effect(0), "static");
        assert_eq!(preset_led_effect(9), "wave");
    }
}
