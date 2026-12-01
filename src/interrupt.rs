//! Notices a Ctrl-C while one command waits, without taking the signal for the whole process.
//!
//! `milo task new` watches only the stretch in which it has created something and
//! is waiting on Rex. Outside a `Watch` the default action of SIGINT is untouched, and
//! dropping the `Watch` puts the previous action back.

use std::sync::atomic::{AtomicBool, Ordering};

static RAISED: AtomicBool = AtomicBool::new(false);

/// Whether an interrupt arrived while a `Watch` was held.
pub(crate) fn raised() -> bool {
    RAISED.load(Ordering::Relaxed)
}

/// Holds SIGINT as a flag to be read instead of an end to the process.
#[cfg(unix)]
pub(crate) struct Watch(libc::sigaction);

#[cfg(unix)]
extern "C" fn note(_: libc::c_int) {
    RAISED.store(true, Ordering::Relaxed);
}

#[cfg(unix)]
impl Watch {
    /// Starts watching, or `None` when the signal action could not be changed. The
    /// handler leaves out `SA_RESTART`, so a wait on a pipe or a child ends at once.
    pub(crate) fn start() -> Option<Self> {
        RAISED.store(false, Ordering::Relaxed);
        // SAFETY: A zeroed sigaction is valid once its handler and mask are filled in.
        let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
        action.sa_sigaction = note as *const () as usize;
        // SAFETY: sa_mask is writable storage for the empty signal set.
        unsafe { libc::sigemptyset(&mut action.sa_mask) };
        // SAFETY: sigaction writes the previous action into this zeroed storage.
        let mut previous: libc::sigaction = unsafe { std::mem::zeroed() };
        // SAFETY: Both pointers refer to initialized sigaction values.
        (unsafe { libc::sigaction(libc::SIGINT, &action, &mut previous) } == 0).then_some(Self(previous))
    }
}

#[cfg(unix)]
impl Drop for Watch {
    fn drop(&mut self) {
        // SAFETY: The saved action came from sigaction for the same signal.
        unsafe { libc::sigaction(libc::SIGINT, &self.0, std::ptr::null_mut()) };
    }
}

#[cfg(not(unix))]
pub(crate) struct Watch;

#[cfg(not(unix))]
impl Watch {
    pub(crate) fn start() -> Option<Self> {
        None
    }
}
