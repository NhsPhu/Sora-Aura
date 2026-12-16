use std::ffi::c_void;
use std::path::{Path, PathBuf};

use tracing::{debug, info, warn};
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETDESKWALLPAPER, SPI_SETDESKWALLPAPER, SPIF_SENDCHANGE, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    SystemParametersInfoW,
};

use crate::host::DesktopError;
use crate::monitors::utf16_slice_to_string;

/// Captures the user's native Windows static wallpaper path on daemon startup and restores it
/// cleanly on exit, `WM_QUERYENDSESSION`, or panic unwind (`architecture.md` §4.3).
#[derive(Debug, Clone)]
pub struct WallpaperGuard {
    original_wallpaper: Option<PathBuf>,
    restored: bool,
    restore_on_drop: bool,
}

impl WallpaperGuard {
    /// Captures the active native Windows desktop wallpaper path via
    /// `SystemParametersInfoW(SPI_GETDESKWALLPAPER)`. Does not modify the desktop.
    pub fn capture_current() -> Result<Self, DesktopError> {
        let mut buf = vec![0u16; 1024];
        unsafe {
            SystemParametersInfoW(
                SPI_GETDESKWALLPAPER,
                buf.len() as u32,
                Some(buf.as_mut_ptr().cast::<c_void>()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
            .map_err(|e| DesktopError::Win32Error {
                context: "SystemParametersInfoW(SPI_GETDESKWALLPAPER)",
                code: e.code().0,
            })?;
        }

        let raw = utf16_slice_to_string(&buf);
        let original_wallpaper = if raw.trim().is_empty() {
            None
        } else {
            Some(PathBuf::from(raw))
        };

        debug!(?original_wallpaper, "Captured native Windows desktop wallpaper");
        Ok(Self {
            original_wallpaper,
            restored: false,
            restore_on_drop: false,
        })
    }

    /// Constructs a guard from an explicit path (useful in tests or restoring from saved state).
    pub fn from_path(path: Option<PathBuf>) -> Self {
        Self {
            original_wallpaper: path,
            restored: false,
            restore_on_drop: false,
        }
    }

    /// Returns the captured native static wallpaper path, if any (`None` means solid-color desktop).
    pub fn original_path(&self) -> Option<&Path> {
        self.original_wallpaper.as_deref()
    }

    /// Returns whether [`Self::restore`] has already been called.
    pub fn is_restored(&self) -> bool {
        self.restored
    }

    /// Enables or disables automatic restoration when this guard is dropped (e.g. during panic unwind).
    pub fn set_restore_on_drop(&mut self, enable: bool) {
        self.restore_on_drop = enable;
    }

    /// Restores the previously captured Windows static wallpaper via
    /// `SystemParametersInfoW(SPI_SETDESKWALLPAPER)` (idempotent across repeat calls).
    pub fn restore(&mut self) -> Result<(), DesktopError> {
        if self.restored {
            return Ok(());
        }
        self.restore_force()
    }

    /// Forces a call to `SystemParametersInfoW(SPI_SETDESKWALLPAPER)` even if already restored.
    pub fn restore_force(&mut self) -> Result<(), DesktopError> {
        let mut wide: Vec<u16> = match &self.original_wallpaper {
            Some(path) if path.exists() => path
                .to_string_lossy()
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect(),
            Some(missing) => {
                warn!(
                    ?missing,
                    "Original wallpaper file no longer exists; refreshing desktop shell background"
                );
                vec![0u16]
            }
            None => vec![0u16],
        };

        unsafe {
            SystemParametersInfoW(
                SPI_SETDESKWALLPAPER,
                0,
                Some(wide.as_mut_ptr().cast::<c_void>()),
                SPIF_SENDCHANGE,
            )
            .map_err(|e| DesktopError::Win32Error {
                context: "SystemParametersInfoW(SPI_SETDESKWALLPAPER)",
                code: e.code().0,
            })?;
        }

        self.restored = true;
        info!(
            path = ?self.original_wallpaper,
            "Restored native Windows static desktop wallpaper"
        );
        Ok(())
    }
}

impl Drop for WallpaperGuard {
    fn drop(&mut self) {
        if self.restore_on_drop && !self.restored {
            let _ = self.restore();
        }
    }
}
