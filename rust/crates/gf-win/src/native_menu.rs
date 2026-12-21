//! Temporary native Win32 popup context menu (`CreatePopupMenu` /
//! `TrackPopupMenuEx`) used in Phase 4 (R4.7) for the desktop tile menu and
//! "Move to Monitor" submenu until Phase 7 (R7.1) replaces all native menus
//! with the custom glass context menu.

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, HMENU, MF_CHECKED, MF_GRAYED, MF_POPUP,
    MF_SEPARATOR, MF_STRING, SetForegroundWindow, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenuEx,
};
use windows::core::PCWSTR;

/// One entry in a native Win32 popup menu.
#[derive(Clone, Debug)]
pub enum NativeMenuItem {
    Action {
        id: u32,
        label: String,
        checked: bool,
        enabled: bool,
    },
    Submenu {
        label: String,
        items: Vec<NativeMenuItem>,
    },
    Separator,
}

impl NativeMenuItem {
    pub fn action(id: u32, label: impl Into<String>) -> Self {
        Self::Action {
            id,
            label: label.into(),
            checked: false,
            enabled: true,
        }
    }

    pub fn checkable(id: u32, label: impl Into<String>, checked: bool) -> Self {
        Self::Action {
            id,
            label: label.into(),
            checked,
            enabled: true,
        }
    }

    pub fn submenu(label: impl Into<String>, items: Vec<NativeMenuItem>) -> Self {
        Self::Submenu {
            label: label.into(),
            items,
        }
    }
}

/// Shows a modal Win32 popup menu at physical screen position `(x, y)` and
/// returns the chosen command `id`, or `None` if dismissed.
pub fn show_popup_menu(owner: HWND, x: i32, y: i32, items: &[NativeMenuItem]) -> Option<u32> {
    let menu = build_menu(items)?;
    // SAFETY: `SetForegroundWindow` ensures the menu dismisses cleanly when the
    // user clicks outside (standard Win32 `TrackPopupMenuEx` requirement).
    let _ = unsafe { SetForegroundWindow(owner) };
    let flags = (TPM_RETURNCMD | TPM_RIGHTBUTTON).0;
    // SAFETY: `menu` is a valid HMENU and `owner` is a live window on this thread.
    let result = unsafe { TrackPopupMenuEx(menu, flags, x, y, owner, None) };
    // SAFETY: `DestroyMenu` recursively destroys `menu` and all attached submenus.
    let _ = unsafe { DestroyMenu(menu) };
    let cmd = result.0 as u32;
    if cmd == 0 { None } else { Some(cmd) }
}

fn build_menu(items: &[NativeMenuItem]) -> Option<HMENU> {
    // SAFETY: creates a new empty Win32 popup menu.
    let menu = unsafe { CreatePopupMenu() }.ok()?;
    for item in items {
        match item {
            NativeMenuItem::Separator => {
                // SAFETY: `menu` is valid; appends a separator line.
                let _ = unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()) };
            }
            NativeMenuItem::Action {
                id,
                label,
                checked,
                enabled,
            } => {
                let wide = wide_null(label);
                let mut flags = MF_STRING;
                if *checked {
                    flags |= MF_CHECKED;
                }
                if !*enabled {
                    flags |= MF_GRAYED;
                }
                // SAFETY: `menu` is valid and `wide` is NUL-terminated for the call.
                let _ = unsafe { AppendMenuW(menu, flags, *id as usize, PCWSTR(wide.as_ptr())) };
            }
            NativeMenuItem::Submenu {
                label,
                items: children,
            } => {
                if let Some(sub) = build_menu(children) {
                    let wide = wide_null(label);
                    // SAFETY: transfers ownership of `sub` into `menu` (destroyed with `menu`).
                    if unsafe { AppendMenuW(menu, MF_POPUP, sub.0 as usize, PCWSTR(wide.as_ptr())) }
                        .is_err()
                    {
                        // SAFETY: `AppendMenuW` failed so ownership of `sub` was not transferred.
                        let _ = unsafe { DestroyMenu(sub) };
                    }
                }
            }
        }
    }
    Some(menu)
}

fn wide_null(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_and_destroy_nested_native_popup_menu_succeeds() {
        let items = vec![
            NativeMenuItem::action(1, "Open"),
            NativeMenuItem::submenu(
                "Move to Monitor",
                vec![
                    NativeMenuItem::checkable(100, "Display 1 (Primary)", true),
                    NativeMenuItem::checkable(101, "Display 2", false),
                ],
            ),
            NativeMenuItem::Separator,
            NativeMenuItem::action(2, "Exit GlassFolders"),
        ];
        let menu = build_menu(&items).expect("build HMENU");
        // SAFETY: frees the menu and its submenu.
        unsafe { DestroyMenu(menu) }.expect("DestroyMenu");
    }
}
