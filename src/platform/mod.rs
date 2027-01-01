use crate::error::Result;
use tracing::info;

/// Name of the single HKCU Run value owned by NetPulse.
pub const RUN_VALUE_NAME: &str = "NetPulse";
/// Per-user Windows Run key (no administrator rights required).
pub const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

/// Builds the exact HKCU Run command line for NetPulse auto-start.
///
/// The executable path is always quoted (it may contain spaces) and the
/// `--minimized` flag is appended so startup goes straight to the tray/widget.
/// Pure function so the quoting rules are unit-testable without the registry.
pub fn startup_command_line(exe_path: &std::path::Path, minimized: bool) -> String {
    let quoted = format!("\"{}\"", exe_path.display());
    if minimized {
        format!("{quoted} --minimized")
    } else {
        quoted
    }
}

/// Returns true when the NetPulse HKCU Run value currently exists.
/// Read-only, unprivileged; used to reconcile the Settings toggle with the
/// real registry state at startup.
#[cfg(windows)]
pub fn is_start_with_windows_enabled() -> bool {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};

    let subkey: Vec<u16> = OsStr::new(RUN_SUBKEY)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let value_name: Vec<u16> = OsStr::new(RUN_VALUE_NAME)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let mut buffer = [0u16; 1024];
    let mut size_bytes = (buffer.len() * 2) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            PCWSTR(value_name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr() as *mut _),
            Some(&mut size_bytes),
        )
    };
    // A present, non-empty REG_SZ (at least the terminating wide char pair).
    status.is_ok() && size_bytes >= 2
}

#[cfg(not(windows))]
pub fn is_start_with_windows_enabled() -> bool {
    false
}

/// Configures Windows per-user auto-start via `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`
/// without requiring administrator privileges.
///
/// Only the single `NetPulse` value is ever touched. Enabling writes
/// `"<current_exe>" --minimized`; disabling deletes the value and treats an
/// already-missing value as success. The key is created if a stripped profile
/// somehow lacks the Run key.
#[cfg(windows)]
pub fn set_start_with_windows(enabled: bool) -> Result<()> {
    use crate::error::NetPulseError;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
        KEY_QUERY_VALUE, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
    };

    let subkey: Vec<u16> = OsStr::new(RUN_SUBKEY)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let value_name: Vec<u16> = OsStr::new(RUN_VALUE_NAME)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        let mut hkey = HKEY::default();
        let status = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            0,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE | KEY_QUERY_VALUE,
            None,
            &mut hkey,
            None,
        );
        if status.is_err() {
            return Err(NetPulseError::WindowsApi(format!(
                "Failed to open/create HKCU Run registry key: {status:?}"
            )));
        }

        if enabled {
            let exe = std::env::current_exe()?;
            let cmd = startup_command_line(&exe, true);
            let data: Vec<u16> = OsStr::new(&cmd)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let byte_slice = std::slice::from_raw_parts(data.as_ptr() as *const u8, data.len() * 2);
            let set_res = RegSetValueExW(
                hkey,
                PCWSTR(value_name.as_ptr()),
                0,
                REG_SZ,
                Some(byte_slice),
            );
            let _ = RegCloseKey(hkey);
            if set_res.is_err() {
                return Err(NetPulseError::WindowsApi(format!(
                    "RegSetValueExW failed: {set_res:?}"
                )));
            }
            info!("Enabled NetPulse Windows startup entry: {cmd}");
        } else {
            let del = RegDeleteValueW(hkey, PCWSTR(value_name.as_ptr()));
            let _ = RegCloseKey(hkey);
            if del.is_err() && del != windows::Win32::Foundation::ERROR_FILE_NOT_FOUND {
                return Err(NetPulseError::WindowsApi(format!(
                    "RegDeleteValueW failed: {del:?}"
                )));
            }
            info!("Removed NetPulse Windows startup entry");
        }
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn set_start_with_windows(enabled: bool) -> Result<()> {
    info!("Startup registration requested (enabled={enabled}); Windows-only no-op on this OS");
    Ok(())
}

/// Reads the physical-screen bounding rectangle `(x, y, width, height)` of a
/// top-level window found by its exact title. Used to persist widget position
/// after a native `WindowMoveArea` drag.
#[cfg(windows)]
pub fn window_rect_by_title(title: &str) -> Option<(i32, i32, i32, i32)> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, GetWindowRect};

    let wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let hwnd = FindWindowW(PCWSTR::null(), PCWSTR(wide.as_ptr())).ok()?;
        if hwnd.0.is_null() {
            return None;
        }
        let mut rect = RECT::default();
        GetWindowRect(hwnd, &mut rect).ok()?;
        Some((
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
        ))
    }
}

#[cfg(not(windows))]
pub fn window_rect_by_title(_title: &str) -> Option<(i32, i32, i32, i32)> {
    None
}

/// Raw 32x32 RGBA tray/window icon (generated from `assets/netpulse.png` and
/// committed) so no runtime image decoder is required.
#[cfg(windows)]
const APP_ICON_RGBA: &[u8] = include_bytes!("../../assets/netpulse-tray-32.rgba");
#[cfg(windows)]
const APP_ICON_SIZE: u32 = 32;

/// Creates one 32bpp `HICON` from top-down RGBA bytes. The returned icon is
/// intentionally never destroyed: it is cached and shared by every window.
#[cfg(windows)]
unsafe fn create_rgba_icon(
    rgba: &[u8],
    width: u32,
    height: u32,
) -> Option<windows::Win32::UI::WindowsAndMessaging::HICON> {
    use windows::Win32::Graphics::Gdi::{
        CreateBitmap, CreateDIBSection, DeleteObject, GetDC, ReleaseDC, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HGDIOBJ,
    };
    use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, ICONINFO};

    let pixel_count = (width as usize) * (height as usize);
    if rgba.len() < pixel_count * 4 {
        return None;
    }

    let bi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32), // top-down DIB
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    // windows 0.58 generic handle params take concrete (default/null) handles.
    let null_hwnd = windows::Win32::Foundation::HWND::default();
    let hdc = GetDC(null_hwnd);
    let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
    let color_bitmap = match CreateDIBSection(
        hdc,
        &bi,
        DIB_RGB_COLORS,
        &mut bits,
        windows::Win32::Foundation::HANDLE::default(),
        0,
    ) {
        Ok(bmp) => bmp,
        Err(_) => {
            ReleaseDC(null_hwnd, hdc);
            return None;
        }
    };
    ReleaseDC(null_hwnd, hdc);

    if bits.is_null() {
        let _ = DeleteObject(HGDIOBJ(color_bitmap.0));
        return None;
    }

    // Source RGBA -> DIB BGRA.
    let dest = std::slice::from_raw_parts_mut(bits as *mut u8, pixel_count * 4);
    for i in 0..pixel_count {
        let s = i * 4;
        dest[s] = rgba[s + 2];
        dest[s + 1] = rgba[s + 1];
        dest[s + 2] = rgba[s];
        dest[s + 3] = rgba[s + 3];
    }

    let mask_bitmap = CreateBitmap(width as i32, height as i32, 1, 1, None);
    let icon_info = ICONINFO {
        fIcon: true.into(),
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: mask_bitmap,
        hbmColor: color_bitmap,
    };

    let icon = CreateIconIndirect(&icon_info).ok();
    // CreateIconIndirect copies the bitmaps, so the GDI objects can be released.
    let _ = DeleteObject(HGDIOBJ(color_bitmap.0));
    let _ = DeleteObject(HGDIOBJ(mask_bitmap.0));
    icon
}

/// Enumerates this process's visible top-level windows (dashboard + widget)
/// and assigns the shared NetPulse icon to both icon slots. Returns the number
/// of windows updated. Safe to call repeatedly: the HICON is created once and
/// cached in an atomic.
#[cfg(windows)]
pub fn apply_app_icons_to_process_windows() -> usize {
    use std::sync::atomic::{AtomicIsize, Ordering};
    use windows::Win32::Foundation::{BOOL, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowThreadProcessId, IsWindowVisible, SendMessageW, ICON_BIG, ICON_SMALL,
        WM_SETICON,
    };

    static CACHED_ICON: AtomicIsize = AtomicIsize::new(0);

    let icon_handle = {
        let cached = CACHED_ICON.load(Ordering::SeqCst);
        if cached != 0 {
            windows::Win32::UI::WindowsAndMessaging::HICON(cached as *mut core::ffi::c_void)
        } else {
            let created = unsafe { create_rgba_icon(APP_ICON_RGBA, APP_ICON_SIZE, APP_ICON_SIZE) };
            match created {
                Some(hicon) => {
                    CACHED_ICON.store(hicon.0 as isize, Ordering::SeqCst);
                    hicon
                }
                None => return 0,
            }
        }
    };

    let mut updated = 0usize;

    // EnumWindows passes the cached HICON through LPARAM; the callback applies
    // it to every visible top-level window owned by this process.
    static UPDATED_COUNT: AtomicIsize = AtomicIsize::new(0);
    UPDATED_COUNT.store(0, Ordering::SeqCst);

    unsafe extern "system" fn counting_proc(
        hwnd: windows::Win32::Foundation::HWND,
        lparam: LPARAM,
    ) -> BOOL {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == std::process::id() && IsWindowVisible(hwnd).as_bool() {
            let icon =
                windows::Win32::UI::WindowsAndMessaging::HICON(lparam.0 as *mut core::ffi::c_void);
            SendMessageW(
                hwnd,
                WM_SETICON,
                WPARAM(ICON_SMALL as usize),
                LPARAM(icon.0 as isize),
            );
            SendMessageW(
                hwnd,
                WM_SETICON,
                WPARAM(ICON_BIG as usize),
                LPARAM(icon.0 as isize),
            );
            UPDATED_COUNT.fetch_add(1, Ordering::SeqCst);
        }
        BOOL(1)
    }

    let result = unsafe { EnumWindows(Some(counting_proc), LPARAM(icon_handle.0 as isize)) };
    if result.is_ok() {
        updated = UPDATED_COUNT.load(Ordering::SeqCst) as usize;
    }
    updated
}

#[cfg(not(windows))]
pub fn apply_app_icons_to_process_windows() -> usize {
    0
}

/// Applies native Win32 extended window styles to the floating desktop widget:
/// - `WS_EX_TOPMOST` (always-on-top)
/// - `WS_EX_LAYERED` + `SetLayeredWindowAttributes` (configurable alpha opacity)
/// - `WS_EX_TRANSPARENT` (optional click-through mode)
/// - `WS_EX_TOOLWINDOW` (keeps widget out of Alt+Tab and taskbar clutter)
#[cfg(windows)]
pub fn apply_floating_widget_styles(
    hwnd_raw: isize,
    always_on_top: bool,
    opacity: f32,
    click_through: bool,
) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowLongW, SetLayeredWindowAttributes, SetWindowLongW, SetWindowPos, GWL_EXSTYLE,
        HWND_NOTOPMOST, HWND_TOPMOST, LWA_ALPHA, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
    };

    unsafe {
        let hwnd = HWND(hwnd_raw as *mut _);
        let mut ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        ex_style |= WS_EX_LAYERED.0 | WS_EX_TOOLWINDOW.0;
        if click_through {
            ex_style |= WS_EX_TRANSPARENT.0;
        } else {
            ex_style &= !WS_EX_TRANSPARENT.0;
        }
        SetWindowLongW(hwnd, GWL_EXSTYLE, ex_style as i32);

        let alpha = (opacity.clamp(0.35, 1.0) * 255.0).round() as u8;
        let _ = SetLayeredWindowAttributes(
            hwnd,
            windows::Win32::Foundation::COLORREF(0),
            alpha,
            LWA_ALPHA,
        );

        let z_order = if always_on_top {
            HWND_TOPMOST
        } else {
            HWND_NOTOPMOST
        };
        let _ = SetWindowPos(
            hwnd,
            z_order,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

#[cfg(not(windows))]
pub fn apply_floating_widget_styles(
    _hwnd_raw: isize,
    _always_on_top: bool,
    _opacity: f32,
    _click_through: bool,
) {
}

/// Locates the floating widget's native top-level window by title (the Slint window
/// title is unique per running instance) and applies the configured native styles.
/// Returns true when the HWND was found and styled.
#[cfg(windows)]
pub fn apply_floating_widget_styles_by_title(
    title: &str,
    always_on_top: bool,
    opacity: f32,
    click_through: bool,
) -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::UI::WindowsAndMessaging::FindWindowW;

    let wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        match FindWindowW(PCWSTR::null(), PCWSTR(wide.as_ptr())) {
            Ok(hwnd) if !hwnd.0.is_null() => {
                apply_floating_widget_styles(
                    hwnd.0 as isize,
                    always_on_top,
                    opacity,
                    click_through,
                );
                true
            }
            _ => false,
        }
    }
}

#[cfg(not(windows))]
pub fn apply_floating_widget_styles_by_title(
    _title: &str,
    _always_on_top: bool,
    _opacity: f32,
    _click_through: bool,
) -> bool {
    false
}

/// Schedules native widget styling off the UI thread (the Slint/winit window is created
/// asynchronously when shown, so retry briefly until its HWND exists).
pub fn schedule_widget_styles(always_on_top: bool, opacity: f32, click_through: bool) {
    std::thread::spawn(move || {
        for attempt in 0..10 {
            if attempt > 0 {
                std::thread::sleep(std::time::Duration::from_millis(150));
            }
            if apply_floating_widget_styles_by_title(
                "NetPulse Widget",
                always_on_top,
                opacity,
                click_through,
            ) {
                break;
            }
        }
    });
}

/// Detects the real Windows edition from the registry (`CurrentBuildNumber`):
/// builds >= 22000 are Windows 11, otherwise Windows 10. Unprivileged HKLM read.
#[cfg(windows)]
pub fn windows_display_name() -> &'static str {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};

    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    let subkey = wide(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
    let value = wide("CurrentBuildNumber");
    let mut buf = [0u16; 16];
    let mut size = (buf.len() * 2) as u32;

    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(subkey.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut size),
        )
    };

    if status.is_ok() {
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let build_str = String::from_utf16_lossy(&buf[..len]);
        if build_str.trim().parse::<u32>().is_ok_and(|b| b >= 22000) {
            "Windows 11"
        } else {
            "Windows 10"
        }
    } else {
        "Windows"
    }
}

#[cfg(not(windows))]
pub fn windows_display_name() -> &'static str {
    "Windows"
}

/// Clamps widget coordinates to the virtual desktop bounding box so multi-monitor
/// disconnects never leave the widget stranded off-screen.
#[allow(clippy::needless_return)] // Windows branch must return early before the non-Windows fallback tail
pub fn clamp_widget_position(x: i32, y: i32, width: i32, height: i32) -> (i32, i32) {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::UI::WindowsAndMessaging::{
            GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
            SM_YVIRTUALSCREEN,
        };
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(800);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(600);
        let clamped_x = x.clamp(vx, (vx + vw - width).max(vx));
        let clamped_y = y.clamp(vy, (vy + vh - height).max(vy));
        return (clamped_x, clamped_y);
    }
    #[cfg(not(windows))]
    {
        let _ = (width, height);
        (x.clamp(0, 3840), y.clamp(0, 2160))
    }
}
