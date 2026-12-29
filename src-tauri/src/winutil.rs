//! Small Win32 helpers: a kill-on-close job for child servers and a non-activating overlay.

use std::ffi::c_void;
use std::os::windows::io::AsRawHandle;
use std::sync::OnceLock;

use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetForegroundWindow, GetWindowLongPtrW, HWND_TOPMOST, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
};
use windows::core::{HSTRING, w};

struct Job(HANDLE);
// The job handle is only used for AssignProcessToJobObject, which is thread-safe.
unsafe impl Send for Job {}
unsafe impl Sync for Job {}

static JOB: OnceLock<Option<Job>> = OnceLock::new();

/// Children assigned here die with Voxora, even on a crash, so no orphaned server keeps VRAM.
pub fn adopt_child(child: &std::process::Child) {
    let job = JOB.get_or_init(|| unsafe {
        let h = CreateJobObjectW(None, None).ok()?;
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(
            h,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const c_void,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
        .ok()?;
        Some(Job(h))
    });
    if let Some(job) = job {
        let ph = HANDLE(child.as_raw_handle());
        if let Err(e) = unsafe { AssignProcessToJobObject(job.0, ph) } {
            tracing::warn!("could not assign child to job: {e}");
        }
    }
}

fn hwnd(w: &tauri::WebviewWindow) -> Option<HWND> {
    w.hwnd().ok().map(|h| HWND(h.0))
}

/// The job object already kills children when Voxora dies, so there is nothing to clean up.
pub fn reap_orphans() {}

/// Windows' own microphone switches (Settings > Privacy & security > Microphone). With one of them
/// off, the mic either fails to open or delivers silence. Returns what to tell the user.
pub fn mic_blocked() -> Option<&'static str> {
    const KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone";
    let denied = |root, key: &str| reg_string(root, key, "Value").is_some_and(|v| v.eq_ignore_ascii_case("Deny"));
    // For the whole PC, for this user, and for this app (Store) or all desktop apps (installer).
    (denied(HKEY_LOCAL_MACHINE, KEY)
        || denied(HKEY_CURRENT_USER, KEY)
        || denied(HKEY_CURRENT_USER, &format!(r"{KEY}\{}", crate::package::family().unwrap_or("NonPackaged"))))
    .then_some("Windows blocks the mic: Settings > Privacy.")
}

fn reg_string(root: HKEY, key: &str, name: &str) -> Option<String> {
    let mut buf = [0u16; 64];
    let mut len = std::mem::size_of_val(&buf) as u32;
    let r = unsafe {
        RegGetValueW(
            root,
            &HSTRING::from(key),
            &HSTRING::from(name),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut len),
        )
    };
    r.is_ok().then(|| String::from_utf16_lossy(&buf[..(len as usize / 2).saturating_sub(1)]))
}

/// Settings > Accessibility > Text size, 1.0 to 2.25. WebView2 enlarges everything by it, so a
/// window made for the normal size would cut its content off.
fn text_scale() -> f64 {
    let (mut v, mut len) = (100u32, 4u32);
    let _ = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"SOFTWARE\Microsoft\Accessibility"),
            w!("TextScaleFactor"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut v).cast()),
            Some(&mut len),
        )
    };
    f64::from(v.clamp(100, 225)) / 100.0
}

/// Make a window float without ever taking focus, and let clicks pass through it.
pub fn make_overlay(w: &tauri::WebviewWindow) {
    let Some(hwnd) = hwnd(w) else { return };
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let want = (WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0 | WS_EX_TOPMOST.0 | WS_EX_TRANSPARENT.0) as isize;
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | want);
    }
}

/// Clicks pass through the overlay, except while the live caption card (with its X) is up.
/// WS_EX_NOACTIVATE stays set either way, so a click does not activate the window.
pub fn set_click_through(w: &tauri::WebviewWindow, on: bool) {
    let Some(hwnd) = hwnd(w) else { return };
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let t = WS_EX_TRANSPARENT.0 as isize;
        let want = if on { ex | t } else { ex & !t };
        if want != ex {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, want);
        }
    }
}

/// Show bottom-center on the monitor the user is working on, sized `w_dip` x `h_dip` in that
/// monitor's DPI, without activating.
pub fn show_overlay(w: &tauri::WebviewWindow, w_dip: f64, h_dip: f64, bottom_margin_dip: i32) {
    let Some(hwnd) = hwnd(w) else { return };
    unsafe {
        let mon = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetMonitorInfoW(mon, &mut mi).as_bool() {
            let (mut dpi_x, mut dpi_y) = (96u32, 96u32);
            let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
            let scale = dpi_x as f64 / 96.0;
            let text = text_scale();
            let (w, h) = ((w_dip * scale * text).round() as i32, (h_dip * scale * text).round() as i32);
            let work = mi.rcWork;
            let x = work.left + (work.right - work.left - w) / 2;
            let y = work.bottom - h - (bottom_margin_dip as f64 * scale).round() as i32;
            let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, w, h, SWP_NOACTIVATE);
        }
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
}

pub fn hide_overlay(w: &tauri::WebviewWindow) {
    let Some(hwnd) = hwnd(w) else { return };
    unsafe {
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
}
