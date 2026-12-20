// SPDX-License-Identifier: MIT
// Derived from warp-terminal `crates/warpui/src/windowing/winit/windows/window_ext.rs` @ 5bb7bcc6a — adapted for MatterLite.
// Original: Copyright (C) 2020-2026 Denver Technologies, Inc.

use windows::Win32::Foundation::{COLORREF, FALSE, HWND, TRUE};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAK, DwmSetWindowAttribute};
use windows::Win32::UI::WindowsAndMessaging::{
    FLASHW_STOP, FLASHWINFO, FlashWindowEx, GWL_EXSTYLE, GetWindowLongPtrW, LWA_ALPHA,
    SetLayeredWindowAttributes, SetWindowLongPtrW, WS_EX_LAYERED,
};
use windows_core::BOOL;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Invalid WindowHandle")]
    InvalidWindowHandle,
    #[error("Unknown error")]
    Other(#[from] windows::core::Error),
}

/// Extension trait for Windows specific logic on a [`winit::window::Window`].
pub trait WindowExt {
    /// "Cloaks" the window. A cloaked window is one that is invisible, but can still be drawn to.
    fn set_cloaked(&self, cloaked: bool) -> Result<(), Error>;

    /// Sets the window's uniform opacity (`0.0` fully transparent, `1.0` fully
    /// opaque) using a layered window. Unlike `set_cloaked` or hiding, this keeps
    /// the window in the z-order and does not change focus, which is what the
    /// cross-window tab-drag preview relies on while hovering over a target
    /// window's tab bar.
    fn set_alpha(&self, alpha: f32) -> Result<(), Error>;

    /// Stops the taskbar button's flashing (MatterLite). winit's `request_user_attention(None)`
    /// does nothing while the window is active, which is when the flash has to stop.
    fn stop_flashing(&self) -> Result<(), Error>;
}

impl WindowExt for Window {
    fn set_cloaked(&self, cloaked: bool) -> Result<(), Error> {
        let Ok(RawWindowHandle::Win32(handle)) = self
            .window_handle()
            .map(|window_handle| window_handle.as_raw())
        else {
            return Err(Error::InvalidWindowHandle);
        };

        let value = if cloaked { TRUE } else { FALSE };
        unsafe {
            DwmSetWindowAttribute(
                HWND(handle.hwnd.get() as _),
                DWMWA_CLOAK,
                &value as *const BOOL as *const _,
                size_of::<BOOL>() as u32,
            )?
        }

        Ok(())
    }

    fn stop_flashing(&self) -> Result<(), Error> {
        let Ok(RawWindowHandle::Win32(handle)) = self
            .window_handle()
            .map(|window_handle| window_handle.as_raw())
        else {
            return Err(Error::InvalidWindowHandle);
        };
        let info = FLASHWINFO {
            cbSize: size_of::<FLASHWINFO>() as u32,
            hwnd: HWND(handle.hwnd.get() as _),
            dwFlags: FLASHW_STOP,
            uCount: 0,
            dwTimeout: 0,
        };
        // SAFETY: `hwnd` is a valid top-level window handle obtained from winit. The return
        // value is the window's state before the call, not an error.
        unsafe {
            let _ = FlashWindowEx(&info);
        }
        Ok(())
    }

    fn set_alpha(&self, alpha: f32) -> Result<(), Error> {
        let Ok(RawWindowHandle::Win32(handle)) = self
            .window_handle()
            .map(|window_handle| window_handle.as_raw())
        else {
            return Err(Error::InvalidWindowHandle);
        };

        let hwnd = HWND(handle.hwnd.get() as _);
        let alpha_byte = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;

        // SAFETY: `hwnd` is a valid top-level window handle obtained from winit.
        // `SetLayeredWindowAttributes` requires the `WS_EX_LAYERED` extended
        // style, so add it if it isn't already present. We intentionally leave
        // the style set afterwards: a fully-opaque (alpha 255) layered window
        // composites identically on DWM, which avoids the repaint quirks of
        // toggling the style off when restoring opacity.
        unsafe {
            let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            if ex_style & (WS_EX_LAYERED.0 as isize) == 0 {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex_style | (WS_EX_LAYERED.0 as isize));
            }
            SetLayeredWindowAttributes(hwnd, COLORREF(0), alpha_byte, LWA_ALPHA)?;
        }

        Ok(())
    }
}
