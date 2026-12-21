//! OLE `IDropTarget` registration for accepting `CF_HDROP` file drops from
//! Windows Explorer onto desktop folder tiles (R4.6) and the folder popup (R5.5).

use std::path::PathBuf;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{HWND, POINTL, S_OK};
use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, TYMED_HGLOBAL};
use windows::Win32::System::Ole::{
    CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_NONE, IDropTarget,
    IDropTarget_Impl, RegisterDragDrop, ReleaseStgMedium, RevokeDragDrop,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::core::{Ref, Result, implement};

/// Events delivered to a registered file-drop window on the UI thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileDropEvent {
    /// A drag carrying `CF_HDROP` files entered the window.
    DragEnter,
    /// The drag left the window or finished without dropping.
    DragLeave,
    /// One or more filesystem paths were dropped onto the window.
    DropFiles(Vec<PathBuf>),
}

/// Active OLE `RegisterDragDrop` registration; calls `RevokeDragDrop` on drop.
pub struct FileDropRegistration {
    hwnd: HWND,
}

impl Drop for FileDropRegistration {
    fn drop(&mut self) {
        if !self.hwnd.0.is_null() {
            // SAFETY: revokes the drop target registered on `self.hwnd` on this
            // UI thread; ignores errors if the window was already destroyed.
            let _ = unsafe { RevokeDragDrop(self.hwnd) };
        }
    }
}

/// Registers an OLE `IDropTarget` on `hwnd` that accepts `CF_HDROP` file drops.
///
/// The calling thread must have called [`crate::com::OleApartment::init`].
pub fn register_file_drop(
    hwnd: HWND,
    on_event: impl Fn(FileDropEvent) + Send + Sync + 'static,
) -> Result<FileDropRegistration> {
    let target: IDropTarget = FileDropTarget {
        accepts: AtomicBool::new(false),
        on_event: Box::new(on_event),
    }
    .into();
    // SAFETY: `hwnd` is a valid window created on this OLE-initialised thread
    // and `target` implements `IDropTarget`.
    unsafe { RegisterDragDrop(hwnd, &target) }?;
    Ok(FileDropRegistration { hwnd })
}

fn hdrop_format_etc() -> FORMATETC {
    FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    }
}

/// Reads all file paths from an `HDROP` handle via `DragQueryFileW`.
///
/// # Safety
/// `hdrop` must be a valid `HDROP` global memory handle containing a `DROPFILES`
/// structure (for example from `IDataObject::GetData` for `CF_HDROP`).
pub unsafe fn extract_hdrop_paths(hdrop: HDROP) -> Vec<PathBuf> {
    if hdrop.0.is_null() {
        return Vec::new();
    }
    // SAFETY: `0xFFFF_FFFF` queries the file count from `hdrop`.
    let count = unsafe { DragQueryFileW(hdrop, u32::MAX, None) };
    let mut paths = Vec::with_capacity(count as usize);
    for i in 0..count {
        // SAFETY: queries character length (excluding NUL) for entry `i`.
        let len = unsafe { DragQueryFileW(hdrop, i, None) };
        if len == 0 {
            continue;
        }
        let mut buf = vec![0u16; (len as usize) + 1];
        // SAFETY: `buf` has room for `len + 1` UTF-16 code units.
        let written = unsafe { DragQueryFileW(hdrop, i, Some(&mut buf)) };
        if written > 0 {
            let text = String::from_utf16_lossy(&buf[..written as usize]);
            if !text.is_empty() {
                paths.push(PathBuf::from(text));
            }
        }
    }
    paths
}

#[implement(IDropTarget)]
struct FileDropTarget {
    accepts: AtomicBool,
    on_event: Box<dyn Fn(FileDropEvent) + Send + Sync>,
}

impl FileDropTarget {
    fn preferred_effect(allowed: DROPEFFECT) -> DROPEFFECT {
        let wanted = DROPEFFECT_COPY | DROPEFFECT_LINK;
        let masked = allowed & wanted;
        if masked != DROPEFFECT_NONE {
            masked
        } else {
            DROPEFFECT_COPY
        }
    }
}

impl IDropTarget_Impl for FileDropTarget_Impl {
    fn DragEnter(
        &self,
        pdataobj: Ref<IDataObject>,
        _grfkeystate: MODIFIERKEYS_FLAGS,
        _pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> Result<()> {
        let format = hdrop_format_etc();
        let has_files = pdataobj.as_ref().is_some_and(|obj| {
            // SAFETY: `format` is a valid stack `FORMATETC` querying `CF_HDROP`.
            unsafe { obj.QueryGetData(&format) == S_OK }
        });
        self.accepts.store(has_files, Ordering::SeqCst);
        if !pdweffect.is_null() {
            // SAFETY: COM contract guarantees `pdweffect` is a writable pointer.
            unsafe {
                *pdweffect = if has_files {
                    FileDropTarget::preferred_effect(*pdweffect)
                } else {
                    DROPEFFECT_NONE
                };
            }
        }
        if has_files {
            (self.on_event)(FileDropEvent::DragEnter);
        }
        Ok(())
    }

    fn DragOver(
        &self,
        _grfkeystate: MODIFIERKEYS_FLAGS,
        _pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> Result<()> {
        if !pdweffect.is_null() {
            // SAFETY: COM contract guarantees `pdweffect` is a writable pointer.
            unsafe {
                *pdweffect = if self.accepts.load(Ordering::SeqCst) {
                    FileDropTarget::preferred_effect(*pdweffect)
                } else {
                    DROPEFFECT_NONE
                };
            }
        }
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        let was_accepting = self.accepts.swap(false, Ordering::SeqCst);
        if was_accepting {
            (self.on_event)(FileDropEvent::DragLeave);
        }
        Ok(())
    }

    fn Drop(
        &self,
        pdataobj: Ref<IDataObject>,
        _grfkeystate: MODIFIERKEYS_FLAGS,
        _pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> Result<()> {
        self.accepts.store(false, Ordering::SeqCst);
        (self.on_event)(FileDropEvent::DragLeave);

        let format = hdrop_format_etc();
        let mut dropped_paths = Vec::new();
        if let Some(obj) = pdataobj.as_ref() {
            // SAFETY: requests `CF_HDROP` storage medium and always releases it below.
            if let Ok(mut stg) = unsafe { obj.GetData(&format) } {
                if stg.tymed == TYMED_HGLOBAL.0 as u32 {
                    // SAFETY: `stg.tymed == TYMED_HGLOBAL` selects the `hGlobal` union arm.
                    let hglobal = unsafe { stg.u.hGlobal };
                    // SAFETY: `hglobal` contains a `DROPFILES` buffer for `CF_HDROP`.
                    dropped_paths = unsafe { extract_hdrop_paths(HDROP(hglobal.0)) };
                }
                // SAFETY: frees the `STGMEDIUM` returned by `IDataObject::GetData`.
                unsafe { ReleaseStgMedium(&mut stg) };
            }
        }

        if !pdweffect.is_null() {
            // SAFETY: COM contract guarantees `pdweffect` is a writable pointer.
            unsafe {
                *pdweffect = if dropped_paths.is_empty() {
                    DROPEFFECT_NONE
                } else {
                    FileDropTarget::preferred_effect(*pdweffect)
                };
            }
        }
        if !dropped_paths.is_empty() {
            (self.on_event)(FileDropEvent::DropFiles(dropped_paths));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::size_of;

    use windows::Win32::Foundation::GlobalFree;
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    use windows::Win32::UI::Shell::DROPFILES;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_POPUP,
    };
    use windows::core::w;

    use crate::com::OleApartment;

    #[test]
    fn register_and_revoke_file_drop_succeeds_under_ole_apartment() {
        let _ole = OleApartment::init().expect("OLE apartment");
        // SAFETY: creates a plain hidden STATIC window on this thread for OLE registration.
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!("gf-drop-test"),
                WS_POPUP,
                0,
                0,
                16,
                16,
                None,
                None,
                None,
                None,
            )
        }
        .expect("test window");
        let reg = register_file_drop(hwnd, |_| {}).expect("RegisterDragDrop");
        drop(reg);
        // SAFETY: destroys the test window created above.
        let _ = unsafe { DestroyWindow(hwnd) };
    }

    #[test]
    fn extract_hdrop_paths_reads_unicode_dropfiles_buffer() {
        let expected = [r"C:\Temp\alpha.txt", r"C:\Temp\beta folder"];
        let mut wide: Vec<u16> = Vec::new();
        for path in expected {
            wide.extend(path.encode_utf16());
            wide.push(0);
        }
        wide.push(0); // double-NUL terminator

        let header_size = size_of::<DROPFILES>();
        let total_bytes = header_size + wide.len() * 2;
        // SAFETY: allocates a movable HGLOBAL holding a valid wide DROPFILES header + paths.
        let hglobal = unsafe { GlobalAlloc(GMEM_MOVEABLE, total_bytes) }.expect("GlobalAlloc");
        let ptr = unsafe { GlobalLock(hglobal) } as *mut u8;
        assert!(!ptr.is_null());
        unsafe {
            let header = DROPFILES {
                pFiles: header_size as u32,
                pt: Default::default(),
                fNC: false.into(),
                fWide: true.into(),
            };
            ptr::write(ptr.cast::<DROPFILES>(), header);
            ptr::copy_nonoverlapping(
                wide.as_ptr().cast::<u8>(),
                ptr.add(header_size),
                wide.len() * 2,
            );
            let _ = GlobalUnlock(hglobal);
        }

        // SAFETY: `hglobal` is a valid `DROPFILES` `HDROP` buffer; freed right after.
        let parsed = unsafe { extract_hdrop_paths(HDROP(hglobal.0)) };
        unsafe {
            let _ = GlobalFree(Some(hglobal));
        }

        assert_eq!(
            parsed,
            vec![
                PathBuf::from(r"C:\Temp\alpha.txt"),
                PathBuf::from(r"C:\Temp\beta folder")
            ]
        );
    }
}
