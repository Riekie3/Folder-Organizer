//! Multi-monitor enumeration via Win32 `EnumDisplayMonitors` and
//! `GetMonitorInfoW`.
//!
//! Ports the Win32 enumeration half of `App/Services/MonitorService.cs`,
//! producing [`MonitorDescriptor`] values with the exact same stable keys
//! (device name with any leading `\\.\` stripped, or `MONITOR_N`), display
//! names (`Display N` / `Display N (Primary)`), bounds, work areas, and
//! per-monitor DPI scales.

use std::mem::size_of;

use gf_core::layout::{MonitorDescriptor, RectInt};
use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
};
use windows::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;
use windows::core::BOOL;

use crate::{capture, desktop};

/// Enumerates all currently attached display monitors, falling back to the
/// primary work area if `EnumDisplayMonitors` returns no entries.
pub fn enumerate_monitors() -> Vec<MonitorDescriptor> {
    let mut list: Vec<MonitorDescriptor> = Vec::new();
    // SAFETY: `list` lives on this stack for the synchronous duration of
    // `EnumDisplayMonitors`; `monitor_enum_proc` only appends to it.
    let _ = unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(monitor_enum_proc),
            LPARAM(&mut list as *mut Vec<MonitorDescriptor> as isize),
        )
    };

    if list.is_empty() {
        let work = rect_from_win32(desktop::primary_work_area());
        list.push(MonitorDescriptor {
            key: "PRIMARY".to_owned(),
            name: "Primary Display".to_owned(),
            bounds: work,
            work_area: work,
            is_primary: true,
            dpi_scale: capture::primary_monitor_scale(),
        });
    }

    list
}

/// Normalises a Win32 `MONITORINFOEXW::szDevice` string into the stable monitor
/// key used by `MonitorService.cs`.
pub(crate) fn normalise_device_key(raw_device: &str, one_based_index: usize) -> String {
    let stripped = raw_device.strip_prefix(r"\\.\").unwrap_or(raw_device);
    if stripped.trim().is_empty() {
        format!("MONITOR_{one_based_index}")
    } else {
        stripped.to_owned()
    }
}

fn wide_z_to_string(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

fn rect_from_win32(rc: RECT) -> RectInt {
    RectInt::new(rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top)
}

unsafe extern "system" fn monitor_enum_proc(
    hmon: HMONITOR,
    _hdc: HDC,
    _clip: *mut RECT,
    data: LPARAM,
) -> BOOL {
    let list_ptr = data.0 as *mut Vec<MonitorDescriptor>;
    if list_ptr.is_null() {
        return BOOL(0);
    }

    let mut ex = MONITORINFOEXW::default();
    ex.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: `ex` is a `MONITORINFOEXW` whose leading field is `MONITORINFO`
    // with `cbSize = size_of::<MONITORINFOEXW>()`, which `GetMonitorInfoW`
    // inspects to fill the extended struct.
    let ok = unsafe { GetMonitorInfoW(hmon, &mut ex.monitorInfo as *mut MONITORINFO) }.as_bool();
    if ok {
        // SAFETY: `list_ptr` points to the caller's live `Vec` on the stack of
        // `enumerate_monitors` for the duration of this synchronous callback.
        let list = unsafe { &mut *list_ptr };
        let index = list.len() + 1;
        let raw_device = wide_z_to_string(&ex.szDevice);
        let key = normalise_device_key(&raw_device, index);
        let is_primary = (ex.monitorInfo.dwFlags & MONITORINFOF_PRIMARY) != 0;
        let name = if is_primary {
            format!("Display {index} (Primary)")
        } else {
            format!("Display {index}")
        };
        list.push(MonitorDescriptor {
            key,
            name,
            bounds: rect_from_win32(ex.monitorInfo.rcMonitor),
            work_area: rect_from_win32(ex.monitorInfo.rcWork),
            is_primary,
            dpi_scale: capture::monitor_scale(hmon),
        });
    }

    BOOL(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_key_strips_win32_prefix_and_falls_back() {
        assert_eq!(normalise_device_key(r"\\.\DISPLAY1", 1), "DISPLAY1");
        assert_eq!(normalise_device_key("DISPLAY2", 2), "DISPLAY2");
        assert_eq!(normalise_device_key(r"\\.\   ", 3), "MONITOR_3");
        assert_eq!(normalise_device_key("", 4), "MONITOR_4");
    }

    #[test]
    fn enumerate_monitors_returns_at_least_one_valid_primary_monitor() {
        let monitors = enumerate_monitors();
        assert!(!monitors.is_empty());
        assert!(monitors.iter().any(|m| m.is_primary));
        for monitor in &monitors {
            assert!(!monitor.key.is_empty());
            assert!(!monitor.key.starts_with(r"\\.\"));
            assert!(monitor.bounds.width > 0);
            assert!(monitor.bounds.height > 0);
            assert!(monitor.work_area.width > 0);
            assert!(monitor.work_area.height > 0);
            assert!(monitor.dpi_scale > 0.0);
        }
    }
}
