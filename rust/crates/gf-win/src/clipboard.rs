//! Safe Unicode text helpers over the Win32 clipboard (`CF_UNICODETEXT`).

use std::ptr;

use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::CF_UNICODETEXT;

struct ClipboardGuard;

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        // SAFETY: closes the clipboard opened by OpenClipboard on this thread.
        let _ = unsafe { CloseClipboard() };
    }
}

/// Reads plain Unicode text from the Windows clipboard, returning `None` if
/// unavailable or not text.
pub fn get_text(owner: Option<HWND>) -> Option<String> {
    // SAFETY: `owner` is either None or a valid window handle; guard closes it.
    unsafe { OpenClipboard(owner) }.ok()?;
    let _guard = ClipboardGuard;

    // SAFETY: CF_UNICODETEXT returns an HGLOBAL owned by the clipboard while open.
    let handle = unsafe { GetClipboardData(CF_UNICODETEXT.0 as u32) }.ok()?;
    let hglobal = HGLOBAL(handle.0);
    // SAFETY: locks the clipboard's HGLOBAL for reading.
    let ptr = unsafe { GlobalLock(hglobal) } as *const u16;
    if ptr.is_null() {
        return None;
    }
    let mut len = 0usize;
    // SAFETY: CF_UNICODETEXT data is NUL-terminated UTF-16; cap at 1M code units.
    let text = unsafe {
        while len < 1_048_576 && *ptr.add(len) != 0 {
            len += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len))
    };
    // SAFETY: matches GlobalLock above.
    let _ = unsafe { GlobalUnlock(hglobal) };
    Some(text)
}

/// Writes Unicode text to the Windows clipboard (`CF_UNICODETEXT`).
pub fn set_text(owner: Option<HWND>, text: &str) -> bool {
    // SAFETY: `owner` is either None or a valid window handle; guard closes it.
    if unsafe { OpenClipboard(owner) }.is_err() {
        return false;
    }
    let _guard = ClipboardGuard;

    // SAFETY: empties the opened clipboard before setting new data.
    if unsafe { EmptyClipboard() }.is_err() {
        return false;
    }
    let utf16: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let byte_len = utf16.len() * std::mem::size_of::<u16>();
    // SAFETY: allocates moveable global memory for SetClipboardData.
    let Ok(hglobal) = (unsafe { GlobalAlloc(GMEM_MOVEABLE, byte_len) }) else {
        return false;
    };
    // SAFETY: locks our freshly allocated HGLOBAL.
    let dst = unsafe { GlobalLock(hglobal) } as *mut u16;
    if dst.is_null() {
        // SAFETY: frees the unhanded allocation on lock failure.
        let _ = unsafe { GlobalFree(Some(hglobal)) };
        return false;
    }
    // SAFETY: `dst` has `utf16.len()` u16 elements and does not overlap `utf16`.
    unsafe { ptr::copy_nonoverlapping(utf16.as_ptr(), dst, utf16.len()) };
    // SAFETY: unlocks before transferring ownership to Windows.
    let _ = unsafe { GlobalUnlock(hglobal) };

    // SAFETY: on success Windows owns `hglobal`; on failure we free it.
    if unsafe { SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(hglobal.0))) }.is_err() {
        // SAFETY: SetClipboardData failed so we still own `hglobal`.
        let _ = unsafe { GlobalFree(Some(hglobal)) };
        return false;
    }
    true
}
