//! COM apartment helpers.
//!
//! The C# entry point is marked `[STAThread]`. The Rust entry point calls
//! [`ComApartment::init_apartment`] first and holds the guard until exit.

use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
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

/// A thread's OLE apartment (`OleInitialize`), which also initialises a
/// single-threaded COM apartment and enables OLE drag-and-drop
/// (`RegisterDragDrop`) and clipboard operations. Balanced by `OleUninitialize`
/// on drop.
pub struct OleApartment {
    _private: (),
}

impl OleApartment {
    /// Calls `OleInitialize(NULL)` on the current thread.
    pub fn init() -> Result<Self> {
        // SAFETY: reserved argument must be `None`; enables STA COM + OLE on this thread.
        unsafe { OleInitialize(None) }.map(|()| Self { _private: () })
    }
}

impl Drop for OleApartment {
    fn drop(&mut self) {
        // SAFETY: balances the `OleInitialize` call on this thread.
        unsafe { OleUninitialize() };
    }
}
