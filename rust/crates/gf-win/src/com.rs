//! COM apartment helpers.
//!
//! The C# entry point is marked `[STAThread]`. The Rust entry point calls
//! [`ComApartment::init_apartment`] first and holds the guard until exit.

use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::core::Result;

/// A thread's single-threaded COM apartment, uninitialised on drop.
pub struct ComApartment {
    _private: (),
}

impl ComApartment {
    /// `CoInitializeEx(NULL, COINIT_APARTMENTTHREADED)`. `S_FALSE` (already
    /// initialised on this thread) is success and is still balanced by
    /// `CoUninitialize` on drop, as COM requires.
    pub fn init_apartment() -> Result<Self> {
        // SAFETY: no reserved value is passed and COINIT_APARTMENTTHREADED is a valid concurrency model.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        hr.ok().map(|()| Self { _private: () })
    }
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        // SAFETY: runs on the thread that called CoInitializeEx, balancing that call.
        unsafe { CoUninitialize() };
    }
}
