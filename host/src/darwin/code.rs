//! Memory for translated code on macOS and iOS (jit in the core), and what faults have to do with it.
//!
//! Linux gives the same pages twice through a file that lives in memory only (`memfd_create`). Here that is a named
//! piece of shared memory, which is unlinked at once: the pages are there twice as well, once to write and once to
//! execute, and the core sees the very interface it sees on Linux. A device of Apple does not let a program execute
//! memory that comes from nowhere, so where `shm_open` is refused (iOS, or a hardened runtime without
//! `com.apple.security.cs.allow-jit`) the answer is an error, and everything runs as it does with `TINYDROID_JIT=0`.
//!
//! Only a computer of Intel has a translator so far (`a64::jit` is a stub on Apple Silicon), so the memory for it is
//! asked for on x86_64 only; `shelf`, `rest` and `unshelf` are the same everywhere.
use std::ffi::{c_char, c_int, c_void};
extern "C" {
    fn mmap(a: *mut c_void, n: usize, p: c_int, f: c_int, fd: c_int, o: i64) -> *mut c_void;
    fn madvise(a: *mut c_void, n: usize, k: c_int) -> c_int;
    fn ftruncate(fd: c_int, n: i64) -> c_int;
    fn shm_open(name: *const c_char, flags: c_int, mode: c_int) -> c_int;
    fn shm_unlink(name: *const c_char) -> c_int;
    fn close(fd: c_int) -> c_int;
}
/// A piece of shared memory that nobody else can find: made, opened, and its name taken away at once. The name is kept
/// alive by the caller, because the C string is what the system was given.
fn memory(tag: &str, n: usize) -> Option<(c_int, std::ffi::CString)> {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    let name = format!("/tinydroid-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::Relaxed));
    let c = std::ffi::CString::new(name).ok()?;
    let fd = unsafe { shm_open(c.as_ptr(), 0x2 | 0x200 | 0x400, 0o600) }; // O_RDWR|O_CREAT|O_EXCL
    if fd < 0 { return None; }
    unsafe { shm_unlink(c.as_ptr()); }
    if unsafe { ftruncate(fd, n as i64) } != 0 { unsafe { close(fd); } return None; }
    Some((fd, c))
}
/// Pages [a, a + n) are not written any more for now; their contents are gone, and the file is still that long.
fn drop_(a: usize, n: usize, _all: bool) {
    let (a, n) = (a & !4095, (n + 4095) & !4095);
    if n == 0 { return; }
    // MADV_FREE: the pages are given back when the system needs them, and read as zeros afterwards
    unsafe { madvise(a as *mut c_void, n, libc::MADV_FREE); }
}
/// Reserve address space for `len` bytes of code and some more for shaders. `near` is where the code would rather be
/// (a hint that Linux uses to keep constants short); here the system decides.
#[cfg(target_arch = "x86_64")]
pub fn provide(len: usize, less: bool, _near: usize) -> Result<(), &'static str> {
    use tinydroid_core::a64::jit;
    use tinydroid_core::gl::jit::{provide as shaders, ROOM};
    let all = ((len + ROOM + 16383) & !16383).max(16384);
    unsafe {
        let Some((fd, _name)) = memory("code", all) else { return Err("no memory for code (shm_open, or the JIT is not allowed)") };
        let bad = -1isize as *mut c_void;
        let rw = mmap(std::ptr::null_mut(), all, 3, 1, fd, 0);
        let rx = mmap(std::ptr::null_mut(), all, 5, 1, fd, 0);
        close(fd);
        if rw == bad || rx == bad { return Err("the system does not allow translated code"); }
        jit::provide(jit::Space { rw: rw as usize, rx: rx as usize, len, drop: drop_, /* not traps: the translator checks the numbers by itself */ traps: false }, less);
        shaders(rw as usize + len, rx as usize + len, ROOM);
    }
    Ok(())
}
/// There is no translator for this machine yet; the interpreter does it all.
#[cfg(not(target_arch = "x86_64"))]
pub fn provide(_len: usize, _less: bool, _near: usize) -> Result<(), &'static str> { Err("no translator for this machine") }
/// Hear about a signal: the page faults of the device are in `page.rs`; arithmetic is checked by the code itself.
pub fn catch() {}
/// No fault of translated code has to be taken here: `traps: false` says the code does it itself.
pub unsafe fn resume(_ctx: *mut c_void, _a: usize) -> bool { false }

// ---- the same for code made from Java (dj in the core), in a place of its own ----
fn ddrop(a: usize, n: usize, _all: bool) { drop_(a, n, false); }
/// `more`: so much address space stays free behind the code that can run, for files (`shelf`)
#[cfg(target_arch = "x86_64")]
pub fn java(len: usize, more: usize) -> Result<tinydroid_core::dj::Space, &'static str> {
    let all = (len + 16383) & !16383;
    unsafe {
        let Some((fd, _name)) = memory("java", all) else { return Err("no memory for code (shm_open, or the JIT is not allowed)") };
        let bad = -1isize as *mut c_void;
        let rw = mmap(std::ptr::null_mut(), all, 3, 1, fd, 0);
        // nothing is there, and nobody may touch it (private, anonymous, no memory set aside)
        let free = mmap(std::ptr::null_mut(), all + more, 0, 0x1002, -1, 0);
        let rx = if free == bad { bad } else { mmap(free, all, 5, 0x11 | 0x10, fd, 0) }; // MAP_FIXED into the free place
        close(fd);
        if rw == bad || rx == bad { return Err("the system does not allow translated code"); }
        Ok(tinydroid_core::dj::Space { rw: rw as usize, rx: rx as usize, len, more, drop: ddrop })
    }
}
/// A file with code comes to this address, where there is `room`: how long it is. On a device of Apple a page that is
/// executed has to come from signed code, so a library of an app is not executed from here; it is read instead.
pub fn shelf(p: &str, at: usize, room: usize) -> Option<usize> {
    use std::os::fd::AsRawFd;
    let f = std::fs::File::open(p).ok()?;
    let n = f.metadata().ok()?.len() as usize;
    if n == 0 || n > room { return None; }
    if unsafe { mmap(at as *mut c_void, n, 5, 0x12 | 0x10, f.as_raw_fd(), 0) } != at as *mut c_void { return None; }
    Some(n)
}
/// Its pages need not be in memory: whoever wants one gets it again.
pub fn rest(at: usize, n: usize) { unsafe { madvise(at as *mut c_void, n, libc::MADV_FREE); } }
pub fn unshelf(at: usize, n: usize) { unsafe { mmap(at as *mut c_void, n, 0, 0x1002 | 0x10, -1, 0); } }
