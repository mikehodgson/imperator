//! Coordination for child launches that temporarily expose inheritable handles.

use std::io;
use std::sync::{Mutex, MutexGuard};

static SPAWN: Mutex<()> = Mutex::new(());

/// Serializes a process launch with any temporary change to handle inheritance.
/// Release the guard immediately after spawning, never across an await or wait.
///
/// # Errors
///
/// Returns an error if another thread panicked during a launch.
pub fn spawn_guard() -> io::Result<MutexGuard<'static, ()>> {
    SPAWN
        .lock()
        .map_err(|_| io::Error::other("external process launch lock poisoned"))
}
