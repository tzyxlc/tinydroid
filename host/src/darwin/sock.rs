//! Sockets on macOS and iOS. Nothing blocks; errors are the error numbers of the system (as the guest gets them, it
//! is told which ones they are elsewhere). A pipe stands in for the bell that Linux makes with `eventfd`.
use std::ffi::c_int;
use std::os::fd::RawFd;
use std::sync::atomic::{AtomicI32, Ordering};
pub type Sock = RawFd;
type Addr = ([u8; 4], u16);
fn last() -> i32 { std::io::Error::last_os_error().raw_os_error().unwrap_or(5) }
fn sys(r: isize) -> Result<usize, i32> { if r < 0 { Err(last()) } else { Ok(r as usize) } }
fn addr(a: Addr) -> libc::sockaddr_in { let mut s: libc::sockaddr_in = unsafe { std::mem::zeroed() }; s.sin_family = libc::AF_INET as u8; s.sin_port = a.1.to_be(); s.sin_addr.s_addr = u32::from_ne_bytes(a.0); s }
fn back(a: &libc::sockaddr_in) -> Addr { (a.sin_addr.s_addr.to_ne_bytes(), u16::from_be(a.sin_port)) }
/// Nothing here may end the program when the other side is gone
const NOSIGNAL: i32 = 0;
pub fn open(udp: bool) -> Result<Sock, i32> {
    let s = sys(unsafe { libc::socket(libc::AF_INET, if udp { libc::SOCK_DGRAM } else { libc::SOCK_STREAM }, 0) } as isize)? as Sock;
    unsafe {
        libc::fcntl(s, libc::F_SETFD, libc::FD_CLOEXEC);
        let fl = libc::fcntl(s, libc::F_GETFL);
        libc::fcntl(s, libc::F_SETFL, fl | libc::O_NONBLOCK);
        if !udp { let on = 1i32; libc::setsockopt(s, libc::SOL_SOCKET, libc::SO_NOSIGPIPE, &on as *const _ as *const _, 4); let on = 1i32; libc::setsockopt(s, libc::IPPROTO_TCP, libc::TCP_NODELAY, &on as *const _ as *const _, 4); }
        if udp { let on = 1i32; libc::setsockopt(s, libc::SOL_SOCKET, libc::SO_BROADCAST, &on as *const _ as *const _, 4); }
    }
    watch(s);
    Ok(s)
}
// ---- the bell: one pipe that tells when something has happened to any socket of the apps ----
static BELL: AtomicI32 = AtomicI32::new(-1);
static DOOR: AtomicI32 = AtomicI32::new(-1);
fn bell() -> i32 { BELL.load(Ordering::Relaxed) }
fn hang() {
    let mut p = [0i32; 2];
    if unsafe { libc::pipe(p.as_mut_ptr()) } != 0 { return; }
    for f in p { unsafe { libc::fcntl(f, libc::F_SETFD, libc::FD_CLOEXEC); let fl = libc::fcntl(f, libc::F_GETFL); libc::fcntl(f, libc::F_SETFL, fl | libc::O_NONBLOCK); } }
    BELL.store(p[0], Ordering::Relaxed);
    DOOR.store(p[1], Ordering::Relaxed);
}
/// A socket is watched with `poll` as a whole, so there is nothing to add (Linux needs to know each one)
pub fn watch(_s: Sock) { door(); }
/// Is there anything that could ring?
pub fn belled() -> bool { bell() >= 0 }
/// Has it rung since somebody asked last?
pub fn rang() -> bool {
    let b = bell();
    if b < 0 { return false; }
    let mut any = false;
    let mut v = [0u8; 256];
    loop { let n = unsafe { libc::read(b, v.as_mut_ptr() as *mut _, v.len()) }; if n <= 0 { return any; } any = true; }
}
/// Now there is a bell, whether there are sockets or not.
pub fn door() { if bell() < 0 { hang(); } }
/// Ring it: something is there that nobody would notice otherwise. From any thread, once there is a door
pub fn stir() { ring(); }
fn ring() { let d = DOOR.load(Ordering::Relaxed); if d >= 0 { let v = 1u8; unsafe { libc::write(d, &v as *const _ as *const _, 1); } } }
/// Sleep so long, or until the bell rings.
pub fn rest(ns: u64) { if bell() < 0 && HANDS.load(Ordering::Relaxed) < 0 { std::thread::sleep(std::time::Duration::from_nanos(ns)); } else { wait(&[], ns); } }
pub fn connect(s: Sock, to: Addr) -> Result<(), i32> { let a = addr(to); sys(unsafe { libc::connect(s, &a as *const _ as *const _, std::mem::size_of_val(&a) as u32) } as isize).map(|_| ()) }
/// Datagrams may come from anybody again.
pub fn part(s: Sock) -> Result<(), i32> { let mut a = addr(([0; 4], 0)); a.sin_family = libc::AF_UNSPEC as _; sys(unsafe { libc::connect(s, &a as *const _ as *const _, std::mem::size_of_val(&a) as u32) } as isize).map(|_| ()) }
pub fn send(s: Sock, b: &[u8]) -> Result<usize, i32> { sys(unsafe { libc::send(s, b.as_ptr() as *const _, b.len(), NOSIGNAL) }) }
pub fn send_to(s: Sock, b: &[u8], to: Addr) -> Result<usize, i32> { let a = addr(to); sys(unsafe { libc::sendto(s, b.as_ptr() as *const _, b.len(), NOSIGNAL, &a as *const _ as *const _, std::mem::size_of_val(&a) as u32) }) }
pub fn recv(s: Sock, b: &mut [u8], peek: bool) -> Result<(usize, Addr), i32> {
    let mut a = addr(([0; 4], 0));
    let mut l = std::mem::size_of_val(&a) as u32;
    let n = sys(unsafe { libc::recvfrom(s, b.as_mut_ptr() as *mut _, b.len(), if peek { libc::MSG_PEEK } else { 0 }, &mut a as *mut _ as *mut _, &mut l) })?;
    Ok((n, back(&a)))
}
/// What poll says about reading and writing
pub fn ready(s: Sock) -> u16 { let mut p = libc::pollfd { fd: s, events: libc::POLLIN | libc::POLLOUT, revents: 0 }; unsafe { libc::poll(&mut p, 1, 0); } p.revents as u16 }
/// How much there is to read; of datagrams the first one
pub fn avail(s: Sock) -> usize { let mut n = 0i32; unsafe { libc::ioctl(s, libc::FIONREAD, &mut n); } n.max(0) as usize }
/// Does somebody want to connect?
pub fn knock(s: Sock) -> bool { ready(s) & 1 != 0 }
/// How a connection that was started ended: an error number, 0 if it is there, None while it is on its way.
pub fn connected(s: Sock) -> Option<i32> {
    let mut p = libc::pollfd { fd: s, events: libc::POLLOUT, revents: 0 };
    if unsafe { libc::poll(&mut p, 1, 0) } <= 0 { return None; }
    let (mut e, mut l) = (0i32, 4u32);
    unsafe { libc::getsockopt(s, libc::SOL_SOCKET, libc::SO_ERROR, &mut e as *mut _ as *mut _, &mut l); }
    Some(e)
}
pub fn name(s: Sock) -> Addr { let mut a = addr(([0; 4], 0)); let mut l = std::mem::size_of_val(&a) as u32; unsafe { libc::getsockname(s, &mut a as *mut _ as *mut _, &mut l); } back(&a) }
pub fn shut(s: Sock, how: i32) { unsafe { libc::shutdown(s, how); } }
pub fn close(s: Sock) { unsafe { libc::close(s); } }
/// This socket ends with this process.
pub fn alone(s: Sock) { unsafe { libc::fcntl(s, libc::F_SETFD, libc::FD_CLOEXEC); } }
/// Look a name up without waiting: `done` gets the addresses on another thread.
pub fn lookup(h: &str, done: impl FnOnce(Vec<Vec<u8>>) + Send + 'static) { let (h, a) = (h.to_string(), crate::cold::blind()); std::thread::spawn(move || { let r = resolve(&h); drop(a); done(r); ring(); }); }
/// Hand out answers that have come in; here the other thread does that.
pub fn answers() {}
/// The servers that this computer asks for names
pub fn resolvers() -> Vec<[u8; 4]> {
    let s = std::fs::read_to_string("/etc/resolv.conf").unwrap_or_default();
    s.lines().filter_map(|l| l.trim().strip_prefix("nameserver")).filter_map(|a| a.trim().parse::<std::net::Ipv4Addr>().ok()).map(|a| a.octets()).take(3).collect()
}
pub fn resolve(h: &str) -> Vec<Vec<u8>> { use std::net::ToSocketAddrs; (h, 0).to_socket_addrs().map_or(vec![], |i| i.filter_map(|a| if let std::net::IpAddr::V4(i) = a.ip() { Some(i.octets().to_vec()) } else { None }).collect()) }
/// The bell of the other hands (tinydroid_core::hands), if there are any: it has nothing to do with sockets
static HANDS: AtomicI32 = AtomicI32::new(-1);
static HANDS_DOOR: AtomicI32 = AtomicI32::new(-1);
pub fn crowd() {
    if HANDS.load(Ordering::Relaxed) >= 0 { return; }
    let mut p = [0i32; 2];
    if unsafe { libc::pipe(p.as_mut_ptr()) } != 0 { return; }
    for f in p { unsafe { libc::fcntl(f, libc::F_SETFD, libc::FD_CLOEXEC); let fl = libc::fcntl(f, libc::F_GETFL); libc::fcntl(f, libc::F_SETFL, fl | libc::O_NONBLOCK); } }
    HANDS.store(p[0], Ordering::Relaxed);
    HANDS_DOOR.store(p[1], Ordering::Relaxed);
    tinydroid_core::hands::bell(|| { let d = HANDS_DOOR.load(Ordering::Relaxed); if d >= 0 { let v = 1u8; unsafe { libc::write(d, &v as *const _ as *const _, 1); } } });
}
/// Sleep until there is something on one of these, the bell rings or `ns` are over; true: writing matters, too.
pub fn wait(l: &[(Sock, bool)], ns: u64) {
    let mut p: Vec<_> = l.iter().map(|(s, w)| libc::pollfd { fd: *s, events: libc::POLLIN | if *w { libc::POLLOUT } else { 0 }, revents: 0 }).collect();
    if bell() >= 0 { p.push(libc::pollfd { fd: bell(), events: libc::POLLIN, revents: 0 }); }
    let h = HANDS.load(Ordering::Relaxed);
    if h >= 0 { p.push(libc::pollfd { fd: h, events: libc::POLLIN, revents: 0 }); }
    let ms = (ns / 1_000_000) as c_int;
    tinydroid_core::hands::sleep(|| unsafe {
        libc::poll(p.as_mut_ptr(), p.len() as u32, ms);
        if h >= 0 && p.last().is_some_and(|x| x.revents != 0) { let mut v = [0u8; 8]; libc::read(h, v.as_mut_ptr() as *mut _, 8); }
    });
}
