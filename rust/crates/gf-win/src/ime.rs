//! Win32 IMM32 helpers for positioning the IME composition candidate window at
//! the active text caret (required for CJK/Chinese input on custom controls).

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::UI::Input::Ime::{
    CFS_POINT, COMPOSITIONFORM, ImmGetContext, ImmReleaseContext, ImmSetCompositionWindow,
};

/// Moves the IME composition/candidate window for `hwnd` to client pixel
/// coordinates `(x_px, y_px)`.
pub fn set_composition_pos(hwnd: HWND, x_px: i32, y_px: i32) {
    // SAFETY: `hwnd` is a live window handle on this thread; ImmReleaseContext
    // always pairs with a non-null HIMC.
    let himc = unsafe { ImmGetContext(hwnd) };
    if himc.is_invalid() {
        return;
    }
    let form = COMPOSITIONFORM {
        dwStyle: CFS_POINT,
        ptCurrentPos: POINT { x: x_px, y: y_px },
        rcArea: RECT::default(),
    };
    // SAFETY: `himc` is valid and `form` lives for the call.
    let _ = unsafe { ImmSetCompositionWindow(himc, &form) };
    // SAFETY: releases the context obtained from ImmGetContext.
    let _ = unsafe { ImmReleaseContext(hwnd, himc) };
}
