//! The next free port for a forward whose port is taken on this machine (F4.2).
//!
//! It asks the local system only: a listener is bound on the loopback address and dropped at
//! once. Nothing is sent to any machine.

use std::net::{Ipv4Addr, TcpListener};

/// How many ports after the taken one are tried.
const TRIES: u16 = 50;

/// Whether nothing on this machine listens on `port` now.
pub(super) fn is_free(port: u16) -> bool {
    TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok()
}

/// A loopback check for the inline draft. Other bind failures cannot determine availability.
pub(super) fn availability(port: u16) -> Option<bool> {
    match TcpListener::bind((Ipv4Addr::LOCALHOST, port)) {
        Ok(_) => Some(true),
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => Some(false),
        Err(_) => None,
    }
}

/// The first port after `taken` that `free` accepts and `skip` (the ports other rules of the host
/// already name) does not hold. `None` when none of the next few is.
pub(super) fn next_free(taken: u16, skip: &[u16], free: impl Fn(u16) -> bool) -> Option<u16> {
    (1..=TRIES)
        .filter_map(|step| taken.checked_add(step))
        .find(|port| !skip.contains(port) && free(*port))
}

/// A port held for a test, with the next few free: from a range the system gives to no program that
/// asks for just any port (those start at 32768 on Linux and 49152 on macOS), and never the same one
/// for two tests of a run.
#[cfg(test)]
pub(super) fn held_for_test() -> (TcpListener, u16) {
    use std::sync::atomic::{AtomicU16, Ordering};
    const FIRST: u16 = 20_000;
    const BLOCKS: u16 = 1_000;
    const BLOCK: u16 = 10;
    static NEXT: AtomicU16 = AtomicU16::new(0);
    let start = (std::process::id() % u32::from(BLOCKS)) as u16;
    for _ in 0..BLOCKS {
        let block = (start + NEXT.fetch_add(1, Ordering::Relaxed)) % BLOCKS;
        let port = FIRST + block * BLOCK;
        if (port + 1..port + BLOCK).all(is_free)
            && let Ok(held) = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
        {
            return (held, port);
        }
    }
    panic!("no ten free ports in a row");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_next_port_is_the_first_that_is_free_and_not_another_rules() {
        assert_eq!(next_free(3000, &[], |_| true), Some(3001));
        assert_eq!(next_free(3000, &[3001], |_| true), Some(3002));
        assert_eq!(next_free(3000, &[], |p| p >= 3005), Some(3005));
        assert_eq!(next_free(3000, &[], |_| false), None);
        assert_eq!(
            next_free(65535, &[], |_| true),
            None,
            "no port past the last"
        );
    }

    #[test]
    fn a_port_a_program_holds_is_not_free() {
        let (held, port) = held_for_test();
        assert!(!is_free(port));
        drop(held);
        assert!(is_free(port));
    }
}
