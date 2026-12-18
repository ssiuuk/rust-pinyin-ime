//! Thread-affine state for COM objects.
//!
//! `windows-rs` requires every COM object to be `Send + Sync`. TSF text services
//! are registered as apartment-threaded (STA): TSF only calls them on the thread
//! that created them, so their state (COM pointers, windows, `RefCell`s) never
//! crosses threads. `Sta<T>` records the owning thread and asserts this in debug
//! builds.

use std::ops::Deref;
use std::thread::ThreadId;

pub struct Sta<T> {
    owner: ThreadId,
    value: T,
}

// SAFETY: see module docs; access is confined to the creating STA thread.
unsafe impl<T> Send for Sta<T> {}
unsafe impl<T> Sync for Sta<T> {}

impl<T> Sta<T> {
    pub fn new(value: T) -> Self {
        Sta { owner: std::thread::current().id(), value }
    }
}

impl<T> Deref for Sta<T> {
    type Target = T;
    fn deref(&self) -> &T {
        debug_assert_eq!(std::thread::current().id(), self.owner, "STA object used from another thread");
        &self.value
    }
}
