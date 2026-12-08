//! Start-at-login registration for the resident monitor.
//!
//! While any monitor-backed feature is on, the monitor (`--monitor`)
//! is registered to start when the user logs in, so the feature keeps
//! working without opening the app first. When every such feature is
//! off the registration is removed again.
//!
//! * Windows: a value under `HKCU\Software\Microsoft\Windows\
//!   CurrentVersion\Run` (written with `reg.exe`, the same way the
//!   installer registers its own autostart). It points at the GUI exe
//!   when one sits next to the running exe, so no console window
//!   appears at login.
//! * Linux: `~/.config/autostart/t1-customizer-monitor.desktop`
//!   (`$XDG_CONFIG_HOME` is honoured).
//! * macOS: not supported; `sync` is a no-op.
//!
//! The entry never touches the installer's own "start the GUI at
//! logon" value (`T1-Customizer`); this one is `T1-Customizer-Monitor`.

use std::path::{Path, PathBuf};

/// Registry value name on Windows.
pub const RUN_VALUE_NAME: &str = "T1-Customizer-Monitor";
/// File name of the Linux autostart entry.
pub const DESKTOP_FILE_NAME: &str = "t1-customizer-monitor.desktop";

/// The exe the login entry should launch: the sibling GUI exe on
/// Windows (no console window), otherwise the running exe.
pub fn monitor_exe() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    #[cfg(windows)]
    {
        let gui = exe.with_file_name("t1-keyboard-config-gui.exe");
        if gui.is_file() {
            return Some(gui);
        }
    }
    Some(exe)
}

/// The value written under the Windows Run key.
pub fn run_command(exe: &Path) -> String {
    format!("\"{}\" --monitor", exe.display())
}

/// Quote a path for the `Exec=` line of a desktop entry
/// (Desktop Entry Specification, "The Exec key"): paths with spaces or
/// reserved characters go in double quotes, with `"`, `` ` ``, `$`
/// and `\` backslash-escaped, and `%` doubled.
pub fn exec_quote(path: &Path) -> String {
    let text = path.display().to_string().replace('%', "%%");
    let reserved = |c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '"' | '\''
                    | '\\'
                    | '>'
                    | '<'
                    | '~'
                    | '|'
                    | '&'
                    | ';'
                    | '$'
                    | '*'
                    | '?'
                    | '#'
                    | '('
                    | ')'
                    | '`'
            )
    };
    if !text.chars().any(reserved) {
        return text;
    }
    let mut out = String::from("\"");
    for c in text.chars() {
        if matches!(c, '"' | '`' | '$' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

/// The text of the Linux autostart entry.
pub fn desktop_entry(exe: &Path) -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=T1-Customizer monitor\n\
         Comment=Resident monitor for the T1 dial and key features\n\
         Exec={} --monitor\n\
         Terminal=false\n\
         NoDisplay=true\n\
         X-GNOME-Autostart-enabled=true\n",
        exec_quote(exe)
    )
}

/// `~/.config/autostart`, honouring `$XDG_CONFIG_HOME` (a relative
/// value is ignored, as the XDG spec says).
pub fn linux_autostart_dir(
    xdg_config_home: Option<PathBuf>,
    home: Option<PathBuf>,
) -> Option<PathBuf> {
    let base = match xdg_config_home {
        Some(dir) if dir.is_absolute() => dir,
        _ => home?.join(".config"),
    };
    Some(base.join("autostart"))
}

/// Create (`enabled`) or remove the desktop entry in `dir`. Writes
/// only when the content differs, so a repeat call touches nothing.
pub fn sync_desktop_entry(dir: &Path, exe: &Path, enabled: bool) -> Result<(), String> {
    let path = dir.join(DESKTOP_FILE_NAME);
    if enabled {
        let text = desktop_entry(exe);
        if std::fs::read_to_string(&path).is_ok_and(|current| current == text) {
            return Ok(());
        }
        std::fs::create_dir_all(dir).map_err(|err| format!("{}: {err}", dir.display()))?;
        std::fs::write(&path, text).map_err(|err| format!("{}: {err}", path.display()))
    } else {
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(format!("{}: {err}", path.display())),
        }
    }
}

/// Register (`enabled`) or remove the start-at-login entry for the
/// current platform. Idempotent.
pub fn sync(enabled: bool) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let dir = linux_autostart_dir(
            std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from),
            std::env::var_os("HOME").map(PathBuf::from),
        )
        .ok_or_else(|| "no home directory".to_string())?;
        let exe = monitor_exe().ok_or_else(|| "cannot locate the running exe".to_string())?;
        sync_desktop_entry(&dir, &exe, enabled)
    }
    #[cfg(windows)]
    {
        windows_sync(enabled)
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = enabled;
        Ok(())
    }
}

#[cfg(windows)]
const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

#[cfg(windows)]
fn reg(args: &[&str]) -> Result<std::process::Output, String> {
    use std::os::windows::process::CommandExt;
    // reg.exe is a console program: without CREATE_NO_WINDOW it
    // would flash a console window when spawned from the GUI.
    std::process::Command::new("reg")
        .args(args)
        .creation_flags(windows::Win32::System::Threading::CREATE_NO_WINDOW.0)
        .output()
        .map_err(|err| format!("reg.exe: {err}"))
}

#[cfg(windows)]
fn windows_sync(enabled: bool) -> Result<(), String> {
    let present = reg(&["query", RUN_KEY, "/v", RUN_VALUE_NAME])?
        .status
        .success();
    if enabled {
        let exe = monitor_exe().ok_or_else(|| "cannot locate the running exe".to_string())?;
        let command = run_command(&exe);
        let output = reg(&[
            "add",
            RUN_KEY,
            "/v",
            RUN_VALUE_NAME,
            "/t",
            "REG_SZ",
            "/d",
            &command,
            "/f",
        ])?;
        if output.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
        }
    } else if present {
        let output = reg(&["delete", RUN_KEY, "/v", RUN_VALUE_NAME, "/f"])?;
        if output.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
        }
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("t1-autostart-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn run_command_quotes_the_exe_and_adds_monitor() {
        assert_eq!(
            run_command(Path::new(
                r"C:\Program Files\EmoKae\t1-keyboard-config-gui.exe"
            )),
            r#""C:\Program Files\EmoKae\t1-keyboard-config-gui.exe" --monitor"#
        );
    }

    #[test]
    fn exec_quote_leaves_plain_paths_and_quotes_awkward_ones() {
        assert_eq!(
            exec_quote(Path::new("/usr/bin/t1-keyboard-config")),
            "/usr/bin/t1-keyboard-config"
        );
        assert_eq!(
            exec_quote(Path::new("/opt/T1 Customizer/t1")),
            "\"/opt/T1 Customizer/t1\""
        );
        assert_eq!(
            exec_quote(Path::new("/opt/a\"b$c/t1")),
            "\"/opt/a\\\"b\\$c/t1\""
        );
        assert_eq!(exec_quote(Path::new("/opt/100%/t1")), "/opt/100%%/t1");
    }

    #[test]
    fn desktop_entry_launches_the_monitor_without_a_terminal() {
        let text = desktop_entry(Path::new("/usr/bin/t1-keyboard-config"));
        assert!(text.starts_with("[Desktop Entry]\n"));
        assert!(text.contains("Exec=/usr/bin/t1-keyboard-config --monitor\n"));
        assert!(text.contains("Terminal=false\n"));
        assert!(text.contains("NoDisplay=true\n"));
    }

    #[test]
    fn autostart_dir_follows_xdg_then_home() {
        // An absolute path looks different per platform; build one.
        let abs = std::env::temp_dir().join("cfg");
        let home = std::env::temp_dir().join("home");
        assert_eq!(
            linux_autostart_dir(Some(abs.clone()), Some(home.clone())),
            Some(abs.join("autostart"))
        );
        let want_home = home.join(".config").join("autostart");
        assert_eq!(
            linux_autostart_dir(Some("relative".into()), Some(home.clone())),
            Some(want_home.clone())
        );
        assert_eq!(linux_autostart_dir(None, Some(home)), Some(want_home));
        assert_eq!(linux_autostart_dir(None, None), None);
    }

    #[test]
    fn sync_creates_updates_and_removes_the_entry() {
        let dir = scratch("sync").join("autostart");
        let exe = Path::new("/usr/bin/t1-keyboard-config");
        let file = dir.join(DESKTOP_FILE_NAME);

        sync_desktop_entry(&dir, exe, true).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), desktop_entry(exe));

        // A repeat call with the same exe leaves the file alone.
        let before = std::fs::metadata(&file).unwrap().modified().unwrap();
        sync_desktop_entry(&dir, exe, true).unwrap();
        assert_eq!(
            std::fs::metadata(&file).unwrap().modified().unwrap(),
            before
        );

        // A moved exe rewrites the entry.
        let moved = Path::new("/opt/t1/t1-keyboard-config");
        sync_desktop_entry(&dir, moved, true).unwrap();
        assert!(std::fs::read_to_string(&file).unwrap().contains("/opt/t1/"));

        sync_desktop_entry(&dir, moved, false).unwrap();
        assert!(!file.exists());
        // Removing what is not there is not an error.
        sync_desktop_entry(&dir, moved, false).unwrap();
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }
}
