//! OS notifications for events the user causes away from the
//! window — currently exactly one: the resident switching the
//! active preset via a hold-knob gesture (twist or KEY1..KEY3
//! jump). The resident owns the switch, so the resident is the one
//! process that notifies; the GUI never toasts a preset change (it
//! follows the new preset on screen, and a second notification for
//! the same switch would be noise).
//!
//! * Windows: a WinRT toast. A desktop (unpackaged) app can only
//!   toast under an AppUserModelID ([`APP_AUMID`]) that is
//!   registered with the shell. Installer installs get that from
//!   the Start Menu shortcut the installer writes. A portable-zip
//!   install has no installer, so at startup the resident
//!   registers the same id per-user in the registry instead
//!   (`HKCU\Software\Classes\AppUserModelId\…`, DisplayName +
//!   IconUri — see [`ensure_toast_registration`]); no Start Menu
//!   entry is ever created at runtime. The resident also sets
//!   the id for its own process before showing a toast. Whether
//!   Windows actually displays the toast for a registry-only
//!   registration is unverified on real hardware — if it does
//!   not, the remaining fallback is a custom popup window.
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

/// Registry key (under HKCU) that registers [`APP_AUMID`] for
/// installs without a Start Menu shortcut.
pub fn aumid_key() -> String {
    format!(r"HKCU\Software\Classes\AppUserModelId\{APP_AUMID}")
}

/// Whether the resident needs to (re)write the AUMID registration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegistrationAction {
    /// Current values are missing or stale — write them.
    Write,
    /// Current values already match — touch nothing.
    Skip,
}

/// Decide [`RegistrationAction`] from the values currently in the
/// registry versus the ones this install wants. Pure (the caller
/// supplies the registry facts) so the table is unit-tested off
/// Windows too.
///
/// * `desired_icon` is `None` when the shipped icon file is not on
///   disk; then only the display name is enforced and any existing
///   IconUri is left as it stands (there is no correct value to
///   put in its place).
/// * Icon paths compare the way Windows sees them: separators and
///   case do not matter, so a key written by an earlier start of
///   this same install reads as up to date.
pub fn registration_action(
    current_display: Option<&str>,
    current_icon: Option<&str>,
    desired_display: &str,
    desired_icon: Option<&str>,
) -> RegistrationAction {
    if current_display != Some(desired_display) {
        return RegistrationAction::Write;
    }
    if let Some(want) = desired_icon {
        let stale = match current_icon {
            Some(have) => !same_icon_path(have, want),
            None => true,
        };
        if stale {
            return RegistrationAction::Write;
        }
    }
    RegistrationAction::Skip
}

/// Icon path equality the way Windows sees it: separators and
/// case do not matter.
fn same_icon_path(a: &str, b: &str) -> bool {
    let norm = |p: &str| p.replace('\\', "/").trim_end_matches('/').to_string();
    norm(a).eq_ignore_ascii_case(&norm(b))
}

/// Extract a `REG_SZ` value from `reg query … /v <name>` output.
/// The line for a value looks like
/// `    DisplayName    REG_SZ    T1-Customizer`; the data is
/// everything after the type token, so paths containing spaces
/// survive intact.
pub fn parse_reg_sz(output: &str, value_name: &str) -> Option<String> {
    for line in output.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix(value_name) else {
            continue;
        };
        if !rest.starts_with(|c: char| c.is_whitespace()) {
            continue;
        }
        let Some(idx) = rest.find("REG_SZ") else {
            continue;
        };
        return Some(rest[idx + "REG_SZ".len()..].trim().to_string());
    }
    None
}

/// The icon file shipped with the app: `icons\app.ico` next to
/// the running exe (the layout the installer and the portable zip
/// both use). `None` when it is not there.
#[cfg(windows)]
fn shipped_icon_path() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let path = exe.parent()?.join("icons").join("app.ico");
    path.is_file().then_some(path)
}

/// Make sure this install can toast on Windows: if [`APP_AUMID`]
/// is not yet registered per-user (portable install), write the
/// registry key with the app's display name and icon path. No
/// Start Menu shortcut is created. Called once per resident
/// start; values that already match are not rewritten, and every
/// failure degrades to a log line (the toast attempts then fail
/// into the log as before). A no-op off Windows.
pub fn ensure_toast_registration() {
    #[cfg(windows)]
    {
        match register_aumid_windows() {
            Ok(outcome) => crate::state::log_line(&outcome),
            Err(err) => crate::state::log_line(&format!("toast registration failed: {err}")),
        }
    }
}

#[cfg(windows)]
fn reg(args: &[&str]) -> Result<std::process::Output, String> {
    use std::os::windows::process::CommandExt;
    // reg.exe is a console program: without CREATE_NO_WINDOW it
    // would flash a console window when spawned from the resident.
    std::process::Command::new("reg")
        .args(args)
        .creation_flags(windows::Win32::System::Threading::CREATE_NO_WINDOW.0)
        .output()
        .map_err(|err| format!("reg.exe: {err}"))
}

#[cfg(windows)]
fn reg_query_value(key: &str, name: &str) -> Option<String> {
    let output = reg(&["query", key, "/v", name]).ok()?;
    if !output.status.success() {
        return None;
    }
    parse_reg_sz(&String::from_utf8_lossy(&output.stdout), name)
}

#[cfg(windows)]
fn reg_add_value(key: &str, name: &str, data: &str) -> Result<(), String> {
    let output = reg(&["add", key, "/v", name, "/t", "REG_SZ", "/d", data, "/f"])?;
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

#[cfg(windows)]
fn register_aumid_windows() -> Result<String, String> {
    let key = aumid_key();
    let icon = shipped_icon_path();
    if icon.is_none() {
        crate::state::log_line(
            "toast registration: icons\\app.ico not found next to the exe; \
             registering the display name only",
        );
    }
    let desired_icon = icon.map(|p| p.to_string_lossy().into_owned());
    let current_display = reg_query_value(&key, "DisplayName");
    let current_icon = reg_query_value(&key, "IconUri");
    match registration_action(
        current_display.as_deref(),
        current_icon.as_deref(),
        TITLE,
        desired_icon.as_deref(),
    ) {
        RegistrationAction::Skip => Ok("toast registration already up to date".to_string()),
        RegistrationAction::Write => {
            reg_add_value(&key, "DisplayName", TITLE)?;
            if let Some(icon_uri) = &desired_icon {
                reg_add_value(&key, "IconUri", icon_uri)?;
            }
            Ok(format!("toast registration written: {key}"))
        }
    }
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
    // registered id (the installer's Start Menu shortcut, or the
    // registry key ensure_toast_registration writes).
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
    fn registration_writes_when_the_key_is_missing() {
        assert_eq!(
            registration_action(None, None, TITLE, Some(r"C:\app\icons\app.ico")),
            RegistrationAction::Write
        );
        assert_eq!(
            registration_action(None, None, TITLE, None),
            RegistrationAction::Write
        );
    }

    #[test]
    fn registration_skips_when_values_already_match() {
        assert_eq!(
            registration_action(
                Some(TITLE),
                Some(r"C:\app\icons\app.ico"),
                TITLE,
                Some(r"C:\app\icons\app.ico")
            ),
            RegistrationAction::Skip
        );
        // Same path, different separators/case: still up to date.
        assert_eq!(
            registration_action(
                Some(TITLE),
                Some("c:/APP/icons/app.ico"),
                TITLE,
                Some(r"C:\app\icons\app.ico")
            ),
            RegistrationAction::Skip
        );
        // No icon on disk: the display name alone decides.
        assert_eq!(
            registration_action(Some(TITLE), Some(r"D:\old\icons\app.ico"), TITLE, None),
            RegistrationAction::Skip
        );
    }

    #[test]
    fn registration_writes_when_values_are_stale() {
        // Display name drifted.
        assert_eq!(
            registration_action(
                Some("Other App"),
                Some(r"C:\app\icons\app.ico"),
                TITLE,
                Some(r"C:\app\icons\app.ico")
            ),
            RegistrationAction::Write
        );
        // Portable folder moved: IconUri points at the old place.
        assert_eq!(
            registration_action(
                Some(TITLE),
                Some(r"D:\old\icons\app.ico"),
                TITLE,
                Some(r"E:\new\icons\app.ico")
            ),
            RegistrationAction::Write
        );
        // IconUri missing entirely.
        assert_eq!(
            registration_action(Some(TITLE), None, TITLE, Some(r"C:\app\icons\app.ico")),
            RegistrationAction::Write
        );
    }

    #[test]
    fn reg_sz_values_parse_out_of_query_output() {
        let out = "\r\nHKEY_CURRENT_USER\\Software\\Classes\\AppUserModelId\\AppWizzKai.T1Customizer\r\n    DisplayName    REG_SZ    T1-Customizer\r\n    IconUri    REG_SZ    C:\\Users\\A B\\t1\\icons\\app.ico\r\n";
        assert_eq!(parse_reg_sz(out, "DisplayName").as_deref(), Some(TITLE));
        assert_eq!(
            parse_reg_sz(out, "IconUri").as_deref(),
            Some(r"C:\Users\A B\t1\icons\app.ico")
        );
        assert_eq!(parse_reg_sz(out, "Missing"), None);
        assert_eq!(parse_reg_sz("", "DisplayName"), None);
    }

    #[test]
    fn aumid_key_names_the_app_id() {
        assert_eq!(
            aumid_key(),
            r"HKCU\Software\Classes\AppUserModelId\AppWizzKai.T1Customizer"
        );
    }

    #[test]
    fn toast_xml_escapes_text() {
        let xml = toast_xml("A & B", "<x> \"q\"");
        assert!(xml.contains("<text>A &amp; B</text>"));
        assert!(xml.contains("<text>&lt;x&gt; &quot;q&quot;</text>"));
        assert!(xml.starts_with("<toast>"));
    }
}
