//! The kernel's uevent netlink socket, read in the Kobo's poll loop for the
//! cable (what the messages mean: `kobo_power.rs`). Like KOReader's libue
//! (koreader-base `input/libue.h`): kernel messages only (group 1), a
//! large receive buffer, and an overrun (`ENOBUFS`) reported so the caller
//! forgets what it knew.

use std::collections::HashSet;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};

use super::super::kobo_power::{CableEvent, parse_uevent, unmatched_power_uevent};

/// Maximum distinct unmatched USB/power uevents logged per session.
const MAX_UNMATCHED_LOG: usize = 32;

pub struct Uevents {
    fd: OwnedFd,
    seen_unmatched: HashSet<String>,
}

impl Uevents {
    pub fn open() -> io::Result<Self> {
        // SAFETY: plain socket(2); the fd is owned right after.
        let raw = unsafe {
            libc::socket(
                libc::AF_NETLINK,
                libc::SOCK_DGRAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
                libc::NETLINK_KOBJECT_UEVENT,
            )
        };
        if raw < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `raw` is a new fd nothing else owns.
        let fd = unsafe { OwnedFd::from_raw_fd(raw) };
        // The kernel allocates it lazily; a failure only risks overruns.
        let size: libc::c_int = 4 * 1024 * 1024;
        // SAFETY: the option value is a c_int of the given size.
        unsafe {
            libc::setsockopt(
                raw,
                libc::SOL_SOCKET,
                libc::SO_RCVBUFFORCE,
                (&raw const size).cast(),
                size_of::<libc::c_int>() as libc::socklen_t,
            );
        }
        // SAFETY: an all-zero sockaddr_nl is valid; pid 0 lets the kernel
        // pick the port.
        let mut addr: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
        addr.nl_family = libc::AF_NETLINK as libc::sa_family_t;
        addr.nl_groups = 1;
        // SAFETY: addr is a sockaddr_nl of the given size.
        let rc =
            unsafe { libc::bind(raw, (&raw const addr).cast(), size_of::<libc::sockaddr_nl>() as libc::socklen_t) };
        if rc < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { fd, seen_unmatched: HashSet::new() })
    }

    pub fn fd(&self) -> RawFd {
        self.fd.as_raw_fd()
    }

    /// Reads every waiting message: the cable events, and whether some were
    /// lost.
    pub fn read(&mut self, out: &mut Vec<CableEvent>) -> io::Result<bool> {
        let mut buf = [0u8; 8192];
        let mut lost = false;
        loop {
            // SAFETY: buf is writable for its length.
            let n = unsafe { libc::recv(self.fd(), buf.as_mut_ptr().cast(), buf.len(), 0) };
            if n < 0 {
                let e = io::Error::last_os_error();
                match e.raw_os_error() {
                    Some(libc::EAGAIN) => return Ok(lost),
                    Some(libc::EINTR) => continue,
                    Some(libc::ENOBUFS) => lost = true,
                    _ => return Err(e),
                }
                continue;
            }
            let msg = &buf[..n as usize];
            if let Some(event) = parse_uevent(msg) {
                out.push(event);
            } else if self.seen_unmatched.len() < MAX_UNMATCHED_LOG
                && let Some(desc) = unmatched_power_uevent(msg)
                && self.seen_unmatched.insert(desc.clone())
            {
                log::info!("uevent (unmatched): {desc}");
            }
        }
    }
}
