//! Automatic control of the resident monitor (待受).
//!
//! Some features only work while `t1-keyboard-config --monitor` runs:
//! the dial's volume / mode handling, the hold-knob preset gestures,
//! the preset-jump toggle and pair chords. Nobody should have to start
//! that process by hand, so the GUI keeps it in step with the settings:
//!
//! * a needed feature is on  -> the monitor is started (once; the
//!   monitor itself refuses a second instance, see
//!   `state::acquire_resident_lock`) and registered to start at login
//!   (`autostart`);
//! * every such feature is off -> the monitor is stopped and the login
//!   entry removed.
//!
//! The monitor reports what stops a feature from working (no
//! `/dev/uinput` access, no T1, ...) through a small status file
//! (`monitor_status.json` in the state dir) so the GUI can show the
//! cause and the fix instead of a silent failure.

use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value, json};

use crate::settings::Settings;
use crate::{autostart, pair_chord, resident, state};

/// Fault codes the monitor reports and the GUI explains.
pub mod code {
    /// No T1 input device is present.
    pub const NO_DEVICE: &str = "no_device";
    /// The T1's input nodes exist but cannot be opened (Linux: input group).
    pub const INPUT_PERMISSION: &str = "input_permission";
    /// `/dev/uinput` is missing or not writable (Linux).
    pub const UINPUT: &str = "uinput";
    /// The T1's input nodes cannot be grabbed (another program holds them).
    pub const GRAB: &str = "grab";
    /// The Windows keyboard hook / raw input could not be installed.
    pub const HOOK: &str = "hook";
    /// `wpctl` is missing, so the dial cannot change the volume (Linux).
    pub const AUDIO: &str = "audio";
    /// The monitor process could not be started.
    pub const SPAWN: &str = "spawn";
    /// The monitor process started but exited right away.
    pub const EXITED: &str = "exited";
}

/// Presentation order of simultaneous faults (most blocking first).
const PRIORITY: &[&str] = &[
    code::NO_DEVICE,
    code::INPUT_PERMISSION,
    code::UINPUT,
    code::GRAB,
    code::HOOK,
    code::AUDIO,
    code::SPAWN,
    code::EXITED,
];

const STATUS_FILE: &str = "monitor_status.json";

/// How long to wait before starting the monitor again after an
/// attempt that did not end with it running.
const RETRY_GAP: Duration = Duration::from_secs(30);
/// A freshly spawned monitor that is still not running after this long
/// is reported as having exited.
const SPAWN_GRACE: Duration = Duration::from_secs(6);
/// How long a "is it running" answer is reused (the check can spawn
/// `pgrep`, and the GUI asks every frame).
const RUNNING_CACHE: Duration = Duration::from_secs(1);

/// What keeps the monitor needed under a given configuration.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Needs {
    /// The dial press cycles the volume mode (the default): rotation
    /// changes the OS volume and the hold-knob preset gestures work.
    pub dial: bool,
    /// Hold knob + KEY1..KEY3 preset jump toggle.
    pub preset_jump: bool,
    /// Pair-chord (pair press) mode.
    pub chords: bool,
}

impl Needs {
    pub fn any(self) -> bool {
        self.dial || self.preset_jump || self.chords
    }
}

/// The monitor-backed features the settings turn on. Key assignment
/// mode for the knob (`dial.press_action = "key"`) is the only way to
/// have the dial need no monitor: the knob is then plain keys burned
/// into the device.
pub fn needs(settings: &Settings) -> Needs {
    Needs {
        dial: resident::press_action(settings) == resident::PressAction::Cycle,
        preset_jump: pair_chord::jump_enabled(settings),
        chords: pair_chord::chords_enabled(settings),
    }
}

/// One thing that stops a feature from working, with a detail line
/// (an OS error, a device path, ...).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fault {
    pub code: String,
    pub detail: String,
}

impl Fault {
    pub fn new(code: &str, detail: &str) -> Self {
        Self {
            code: code.to_string(),
            detail: detail.to_string(),
        }
    }
}

fn priority(code: &str) -> usize {
    PRIORITY
        .iter()
        .position(|c| *c == code)
        .unwrap_or(PRIORITY.len())
}

/// Order faults most-blocking first (stable for equal priority).
pub fn sort_faults(faults: &mut [Fault]) {
    faults.sort_by_key(|f| priority(&f.code));
}

/// The JSON the monitor writes for the GUI.
pub fn status_json(pid: u32, faults: &[Fault]) -> Value {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    json!({
        "pid": pid,
        "time": stamp,
        "faults": faults
            .iter()
            .map(|f| json!({ "code": f.code, "detail": f.detail }))
            .collect::<Vec<_>>(),
    })
}

/// Parse the status file back into `(pid, faults)`.
pub fn parse_status(map: &Map<String, Value>) -> Option<(u32, Vec<Fault>)> {
    let pid = u32::try_from(map.get("pid")?.as_u64()?).ok()?;
    let mut faults = Vec::new();
    for item in map.get("faults").and_then(Value::as_array)? {
        let code = item.get("code").and_then(Value::as_str)?;
        let detail = item.get("detail").and_then(Value::as_str).unwrap_or("");
        faults.push(Fault::new(code, detail));
    }
    sort_faults(&mut faults);
    Some((pid, faults))
}

// ---------------------------------------------------------------------
// Monitor side: faults the running monitor reports.

static HEALTH: Mutex<Vec<Fault>> = Mutex::new(Vec::new());

fn publish(faults: &[Fault]) {
    let _ = state::write_state(STATUS_FILE, &status_json(std::process::id(), faults));
}

/// Monitor start: forget old faults and publish a clean status for
/// this process.
pub fn reset() {
    if let Ok(mut faults) = HEALTH.lock() {
        faults.clear();
        publish(&faults);
    }
}

/// Report (or update) a fault. Returns true when it is new or its
/// detail changed, so the caller can log it exactly once.
pub fn set_fault(code: &str, detail: &str) -> bool {
    let Ok(mut faults) = HEALTH.lock() else {
        return false;
    };
    match faults.iter_mut().find(|f| f.code == code) {
        Some(existing) if existing.detail == detail => return false,
        Some(existing) => existing.detail = detail.to_string(),
        None => faults.push(Fault::new(code, detail)),
    }
    sort_faults(&mut faults);
    publish(&faults);
    true
}

/// Clear a fault that no longer applies. Returns true if it was set.
pub fn clear_fault(code: &str) -> bool {
    let Ok(mut faults) = HEALTH.lock() else {
        return false;
    };
    let before = faults.len();
    faults.retain(|f| f.code != code);
    if faults.len() == before {
        return false;
    }
    publish(&faults);
    true
}

/// The status file, when it was written by `pid`.
pub fn read_faults_for(pid: u32) -> Vec<Fault> {
    state::read_state(STATUS_FILE)
        .and_then(|map| parse_status(&map))
        .filter(|(written_by, _)| *written_by == pid)
        .map(|(_, faults)| faults)
        .unwrap_or_default()
}

// ---------------------------------------------------------------------
// GUI side: keep the monitor in step with the settings.

/// What `Controller::status` reports for the GUI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// The monitor is running; the faults (possibly none) are things
    /// that stop some feature from working.
    Running(Vec<Fault>),
    Stopped(StopReason),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StopReason {
    /// No monitor-backed feature is on.
    NotNeeded,
    /// A feature needs it and it is being started.
    Starting,
    /// It could not be started or exited right away.
    Failed(Fault),
}

/// What to do about the monitor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Start,
    Stop,
    Nothing,
}

/// Pure decision: start when needed and not running (unless an
/// attempt was made too recently and this is not a forced check),
/// stop when running but not needed.
pub fn decide(need: bool, running: bool, throttled: bool) -> Action {
    match (need, running) {
        (true, false) if !throttled => Action::Start,
        (false, true) => Action::Stop,
        _ => Action::Nothing,
    }
}

/// Pure status derivation.
pub fn derive_status(
    need: bool,
    running: bool,
    faults_of_running: Vec<Fault>,
    start_failure: Option<Fault>,
) -> Status {
    if running {
        Status::Running(faults_of_running)
    } else if !need {
        Status::Stopped(StopReason::NotNeeded)
    } else if let Some(fault) = start_failure {
        Status::Stopped(StopReason::Failed(fault))
    } else {
        Status::Stopped(StopReason::Starting)
    }
}

pub struct Controller {
    /// False in screenshot / test runs: nothing is started or
    /// registered.
    active: bool,
    needs: Needs,
    last_try: Option<Instant>,
    spawned_at: Option<Instant>,
    start_failure: Option<Fault>,
    autostart_state: Option<bool>,
    autostart_error: Option<String>,
    autostart_try: Option<Instant>,
    running_cache: Option<(Instant, bool)>,
}

impl Controller {
    pub fn new(active: bool) -> Self {
        Self {
            active,
            needs: Needs::default(),
            last_try: None,
            spawned_at: None,
            start_failure: None,
            autostart_state: None,
            autostart_error: None,
            autostart_try: None,
            running_cache: None,
        }
    }

    pub fn needs(&self) -> Needs {
        self.needs
    }

    /// Why the login entry could not be written, if it could not.
    pub fn autostart_error(&self) -> Option<&str> {
        self.autostart_error.as_deref()
    }

    fn running(&mut self) -> bool {
        if let Some((at, value)) = self.running_cache
            && at.elapsed() < RUNNING_CACHE
        {
            return value;
        }
        let value = state::monitor_is_running();
        self.running_cache = Some((Instant::now(), value));
        value
    }

    /// Bring the monitor and the login entry in line with `settings`.
    /// Call after settings change (`force`: do not wait out the retry
    /// gap) and periodically (not forced). Cheap when nothing is to do.
    pub fn sync(&mut self, settings: &Settings, force: bool) {
        self.needs = needs(settings);
        if !self.active {
            return;
        }
        let need = self.needs.any();

        // Login entry. Retried after the gap when writing failed.
        if self.autostart_state != Some(need) {
            let due = force
                || self
                    .autostart_try
                    .is_none_or(|at| at.elapsed() >= RETRY_GAP);
            if due {
                self.autostart_try = Some(Instant::now());
                match autostart::sync(need) {
                    Ok(()) => {
                        self.autostart_state = Some(need);
                        self.autostart_error = None;
                    }
                    Err(err) => {
                        state::log_line(&format!("autostart sync failed: {err}"));
                        self.autostart_error = Some(err);
                    }
                }
            }
        }

        // The process.
        let running = self.running();
        let throttled = !force && self.last_try.is_some_and(|at| at.elapsed() < RETRY_GAP);
        match decide(need, running, throttled) {
            Action::Start => {
                self.last_try = Some(Instant::now());
                match resident::start_monitor_process() {
                    Ok(()) => {
                        self.spawned_at = Some(Instant::now());
                        self.start_failure = None;
                    }
                    Err(err) => {
                        state::log_line(&format!("monitor start failed: {err}"));
                        self.spawned_at = None;
                        self.start_failure = Some(Fault::new(code::SPAWN, &err));
                    }
                }
                self.running_cache = None;
            }
            Action::Stop => {
                resident::stop_monitor_process();
                self.running_cache = None;
                self.start_failure = None;
                self.spawned_at = None;
            }
            Action::Nothing => {}
        }
        if running {
            self.start_failure = None;
            self.spawned_at = None;
        } else if need
            && self.start_failure.is_none()
            && self
                .spawned_at
                .is_some_and(|at| at.elapsed() >= SPAWN_GRACE)
        {
            self.start_failure = Some(Fault::new(
                code::EXITED,
                &crate::paths::log_file().display().to_string(),
            ));
            self.spawned_at = None;
        }
    }

    /// The monitor's current status for display.
    pub fn status(&mut self) -> Status {
        let running = self.running();
        let faults = if running {
            state::read_pid().map(read_faults_for).unwrap_or_default()
        } else {
            Vec::new()
        };
        derive_status(
            self.needs.any(),
            running,
            faults,
            self.start_failure.clone(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn settings_with(press: Option<&str>, jump: bool, chords: bool) -> Settings {
        let mut settings = Settings::new();
        if let Some(press) = press {
            settings.insert("dial".into(), json!({ "press_action": press }));
        }
        if jump {
            pair_chord::set_jump_enabled(&mut settings, true);
        }
        if chords {
            pair_chord::set_enabled(&mut settings, true);
        }
        settings
    }

    #[test]
    fn default_settings_need_the_monitor_for_the_dial() {
        let n = needs(&settings_with(None, false, false));
        assert!(n.dial && !n.preset_jump && !n.chords);
        assert!(n.any());
        assert!(needs(&settings_with(Some("cycle"), false, false)).any());
    }

    #[test]
    fn key_mode_with_every_toggle_off_needs_nothing() {
        let n = needs(&settings_with(Some("key"), false, false));
        assert_eq!(n, Needs::default());
        assert!(!n.any());
    }

    #[test]
    fn each_toggle_alone_needs_the_monitor_even_in_key_mode() {
        let jump = needs(&settings_with(Some("key"), true, false));
        assert!(jump.preset_jump && jump.any() && !jump.dial);
        let chords = needs(&settings_with(Some("key"), false, true));
        assert!(chords.chords && chords.any() && !chords.dial);
    }

    #[test]
    fn decide_starts_stops_and_leaves_alone() {
        assert_eq!(decide(true, false, false), Action::Start);
        assert_eq!(decide(true, false, true), Action::Nothing, "retry gap");
        assert_eq!(decide(true, true, false), Action::Nothing, "no second one");
        assert_eq!(decide(true, true, true), Action::Nothing);
        assert_eq!(decide(false, true, false), Action::Stop);
        assert_eq!(
            decide(false, true, true),
            Action::Stop,
            "stop is never throttled"
        );
        assert_eq!(decide(false, false, false), Action::Nothing);
    }

    #[test]
    fn status_derivation_covers_every_state() {
        let fault = Fault::new(code::UINPUT, "denied");
        assert_eq!(
            derive_status(true, true, vec![fault.clone()], None),
            Status::Running(vec![fault.clone()])
        );
        assert_eq!(
            derive_status(false, false, vec![], Some(fault.clone())),
            Status::Stopped(StopReason::NotNeeded),
            "features off wins over an old failure"
        );
        assert_eq!(
            derive_status(true, false, vec![], None),
            Status::Stopped(StopReason::Starting)
        );
        assert_eq!(
            derive_status(true, false, vec![], Some(fault.clone())),
            Status::Stopped(StopReason::Failed(fault))
        );
    }

    #[test]
    fn faults_sort_most_blocking_first() {
        let mut faults = vec![
            Fault::new(code::AUDIO, "wpctl"),
            Fault::new(code::UINPUT, "denied"),
            Fault::new("something_new", ""),
            Fault::new(code::NO_DEVICE, ""),
        ];
        sort_faults(&mut faults);
        let order: Vec<&str> = faults.iter().map(|f| f.code.as_str()).collect();
        assert_eq!(order, ["no_device", "uinput", "audio", "something_new"]);
    }

    #[test]
    fn status_file_round_trips() {
        let faults = vec![
            Fault::new(code::UINPUT, "Permission denied (os error 13)"),
            Fault::new(code::AUDIO, "wpctl not found"),
        ];
        let value = status_json(4242, &faults);
        let map = value.as_object().unwrap().clone();
        let (pid, parsed) = parse_status(&map).unwrap();
        assert_eq!(pid, 4242);
        assert_eq!(parsed, faults);
        // A clean status has an empty list, not a missing one.
        let clean = status_json(7, &[]).as_object().unwrap().clone();
        assert_eq!(parse_status(&clean), Some((7, Vec::new())));
        // Garbage is rejected rather than guessed at.
        let bad = json!({ "faults": [] }).as_object().unwrap().clone();
        assert_eq!(parse_status(&bad), None);
    }
}
