//! OS notifications for events the user causes away from the
//! window — currently exactly one: the resident switching the
//! active preset via a hold-knob gesture (twist or KEY1..KEY3
//! jump). The resident owns the switch, so the resident is the one
//! process that notifies; the GUI never toasts a preset change (it
//! follows the new preset on screen, and a second notification for
//! the same switch would be noise).
//!
//! * Windows: a WinRT toast. Desktop (unpackaged) apps can only
//!   toast under an AppUserModelID that a Start Menu shortcut
//!   carries; the installer writes ours ([`APP_AUMID`]) into its
//!   shortcut, and the resident sets the same id for its process.
//!   A portable-zip install has no such shortcut, so the toast
//!   silently cannot appear there — the failure is logged instead.
//! * Linux: `notify-send` when it is on PATH (fire-and-forget).
//! * macOS: nothing (the resident's log line is all there is),
//!   like the other macOS gaps.

use crate::preset_gesture::PRESET_COUNT;

/// AppUserModelID shared by the installer's Start Menu shortcut
/// and the resident process. The two must match exactly or Windows
/// refuses the toast.
pub const APP_AUMID: &str = "AppWizzKai.T1Customizer";

/// Title shown on the notification. The product name in every
/// language, like the tray tooltip.
const TITLE: &str = "T1-Customizer";

/// The notification text for a switch to `preset`, in the UI
/// language (`settings["lang"]`, normalised the same way the GUI
/// normalises it; anything unknown is Japanese). Short by design:
/// it is read at a glance while the hand is still on the knob.
pub fn preset_switch_message(lang: &str, preset: u8) -> String {
    let preset = preset.clamp(1, PRESET_COUNT);
    match crate::gui::i18n::ui_lang(Some(lang)) {
        "en" => format!("Switched to preset {preset}"),
        "ko" => format!("프리셋 {preset}으로 전환되었습니다"),
        _ => format!("プリセット{preset}に切り替わりました"),
    }
}

/// Escape text for embedding in the toast XML.
fn escape_xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

/// The toast document: title line plus the message line.
pub fn toast_xml(title: &str, message: &str) -> String {
    format!(
        "<toast><visual><binding template=\"ToastGeneric\">\
         <text>{}</text><text>{}</text>\
         </binding></visual></toast>",
        escape_xml(title),
        escape_xml(message)
    )
}

/// Tell the user the active preset just switched to `preset`.
/// Called by the resident on gesture switches only (never at
/// startup, where the persisted preset is merely re-applied, and
/// never for GUI preset clicks, which the user can already see).
/// Best-effort on every platform: a failure is logged, never
/// propagated — a notification must not break the switch.
pub fn preset_switched(lang: &str, preset: u8) {
    let message = preset_switch_message(lang, preset);
    show_toast(&message);
}

#[cfg(windows)]
fn show_toast(message: &str) {
    if let Err(err) = show_toast_windows(message) {
        crate::state::log_line(&format!("preset notification failed: {err}"));
    }
}

#[cfg(windows)]
fn show_toast_windows(message: &str) -> windows::core::Result<()> {
    use std::sync::Once;
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
    use windows::core::HSTRING;

    // The process-wide AppUserModelID, set once: it must match the
    // id the installer wrote into the Start Menu shortcut.
    static AUMID: Once = Once::new();
    AUMID.call_once(|| unsafe {
        let id: Vec<u16> = APP_AUMID.encode_utf16().chain([0]).collect();
        let _ = windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(
            windows::core::PCWSTR(id.as_ptr()),
        );
    });
    // WinRT activation needs COM on this thread. The monitor loop
    // thread has none of its own; RPC_E_CHANGED_MODE (someone else
    // picked the other apartment) is fine and ignored.
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_MULTITHREADED,
        );
    }
    let xml = XmlDocument::new()?;
    xml.LoadXml(&HSTRING::from(toast_xml(TITLE, message)))?;
    let toast = ToastNotification::CreateToastNotification(&xml)?;
    let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_AUMID))?;
    notifier.Show(&toast)?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn show_toast(message: &str) {
    // Fire-and-forget: a missing notify-send (or a session with no
    // notification daemon) just means no toast; the switch itself
    // is already logged by the resident.
    let _ = std::process::Command::new("notify-send")
        .args(["--app-name", TITLE, TITLE, message])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

#[cfg(not(any(windows, target_os = "linux")))]
fn show_toast(_message: &str) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_names_the_preset_in_each_language() {
        assert_eq!(
            preset_switch_message("ja", 2),
            "プリセット2に切り替わりました"
        );
        assert_eq!(preset_switch_message("en", 1), "Switched to preset 1");
        assert_eq!(
            preset_switch_message("ko", 3),
            "프리셋 3으로 전환되었습니다"
        );
    }

    #[test]
    fn message_defaults_to_japanese_and_clamps_the_preset() {
        assert_eq!(
            preset_switch_message("", 2),
            "プリセット2に切り替わりました"
        );
        assert_eq!(
            preset_switch_message("fr", 2),
            "プリセット2に切り替わりました"
        );
        assert_eq!(preset_switch_message("en", 0), "Switched to preset 1");
        assert_eq!(preset_switch_message("en", 9), "Switched to preset 3");
    }

    #[test]
    fn toast_xml_escapes_text() {
        let xml = toast_xml("A & B", "<x> \"q\"");
        assert!(xml.contains("<text>A &amp; B</text>"));
        assert!(xml.contains("<text>&lt;x&gt; &quot;q&quot;</text>"));
        assert!(xml.starts_with("<toast>"));
    }
}
