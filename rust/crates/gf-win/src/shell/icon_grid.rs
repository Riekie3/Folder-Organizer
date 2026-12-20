//! Read-only reader for Windows Explorer's desktop icon grid via
//! `IShellWindows::FindWindowSW(SWC_DESKTOP)` → `IFolderView` / `IFolderView2`.
//!
//! Ports `Native/Shell/DesktopIconGrid.cs`. Read-only: never moves, selects,
//! or modifies any desktop icon.

use std::mem::ManuallyDrop;

use gf_core::layout::RectInt;
use windows::Win32::Foundation::{POINT, S_OK};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Com::{
    CLSCTX_LOCAL_SERVER, CoCreateInstance, CoTaskMemFree, IServiceProvider,
};
use windows::Win32::System::Variant::{VARIANT, VARIANT_0, VARIANT_0_0, VARIANT_0_0_0, VT_I4};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    FOLDERVIEWMODE, FWF_NOICONS, IEnumIDList, IFolderView, IFolderView2, IShellBrowser,
    IShellWindows, SID_STopLevelBrowser, SVGIO_ALLVIEW, SWC_DESKTOP, SWFO_NEEDDISPATCH,
    ShellWindows,
};
use windows::core::Interface;

use crate::desktop::DesktopWindows;

const DEFAULT_ICON_SIZE: i32 = 48;

/// What Explorer's desktop icon view reports, in screen pixels: the grid cell
/// size and the cell rectangle each desktop icon occupies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopIconSnapshot {
    pub cell_width: i32,
    pub cell_height: i32,
    pub cells: Vec<RectInt>,
    /// True when Windows' "Auto arrange icons" option is enabled.
    pub auto_arrange: bool,
    /// True when "Show desktop icons" is off (`FWF_NOICONS`).
    pub icons_hidden: bool,
    /// Icon size in DIPs (`48` for Windows' "Medium icons").
    pub icon_size: i32,
}

/// Reads the desktop icon grid through Explorer's documented `IFolderView`.
///
/// Must be called on a thread with an initialised COM apartment (STA).
/// Returns `Err(reason)` naming which step failed, matching
/// `DesktopIconGrid.TryRead(out string failure)`.
pub fn try_read() -> Result<DesktopIconSnapshot, String> {
    // SAFETY: Creates the out-of-process Explorer `ShellWindows` COM object on
    // the caller's COM apartment.
    let shell_windows: IShellWindows =
        unsafe { CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER) }
            .map_err(|e| format!("no IShellWindows ({e})"))?;

    let loc = variant_i32(0); // CSIDL_DESKTOP
    let root = VARIANT::default();
    let mut hwnd = 0i32;
    // SAFETY: `loc` and `root` are valid initialized `VARIANT`s for the call
    // (`VT_I4` and `VT_EMPTY` hold no heap allocations); `hwnd` is a valid out pointer.
    let dispatch = unsafe {
        shell_windows.FindWindowSW(&loc, &root, SWC_DESKTOP, &mut hwnd, SWFO_NEEDDISPATCH)
    }
    .map_err(|e| format!("desktop window not found ({e})"))?;

    let provider: IServiceProvider = dispatch
        .cast()
        .map_err(|_| "desktop window not found".to_owned())?;

    // SAFETY: Queries Explorer's top-level shell browser service from the desktop
    // window's `IServiceProvider`.
    let shell_browser: IShellBrowser = unsafe { provider.QueryService(&SID_STopLevelBrowser) }
        .map_err(|e| format!("no shell browser ({e})"))?;

    // SAFETY: Obtains the desktop's active `IShellView`.
    let shell_view = unsafe { shell_browser.QueryActiveShellView() }
        .map_err(|e| format!("no folder view ({e})"))?;

    let folder_view: IFolderView = shell_view.cast().map_err(|_| "no folder view".to_owned())?;

    let mut spacing = POINT::default();
    // SAFETY: `spacing` is a valid out pointer for `IFolderView::GetSpacing`.
    unsafe { folder_view.GetSpacing(&mut spacing) }.map_err(|e| format!("no spacing ({e})"))?;
    if spacing.x <= 0 || spacing.y <= 0 {
        return Err("no spacing".to_owned());
    }

    // `GetAutoArrange` returns `S_OK` (0) when on and `S_FALSE` (1) when off.
    // Call through the vtable so `S_FALSE` is not collapsed into `Ok(())`.
    // SAFETY: `folder_view` is a valid COM interface pointer on this thread.
    let auto_arrange = unsafe {
        (Interface::vtable(&folder_view).GetAutoArrange)(Interface::as_raw(&folder_view)) == S_OK
    };

    let mut icon_size = DEFAULT_ICON_SIZE;
    let mut flags = 0u32;
    if let Ok(view2) = folder_view.cast::<IFolderView2>() {
        let mut mode = FOLDERVIEWMODE::default();
        let mut size = 0i32;
        // SAFETY: `mode` and `size` are valid out pointers.
        if unsafe { view2.GetViewModeAndIconSize(&mut mode, &mut size) }.is_ok() && size > 0 {
            icon_size = size;
        }
        // SAFETY: `view2` is a valid `IFolderView2` COM object.
        if let Ok(folder_flags) = unsafe { view2.GetCurrentFolderFlags() } {
            flags = folder_flags;
        }
    }

    // Positions are client coordinates of the icon list inside the desktop view.
    let desktop = DesktopWindows::find();
    let list = if !desktop.list_view.0.is_null() {
        desktop.list_view
    } else {
        desktop.def_view
    };
    if list.0.is_null() {
        return Err("no desktop list view".to_owned());
    }
    let mut origin = POINT::default();
    // SAFETY: `list` is a live shell window handle and `origin` is a valid pointer.
    let _ = unsafe { ClientToScreen(list, &mut origin) };

    // An item's position is its icon's top-left. The icon is centred in its cell,
    // and its size is in DIPs, so convert it with the desktop's DPI to find the
    // cell's left edge (matching `DesktopIconGrid.cs`).
    // SAFETY: `GetDpiForWindow` accepts any HWND and returns 0 on failure.
    let dpi = unsafe { GetDpiForWindow(list) };
    let effective_dpi = if dpi == 0 { 96.0 } else { f64::from(dpi) };
    let icon_px = (f64::from(icon_size) * effective_dpi / 96.0).round_ties_even() as i32;
    let cell_inset = ((spacing.x - icon_px) / 2).max(0);

    let mut cells = Vec::new();
    // SAFETY: Enumerates all desktop item PIDLs in read-only mode.
    if let Ok(enum_ids) = unsafe { folder_view.Items::<IEnumIDList>(SVGIO_ALLVIEW) } {
        loop {
            let mut pidl_slot: [*mut ITEMIDLIST; 1] = [std::ptr::null_mut()];
            let mut fetched = 0u32;
            // SAFETY: `pidl_slot` has room for one PIDL pointer and `fetched` is a valid out pointer.
            let hr = unsafe { enum_ids.Next(&mut pidl_slot, Some(&mut fetched)) };
            if hr != S_OK || fetched != 1 || pidl_slot[0].is_null() {
                break;
            }
            let pidl = pidl_slot[0];
            // SAFETY: `pidl` was just returned by `IEnumIDList::Next` and is freed below.
            if let Ok(pos) = unsafe { folder_view.GetItemPosition(pidl as *const ITEMIDLIST) } {
                cells.push(RectInt::new(
                    origin.x + pos.x - cell_inset,
                    origin.y + pos.y,
                    spacing.x,
                    spacing.y,
                ));
            }
            // SAFETY: Each PIDL returned by `IEnumIDList::Next` is task-allocator memory.
            unsafe { CoTaskMemFree(Some(pidl.cast())) };
        }
    }

    Ok(DesktopIconSnapshot {
        cell_width: spacing.x,
        cell_height: spacing.y,
        cells,
        auto_arrange,
        icons_hidden: (flags & (FWF_NOICONS.0 as u32)) != 0,
        icon_size,
    })
}

fn variant_i32(value: i32) -> VARIANT {
    VARIANT {
        Anonymous: VARIANT_0 {
            Anonymous: ManuallyDrop::new(VARIANT_0_0 {
                vt: VT_I4,
                wReserved1: 0,
                wReserved2: 0,
                wReserved3: 0,
                Anonymous: VARIANT_0_0_0 { lVal: value },
            }),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::com::ComApartment;
    use crate::desktop::DesktopWindows;

    #[test]
    fn try_read_returns_positive_grid_spacing_and_icon_size_when_explorer_is_running() {
        let _com = ComApartment::init_apartment().expect("STA COM apartment");
        if !DesktopWindows::find().is_valid() {
            // Headless / CI without Explorer shell: ensure graceful Err rather than panic.
            let _ = try_read();
            return;
        }
        let snapshot = try_read().expect("Explorer desktop icon grid should be readable");
        assert!(snapshot.cell_width > 0, "cell width must be positive");
        assert!(snapshot.cell_height > 0, "cell height must be positive");
        assert!(
            (16..=256).contains(&snapshot.icon_size),
            "icon size {} DIPs should be within 16..=256",
            snapshot.icon_size
        );
        for cell in &snapshot.cells {
            assert_eq!(cell.width, snapshot.cell_width);
            assert_eq!(cell.height, snapshot.cell_height);
        }
    }
}
