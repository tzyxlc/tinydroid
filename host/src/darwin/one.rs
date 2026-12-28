//! The claim of the device on macOS, and what it means on iOS.
//!
//! Linux locks a node that every process of the computer sees (`/dev/full`). Here it is a file in the user's own folder,
//! locked with `flock` and kept open for as long as this process is the device: a lock that the system lets go of when
//! the process ends, however it ends. A device of Apple runs one app of this kind at a time, so on iOS there is nothing
//! to lock and `claim` always says it is new.
use crate::one::Claim;
use std::sync::Mutex;

#[cfg(target_os = "macos")]
fn place() -> Option<String> {
    let home = std::env::var("HOME").ok().filter(|h| !h.is_empty())?;
    Some(format!("{home}/Library/Application Support/tinydroid/device.lock"))
}
/// The file stays open for as long as this process is the device.
#[cfg(target_os = "macos")]
static HELD: Mutex<Vec<i32>> = Mutex::new(Vec::new());
#[cfg(target_os = "macos")]
fn last() -> i32 { std::io::Error::last_os_error().raw_os_error().unwrap_or(5) }

#[cfg(target_os = "macos")]
pub fn claim() -> Claim {
    let Some(p) = place() else { return Claim::New };
    let mut held = HELD.lock().unwrap();
    if !held.is_empty() { return Claim::Heir; }
    if let Some(d) = std::path::Path::new(&p).parent() { let _ = std::fs::create_dir_all(d); }
    let Ok(c) = std::ffi::CString::new(p.as_str()) else { return Claim::Unknown(format!("{p}: no name")) };
    let fd = unsafe { libc::open(c.as_ptr(), libc::O_RDWR | libc::O_CREAT | libc::O_CLOEXEC, 0o600) };
    if fd < 0 { return Claim::Unknown(format!("{p}: the lock file can't be opened")); }
    if unsafe { libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        let e = last();
        unsafe { libc::close(fd); }
        // EWOULDBLOCK: another device of this user runs
        return if e == libc::EWOULDBLOCK { Claim::Taken } else { Claim::Unknown(format!("{p}: {e}")) };
    }
    held.push(fd);
    Claim::New
}
#[cfg(target_os = "macos")]
pub fn keep() { for f in HELD.lock().unwrap().iter() { super::inherit(*f); } }
/// Is it still there? A lock that we hold is the lock.
#[cfg(target_os = "macos")]
pub fn look() -> bool { !HELD.lock().unwrap().is_empty() || matches!(claim(), Claim::New | Claim::Heir) }
/// The process that has it. `flock` does not say who that is, and asking every process would need privileges.
#[cfg(target_os = "macos")]
pub fn whose() -> Option<i32> { None }
/// Has the device started this process? On Apple a device starts none; a process of an app is not a device.
#[cfg(target_os = "macos")]
pub fn child() -> bool { false }

#[cfg(target_os = "ios")]
pub fn claim() -> Claim { Claim::New }
#[cfg(target_os = "ios")]
pub fn keep() {}
#[cfg(target_os = "ios")]
pub fn look() -> bool { true }
#[cfg(target_os = "ios")]
pub fn whose() -> Option<i32> { None }
#[cfg(target_os = "ios")]
pub fn child() -> bool { false }
