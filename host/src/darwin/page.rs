//! Pages of memory on macOS and iOS, for cold.rs.
//!
//! What Linux does through `/proc` is done here through Mach: pages that nobody may read are read by the kernel for us
//! (`mach_vm_read_overwrite`), and written the same way. Two things Linux has are not here, and both cost only memory:
//! the kernel cannot be asked which of a process's pages still hold the file's own (`written`, `whole` say no), and
//! there is no `/proc/self/mem`. Packing of cold memory is therefore off for now (`prepare` says None): pages that
//! nobody touched stay as they are, which needs more memory but changes nothing about what runs.
use tinydroid_core::pack::PAGE;
use std::ffi::{c_int, c_void};
use std::sync::atomic::*;

extern "C" {
    fn sbrk(n: isize) -> *mut u8;
    fn pthread_mach_thread_np(t: usize) -> u32;
    fn mach_vm_read_overwrite(task: u32, addr: u64, size: u64, data: u64, out: *mut u64) -> c_int;
    fn mach_vm_write(task: u32, addr: u64, data: u64, len: u32) -> c_int;
    fn backtrace(b: *mut *mut c_void, n: c_int) -> c_int;
    fn backtrace_symbols_fd(b: *const *mut c_void, n: c_int, f: c_int);
}
/// This thread, as Mach knows it
pub fn me() -> i32 { unsafe { pthread_mach_thread_np(libc::pthread_self() as usize) as i32 } }
pub fn die(s: &str) -> ! { unsafe { libc::write(2, s.as_ptr() as *const c_void, s.len()); libc::abort() } }
/// Address space that costs nothing until it is written.
pub fn grab(n: usize) -> usize { let p = unsafe { libc::mmap(std::ptr::null_mut(), n, 3, libc::MAP_PRIVATE | libc::MAP_ANON, -1, 0) }; if p == libc::MAP_FAILED { 0 } else { p as usize } }
pub fn reserve(n: usize) -> usize { grab(n) }
#[inline(always)]
pub fn commit(_a: usize, _n: usize) -> bool { true }
/// 0 nobody may use it, 1 read, 3 read and write
pub fn protect(a: usize, n: usize, p: i32) -> bool { unsafe { libc::mprotect(a as *mut c_void, n, p) == 0 } }
/// Which of n pages take memory? Bit 0 of a byte for each.
pub fn there(a: usize, n: usize, out: *mut u8) -> bool { unsafe { libc::mincore(a as *mut c_void, n * PAGE, out as *mut i8) == 0 } }
/// Which of n pages have contents of their own, and not those of a file? Mach does not say.
pub fn written(_a: usize, _n: usize, _out: *mut u8) -> bool { false }
/// Which of n pages in a private mapping still are those of the file? Mach does not say.
pub fn whole(_a: usize, _n: usize, _out: *mut u8) -> bool { false }
/// Where the guest's mappings are, and how many pages of that place are in use
pub fn guest() -> (usize, usize) { super::fs::arena() }
/// The same for the heap that the guest has reserved a place for itself
pub fn cage() -> (usize, usize) { super::fs::cage() }
/// The contents are not needed any more. Who may use the pages does not change. (MADV_FREE: back when memory is short)
pub fn drop(a: usize, n: usize) { unsafe { libc::madvise(a as *mut c_void, n, libc::MADV_FREE); } }
pub fn blank(a: usize, n: usize) { drop(a, n); }
/// Open pages become zeros.
pub fn zero(a: usize, n: usize) -> bool { drop(a, n); true }
/// Open pages are going to be written to, all of them.
#[inline(always)]
pub fn ask(_a: usize, _n: usize) -> bool { true }
/// Pages that were locked and dropped may be used again: zeros.
pub fn renew_all(a: usize, n: usize) -> bool { protect(a, n, 3) }
/// Contents of a locked page
pub fn peek(a: usize, b: *mut u8) -> bool { copy(a, b) }
/// The same for a thread that may do so while others work
pub fn copy(a: usize, b: *mut u8) -> bool { let mut got = 0u64; unsafe { mach_vm_read_overwrite(libc::mach_task_self(), a as u64, PAGE as u64, b as u64, &mut got) == 0 && got == PAGE as u64 } }
#[inline(always)]
pub fn show(_a: usize) {}
#[inline(always)]
pub fn hide(_a: usize) {}
/// This program ends when we do. (Here it finds out by itself)
pub fn ours(_: &std::process::Child) {}
/// `f(x)` on a thread of its own that is not known to anybody else
pub fn lone<T: Send + 'static>(f: fn(T), x: T) -> bool { std::thread::Builder::new().stack_size(128 << 10).spawn(move || f(x)).is_ok() }
/// `n` bytes, zeros, that are not in the program's heap; null: there are none
pub fn own(n: usize) -> *mut u8 { let p = unsafe { libc::mmap(std::ptr::null_mut(), n, 3, libc::MAP_PRIVATE | libc::MAP_ANON, -1, 0) }; if p == libc::MAP_FAILED { std::ptr::null_mut() } else { p as *mut u8 } }
pub fn give(p: *mut u8, n: usize) { unsafe { libc::munmap(p as *mut c_void, n); } }
/// Somebody who does `f` for ever, on a thread of his own that is not known to anybody else and takes hardly any memory
pub fn thread(f: fn()) -> bool {
    extern "C" fn go(f: *mut c_void) -> *mut c_void { let f: fn() = unsafe { std::mem::transmute(f) }; f(); std::ptr::null_mut() }
    unsafe {
        let (mut a, mut t) = (std::mem::zeroed(), 0);
        libc::pthread_attr_init(&mut a);
        libc::pthread_attr_setstacksize(&mut a, 256 << 10);
        libc::pthread_attr_setdetachstate(&mut a, libc::PTHREAD_CREATE_DETACHED);
        let ok = libc::pthread_create(&mut t, &a, go, f as *mut c_void) == 0;
        libc::pthread_attr_destroy(&mut a);
        ok
    }
}
/// Open a locked page with these contents. The kernel may write to a locked page: nobody sees it before it is complete.
pub fn bring(a: usize, b: *const u8, p: i32, _alone: bool) -> bool { (unsafe { mach_vm_write(libc::mach_task_self(), a as u64, b as u64, PAGE as u32) == 0 }) && protect(a, PAGE, p) }
/// The contents of n locked pages, which stay locked
pub fn fill(a: usize, b: *const u8, n: usize, _alone: bool) -> bool { unsafe { mach_vm_write(libc::mach_task_self(), a as u64, b as u64, (n * PAGE) as u32) == 0 } }
/// Open a locked page that was dropped: zeros.
pub fn renew(a: usize, p: i32) -> bool { protect(a, PAGE, p) }
/// Pages come by themselves when they are touched.
pub const LAZY: bool = false;
#[inline(always)]
pub fn missing(_a: usize, _n: usize) -> bool { false }
pub fn heap_end() -> usize { unsafe { sbrk(0) as usize } }
/// Where the program's heap starts, if everything that cold.rs needs is there. It is not: there is no `/proc/self/mem`
/// here, and no way to ask the system which of the program's own pages were written by the program. So nothing is
/// packed, and `cold.rs` says "no packing of cold memory".
pub fn prepare() -> Option<usize> { None }
/// Address space for memory without contents (ghost.rs in the core)
pub fn space() {
    blocks();
    const LEN: usize = 1 << 30;
    let p = unsafe { libc::mmap(std::ptr::null_mut(), LEN, 0, libc::MAP_PRIVATE | libc::MAP_ANON, -1, 0) };
    if p == libc::MAP_FAILED { return; }
    catch();
    GHOST.store(p as usize, Ordering::Relaxed);
    tinydroid_core::ghost::provide(tinydroid_core::ghost::Space { lo: p as usize, len: LEN, open: |a, n| { protect(a, n, 3); }, close: |a, n| { crate::cold::gone(a, n); drop(a, n); protect(a, n, 0); }, own: |a, n| { TOP.fetch_max(a + n, Ordering::Relaxed); crate::cold::guest(a, n, 3, false, true); } });
}
static GHOST: AtomicUsize = AtomicUsize::new(0);
static TOP: AtomicUsize = AtomicUsize::new(0);
/// Where that is, and how many pages of it can be packed: big blocks of the app
pub fn ghosts() -> (usize, usize) { let l = GHOST.load(Ordering::Relaxed); (l, TOP.load(Ordering::Relaxed).saturating_sub(l) / PAGE) }
/// The same for its other blocks (a64/blok.rs in the core)
fn blocks() {
    const LEN: usize = 1 << 30;
    const SPAN: usize = 64 << 10;
    let p = unsafe { libc::mmap(std::ptr::null_mut(), LEN + SPAN, 0, libc::MAP_PRIVATE | libc::MAP_ANON, -1, 0) };
    if p == libc::MAP_FAILED { return; }
    let lo = (p as usize).next_multiple_of(SPAN);
    BLOCKS.store(lo, Ordering::Relaxed);
    tinydroid_core::a64::blocks::provide(tinydroid_core::a64::blocks::Space { lo, len: LEN, open: |a, n| { if !protect(a, n, 3) { return false; } BLOCKS_END.fetch_max(a + n, Ordering::Relaxed); crate::cold::guest(a, n, 3, false, true); true }, empty: crate::cold::vacate, table: reserve, grow: commit });
}
static BLOCKS: AtomicUsize = AtomicUsize::new(0);
static BLOCKS_END: AtomicUsize = AtomicUsize::new(0);
/// Where they are, and how many pages of that place are in use
pub fn block_pages() -> (usize, usize) { let l = BLOCKS.load(Ordering::Relaxed); (l, BLOCKS_END.load(Ordering::Relaxed).saturating_sub(l) / PAGE) }
/// Hear about faults from now on.
pub fn catch() {
    static ONCE: AtomicBool = AtomicBool::new(false);
    if ONCE.swap(true, Ordering::Relaxed) { return; }
    unsafe {
        for sig in [libc::SIGSEGV, libc::SIGBUS] {
            let mut s: libc::sigaction = std::mem::zeroed();
            s.sa_sigaction = segv as *const () as usize;
            s.sa_flags = libc::SA_SIGINFO | libc::SA_NODEFER;
            libc::sigaction(sig, &s, std::ptr::null_mut());
        }
    }
}
/// The last words: the address nobody could help with, and the place in the program. Without asking for memory.
#[cold]
unsafe fn fell(a: usize, _ctx: *mut c_void) {
    static ONCE: AtomicBool = AtomicBool::new(false);
    if ONCE.swap(true, Ordering::Relaxed) { return; }
    let mut l = [0u8; 64];
    let mut n = 0;
    let mut hex = |s: &str, v: usize| { for c in s.bytes() { l[n] = c; n += 1; } for k in (0..12).rev() { l[n] = b"0123456789abcdef"[v >> (k * 4) & 15]; n += 1; } };
    hex("tinydroid: no memory at ", a);
    l[n] = b'\n';
    libc::write(2, l.as_ptr() as *const c_void, n + 1);
    let mut b = [std::ptr::null_mut(); 40];
    let k = backtrace(b.as_mut_ptr(), 40);
    backtrace_symbols_fd(b.as_ptr(), k, 2);
}
extern "C" fn segv(_: c_int, i: *mut libc::siginfo_t, ctx: *mut c_void) {
    unsafe {
        let a = (*i).si_addr() as usize;
        // ghost.rs needs the lock of the device, so it is asked last
        if crate::cold::fault(a) || tinydroid_core::ghost::fault(a) || tinydroid_core::ghost::there(a) { return; }
        // code of an app that touched what is not there (only where there is a translator)
        #[cfg(target_arch = "x86_64")]
        if crate::os::code::resume(ctx, a) { return; }
        fell(a, ctx);
    }
}
