//! What the host needs from macOS and iOS.
//!
//! The same shape as `unix/mod.rs`, because the C library is the same; what differs is where the numbers about memory
//! come from (Mach instead of `/proc`), and that there is no `userfaultfd`, so pages of files are given back by the
//! system and not counted page by page (`exact`). `page.rs` says what is not there yet.
pub mod browser;
pub mod code;
#[path = "../unix/fs.rs"]
pub mod fs;
pub mod gl;
pub mod link;
pub mod one;
pub mod page;
pub mod sock;

/// The program's own code and that of the C library: nothing to do here (the system gives pages back by itself), but
/// apps have hundreds of files open, and many systems let a program have a thousand unless it asks for more.
pub fn init() {
    unsafe {
        let mut l: libc::rlimit = std::mem::zeroed();
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut l) == 0 && l.rlim_cur < 32768 { l.rlim_cur = l.rlim_max.min(32768); libc::setrlimit(libc::RLIMIT_NOFILE, &l); }
    }
}
/// Linux watches mapped pages one by one (`userfaultfd`); here the system decides, so there is nothing to ask for.
pub fn exact(_a: usize, _n: usize) {}
pub fn random(b: &mut [u8]) {
    // getentropy is there since macOS 10.12 and iOS 10, and never fails for 256 bytes or less
    if unsafe { libc::getentropy(b.as_mut_ptr() as *mut _, b.len()) } == 0 { return; }
    let mut t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    for x in b.iter_mut() { t = t.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); *x = (t >> 33) as u8; }
}
/// There is nothing here that seals something for a user: his files are his. (The Keychain would, for a program of
/// somebody else; it needs a team and a certificate, which a device of one's own does not.)
pub fn seal(b: &[u8]) -> Option<Vec<u8>> { Some(b.to_vec()) }
pub fn unseal(b: &[u8]) -> Option<Vec<u8>> { Some(b.to_vec()) }
/// A file that nobody else can read
pub fn private(p: &str, b: &[u8]) -> std::io::Result<()> { use std::io::Write; use std::os::unix::fs::OpenOptionsExt; let _ = std::fs::remove_file(p); std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(p)?.write_all(b) }
/// Give the pages of mapped files back. The system does that when memory is short, and a file page is read again from
/// the disk, so nothing is lost by not doing it here.
pub fn forget(_d: &[u8]) {}
/// Memory for translated code, for the whole program: only a computer of Intel has a translator so far; on Apple
/// Silicon the core has none (`a64::jit` is a stub there), and everything runs as it does with `TINYDROID_JIT=0`.
#[cfg(target_arch = "x86_64")]
pub fn translate() -> Result<(), &'static str> { page::catch(); code::provide(64 << 20, std::env::var("TINYDROID_JIT").map_or(false, |v| v == "less"), 0) }
/// The same for code made from Java.
#[cfg(target_arch = "x86_64")]
pub fn java_code() -> Result<tinydroid_core::dj::Space, &'static str> { page::catch(); code::java(64 << 20, 16 << 20) }
/// What the system says about the memory, for the log: nothing that is not known here
pub fn parts() -> String { String::new() }
/// What the task has: virtual, resident, and the most it ever had; from Mach, which is where the numbers are.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Time { sec: i32, usec: i32 }
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Basic { virtual_size: u64, resident_size: u64, resident_size_max: u64, user_time: Time, system_time: Time, policy: i32, suspend_count: i32 }
extern "C" { fn task_info(task: u32, flavor: u32, info: *mut i32, count: *mut u32) -> i32; }
/// `MACH_TASK_BASIC_INFO`
const BASIC: u32 = 20;
fn basic() -> Option<Basic> {
    let mut b = Basic::default();
    let mut n = (std::mem::size_of::<Basic>() / 4) as u32;
    let r = unsafe { task_info(libc::mach_task_self(), BASIC, &mut b as *mut Basic as *mut i32, &mut n) };
    (r == 0 && b.resident_size != 0).then_some(b)
}
/// KiB in memory, and what of it is pages of files. The second is 0: the task info does not say which pages those are,
/// and `shown` takes care of it.
pub fn resident() -> (u64, u64) {
    #[cfg(target_arch = "x86_64")]
    let held = (tinydroid_core::a64::jit::held() + tinydroid_core::dj::held()) as u64 >> 10;
    #[cfg(not(target_arch = "x86_64"))]
    let held = tinydroid_core::a64::jit::held() as u64 >> 10;
    (basic().map_or(0, |b| b.resident_size >> 10).saturating_sub(held), 0)
}
/// What the process has for itself, and pages of files; in KiB
pub fn shown() -> (u64, u64) { let (r, f) = resident(); (r.saturating_sub(f), f) }
/// The most that was resident at any time, in KiB. Here `maxrss` is in bytes (on Linux it is in KiB).
pub fn most() -> u64 { unsafe { let mut u: libc::rusage = std::mem::zeroed(); libc::getrusage(libc::RUSAGE_SELF, &mut u); u.ru_maxrss as u64 >> 10 } }
/// Resident, proportional, private and written, of files; in KiB. Mach tells the first and nothing about the sharing,
/// so what is proportional and private counts as all of it.
pub fn usage() -> (u64, u64, u64, u64) { let (r, _) = resident(); (r, r, r, 0) }
/// Bytes that this process has made the kernel write to a disk. Mach does not count them for a task; `disk.rs` does.
pub fn written() -> u64 { crate::disk::disk() }
/// The mappings that hold most resident memory: only Linux says which they are.
pub fn maps() {}
/// What this computer calls its time zone, a line for each name, and minutes east of Greenwich in the last one
pub fn zone() -> String {
    let link = std::fs::read_link("/etc/localtime").ok().and_then(|p| Some(p.to_str()?.split_once("zoneinfo/")?.1.to_string()));
    let v = [std::env::var("TZ").ok().map(|t| t.trim_start_matches(':').rsplit("zoneinfo/").next().unwrap_or("").to_string()).filter(|t| !t.is_empty()), link, None, east().map(|m| format!("{m:+}"))];
    v.into_iter().flatten().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n")
}
fn east() -> Option<i32> { unsafe { let t = libc::time(std::ptr::null_mut()); let mut m: libc::tm = std::mem::zeroed(); if libc::localtime_r(&t, &mut m).is_null() { None } else { Some((m.tm_gmtoff / 60) as i32) } } }
/// The languages of this computer, the best one first. A device of Apple says it in its settings, not in the
/// environment; `TINYDROID_LANG` and the environment are what is there without that.
pub fn languages() -> String {
    let of = |v: &[&str]| v.iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty())).unwrap_or_else(|| "en-US".into()).split('.').next().unwrap().replace('_', "-");
    let main = of(&["LC_ALL", "LC_MESSAGES", "LANG", "TINYDROID_LANG"]);
    let mut v = vec![main.clone()];
    if main != "C" && !main.is_empty() { v.splice(0..0, std::env::var("LANGUAGE").unwrap_or_default().split(':').map(|l| l.replace('_', "-"))); }
    tinydroid_core::machine::languages(&v, &of(&["LC_ALL", "LC_TIME", "LANG"]))
}
/// Has its clock 24 hours? None: as the language has it
pub fn hours() -> Option<bool> { None }
/// What this computer is: the system and its version, the memory in bytes, the number of processors, and whether it
/// is arm64. Apple says all of it through `sysctl`, which needs no file and no `/proc`.
pub fn kind() -> (String, u64, usize, bool) {
    let system = format!("{} {}", if cfg!(target_os = "ios") { "iOS" } else { "macOS" }, sysctl("kern.osproductversion").unwrap_or_default());
    let ram = sysctl("hw.memsize").and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    (system.trim_end().to_string(), ram, std::thread::available_parallelism().map_or(1, |n| n.get()), cfg!(target_arch = "aarch64"))
}
/// A number or a word that the kernel keeps for this computer
fn sysctl(name: &str) -> Option<String> {
    let k = std::ffi::CString::new(name).ok()?;
    let mut n = 0usize;
    if unsafe { libc::sysctlbyname(k.as_ptr(), std::ptr::null_mut(), &mut n, std::ptr::null_mut(), 0) } != 0 || n == 0 { return None; }
    let mut b = vec![0u8; n];
    if unsafe { libc::sysctlbyname(k.as_ptr(), b.as_mut_ptr() as *mut _, &mut n, std::ptr::null_mut(), 0) } != 0 { return None; }
    b.truncate(n);
    while b.last() == Some(&0) { b.pop(); }
    String::from_utf8(b).ok()
}
/// Seconds of work so far
pub fn cpu() -> f64 { unsafe { let mut u: libc::rusage = std::mem::zeroed(); libc::getrusage(libc::RUSAGE_SELF, &mut u); (u.ru_utime.tv_sec + u.ru_stime.tv_sec) as f64 + (u.ru_utime.tv_usec + u.ru_stime.tv_usec) as f64 / 1e6 } }
/// The same in ns, as exact as there is
pub fn spent() -> u64 { unsafe { let mut t: libc::timespec = std::mem::zeroed(); libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut t); t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64 } }
/// The same for this thread alone
pub fn alone() -> u64 { unsafe { let mut t: libc::timespec = std::mem::zeroed(); libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t); t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64 } }
/// A whole file in memory, page by page as it is read.
pub fn map(p: &str) -> Result<&'static [u8], String> {
    use std::os::fd::AsRawFd;
    let f = std::fs::File::open(p).map_err(|e| format!("{p}: {e}"))?;
    let n = f.metadata().map_err(|e| e.to_string())?.len() as usize;
    unsafe {
        let a = libc::mmap(std::ptr::null_mut(), n, libc::PROT_READ, libc::MAP_PRIVATE, f.as_raw_fd(), 0);
        if a == libc::MAP_FAILED { return Err(format!("{p}: mmap")); }
        libc::madvise(a, n, libc::MADV_RANDOM);
        fs::note(a as usize, n);
        #[cfg(feature = "lazy")]
        fs::hide(a as usize, n);
        Ok(std::slice::from_raw_parts(a as *const u8, n))
    }
}
/// Start this program again in the same process, with other arguments. A device of Apple lets a program of its own
/// do that; a sandboxed one does not, and then nothing is handed over and the next start is a new one.
pub fn again(args: &[String]) -> ! { use std::os::unix::process::CommandExt; one::keep(); let me = std::env::current_exe().unwrap_or_else(|_| "/proc/self/exe".into()); let e = std::process::Command::new(me).args(args).exec(); panic!("exec: {e}") }
/// A game runs: this process may take more of the computer than others. Not without asking somebody here.
pub fn game(_on: bool) {}
pub fn crowd() { sock::crowd(); }
/// Keep a socket open over `again`.
pub fn inherit(s: sock::Sock) { unsafe { libc::fcntl(s, libc::F_SETFD, 0); } }
