//! Resident-process bookkeeping: log, pid file, lock, and status JSON.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value};

use crate::paths;

pub fn log_line(message: &str) {
    let Ok(()) = fs::create_dir_all(paths::state_dir()) else {
        return;
    };
    let Ok(mut file) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(paths::log_file())
    else {
        return;
    };
    let stamp = local_stamp();
    let _ = writeln!(file, "{stamp} {message}");
}

fn local_stamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    // Local time without an extra crate. UTC is acceptable for the log if
    // tz info is missing; we still format YYYY-MM-DD HH:MM:SS.
    let offset = local_offset_secs();
    format_epoch(secs + offset)
}

fn local_offset_secs() -> i64 {
    #[cfg(unix)]
    {
        unsafe {
            let mut tm: libc::tm = std::mem::zeroed();
            tm.tm_isdst = -1;
            let now = libc::time(std::ptr::null_mut());
            if libc::localtime_r(&now, &mut tm).is_null() {
                0
            } else {
                tm.tm_gmtoff
            }
        }
    }
    #[cfg(not(unix))]
    {
        0
    }
}

fn format_epoch(secs: i64) -> String {
    let mut secs = secs;
    let days = secs.div_euclid(86_400);
    secs = secs.rem_euclid(86_400);
    let hour = secs / 3600;
    let min = (secs % 3600) / 60;
    let sec = secs % 60;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{min:02}:{sec:02}")
}

pub fn write_json_atomic(path: &Path, value: &Value) -> bool {
    let Ok(()) = paths::ensure_parent(path) else {
        return false;
    };
    let Ok(text) = serde_json::to_vec(value) else {
        return false;
    };
    let tmp = path.with_extension("json.tmp");
    let Ok(mut file) = File::create(&tmp) else {
        return false;
    };
    if file.write_all(&text).is_err() {
        let _ = fs::remove_file(&tmp);
        return false;
    }
    fs::rename(&tmp, path).is_ok()
}

pub fn read_json(path: &Path) -> Option<Map<String, Value>> {
    let text = fs::read_to_string(path).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    value.as_object().cloned()
}

pub fn write_state(name: &str, value: &Value) -> bool {
    write_json_atomic(&paths::state_file(name), value)
}

pub fn read_state(name: &str) -> Option<Map<String, Value>> {
    read_json(&paths::state_file(name))
}

pub fn pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(unix)]
    {
        unsafe { libc::kill(pid as i32, 0) == 0 }
    }
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
        unsafe {
            match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                Ok(handle) => {
                    let _ = CloseHandle(handle);
                    true
                }
                Err(_) => false,
            }
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = pid;
        false
    }
}

/// True when `command` (a command line or an exe path) belongs to the
/// resident monitor: it names this program, and on a command line also
/// carries `--monitor`.
pub fn looks_like_monitor(command: &str, needs_flag: bool) -> bool {
    command.contains("t1-keyboard-config") && (!needs_flag || command.contains("--monitor"))
}

/// Whether `pid` is a live monitor, not just a live process. A pid
/// file outlives the monitor (a reboot, a crash), and the number is
/// then often handed to an unrelated process; trusting it would make
/// the monitor believe it is "already running" at the next login and
/// would let a stop request kill the wrong process.
pub fn pid_is_monitor(pid: u32) -> bool {
    if !pid_alive(pid) {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        // The command line is NUL-separated.
        std::fs::read(format!("/proc/{pid}/cmdline"))
            .map(|raw| looks_like_monitor(&String::from_utf8_lossy(&raw).replace('\0', " "), true))
            .unwrap_or(false)
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        std::process::Command::new("ps")
            .args(["-p", &pid.to_string(), "-o", "command="])
            .output()
            .map(|out| looks_like_monitor(&String::from_utf8_lossy(&out.stdout), true))
            .unwrap_or(false)
    }
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::{
            OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
            QueryFullProcessImageNameW,
        };
        use windows::core::PWSTR;
        unsafe {
            let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                return false;
            };
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            let queried = QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
            .is_ok();
            let _ = CloseHandle(handle);
            // Only the image path is available here (no command
            // line), which is enough: both exes of this program carry
            // the program name.
            queried && looks_like_monitor(&String::from_utf16_lossy(&buf[..len as usize]), false)
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        false
    }
}

pub fn read_pid() -> Option<u32> {
    let text = fs::read_to_string(paths::pid_file()).ok()?;
    let pid = text.trim().parse::<u32>().ok()?;
    if pid > 0 && pid_is_monitor(pid) {
        Some(pid)
    } else {
        None
    }
}

pub fn write_pid_file() {
    let _ = paths::ensure_parent(&paths::pid_file());
    let _ = fs::write(paths::pid_file(), std::process::id().to_string());
}

pub fn remove_pid_file() {
    let _ = fs::remove_file(paths::pid_file());
}

pub struct ResidentLock {
    #[cfg(not(windows))]
    _file: File,
    #[cfg(windows)]
    _mutex: WindowsMutex,
}

/// Name of the per-session mutex that makes the monitor a single
/// instance on Windows (the pid file alone cannot: two monitors
/// started within the same instant would both pass its check).
#[cfg(windows)]
const MONITOR_MUTEX: windows::core::PCWSTR = windows::core::w!("Local\\T1CustomizerMonitor");

#[cfg(windows)]
struct WindowsMutex(windows::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Drop for WindowsMutex {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

/// Create (or open) the monitor mutex. `Some((mutex, existed))` on
/// success; None if the OS refused outright.
#[cfg(windows)]
fn open_monitor_mutex() -> Option<(WindowsMutex, bool)> {
    use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
    use windows::Win32::System::Threading::CreateMutexW;
    unsafe {
        let handle = CreateMutexW(None, false, MONITOR_MUTEX).ok()?;
        let existed = GetLastError() == ERROR_ALREADY_EXISTS;
        Some((WindowsMutex(handle), existed))
    }
}

/// Acquire the single-instance guard for the monitor, or None when
/// another monitor holds it.
pub fn acquire_resident_lock() -> Option<ResidentLock> {
    if let Some(pid) = read_pid()
        && pid != std::process::id()
    {
        log_line(&format!("already running (pid {pid})"));
        return None;
    }
    #[cfg(windows)]
    {
        // The GUI probes the same mutex to see whether a monitor is
        // up, which can make a brand-new monitor see "exists" for a
        // moment. Look again before giving up.
        let mut attempt = 0;
        let opened = loop {
            let opened = open_monitor_mutex();
            if !matches!(opened, Some((_, true))) || attempt >= 2 {
                break opened;
            }
            attempt += 1;
            std::thread::sleep(std::time::Duration::from_millis(150));
        };
        return match opened {
            Some((_, true)) => {
                log_line("already running (mutex held)");
                None
            }
            Some((mutex, false)) => Some(ResidentLock { _mutex: mutex }),
            None => {
                // Fail open: a monitor that cannot create the mutex
                // is still better than no monitor.
                log_line("single-instance mutex unavailable; continuing without it");
                open_monitor_mutex().map(|(mutex, _)| ResidentLock { _mutex: mutex })
            }
        };
    }
    #[cfg(not(windows))]
    {
        if fs::create_dir_all(paths::state_dir()).is_err() {
            return Some(ResidentLock {
                _file: File::open("/dev/null").unwrap_or_else(|_| tempfile_fallback()),
            });
        }
        let Ok(file) = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(paths::lock_file())
        else {
            return Some(ResidentLock {
                _file: tempfile_fallback(),
            });
        };
        #[cfg(unix)]
        {
            use fs2::FileExt;
            if file.try_lock_exclusive().is_err() {
                log_line("already running (lock held)");
                return None;
            }
        }
        Some(ResidentLock { _file: file })
    }
}

#[cfg(not(windows))]
fn tempfile_fallback() -> File {
    OpenOptions::new()
        .read(true)
        .write(true)
        .open(paths::lock_file())
        .or_else(|_| File::create(paths::lock_file()))
        .unwrap_or_else(|_| File::open(".").expect("cwd"))
}

pub fn monitor_is_running() -> bool {
    #[cfg(windows)]
    {
        // The mutex is the truth: it dies with the process, so it can
        // never be stale the way a pid file can.
        if let Some((_probe, existed)) = open_monitor_mutex() {
            return existed;
        }
    }
    if read_pid().is_some() {
        return true;
    }
    if paths::pid_file().exists() {
        remove_pid_file();
    }
    #[cfg(target_os = "linux")]
    {
        if let Ok(out) = std::process::Command::new("pgrep")
            .args(["-f", "t1-keyboard-config.* --monitor"])
            .output()
        {
            return !out.stdout.is_empty()
                && String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .any(|line| line.trim().parse::<u32>().ok() != Some(std::process::id()));
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monitor_identity_needs_the_program_name_and_the_flag() {
        assert!(looks_like_monitor(
            "/usr/bin/t1-keyboard-config --monitor",
            true
        ));
        assert!(looks_like_monitor(
            "/opt/t1/t1-keyboard-config-gui --monitor",
            true
        ));
        assert!(!looks_like_monitor("/usr/bin/t1-keyboard-config", true));
        assert!(!looks_like_monitor("/usr/bin/firefox --monitor", true));
        // Windows only has the image path, which has no flags.
        assert!(looks_like_monitor(
            r"C:\Program Files\T1\t1-keyboard-config-gui.exe",
            false
        ));
        assert!(!looks_like_monitor(r"C:\Windows\explorer.exe", false));
    }

    #[test]
    fn a_dead_or_foreign_pid_is_not_the_monitor() {
        assert!(!pid_is_monitor(0));
        // The test process is alive but is not a monitor.
        assert!(!pid_is_monitor(std::process::id()));
    }
}
