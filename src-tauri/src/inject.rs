//! Text insertion: snapshot the clipboard, promise our text on it, send the paste chord, then
//! restore the user's clipboard once the target app has read ours, unless they copied something
//! new in the meantime.
//!
//! "Promise" is Windows' delayed rendering: the clipboard only holds a note that a hidden window of
//! ours has the text. Windows asks that window for it when an app pastes, which tells us when it is
//! safe to restore. A fixed wait is a guess: an app that is busy for longer pastes the old clipboard.
//!
//! Dictated text is always tagged so Windows clipboard history (Win+V) and cloud clipboard skip it.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use voxora_core::context::PasteKeys;
use windows::Win32::Foundation::{
    GetLastError, HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, SetLastError, WIN32_ERROR, WPARAM,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData, GetClipboardOwner, OpenClipboard,
    RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC, MapVirtualKeyW, SendInput, VIRTUAL_KEY, VK_CONTROL, VK_INSERT, VK_LSHIFT,
    VK_LWIN, VK_MENU, VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_V,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, HWND_MESSAGE, MSG, PM_REMOVE, PeekMessageW,
    RegisterClassW, WINDOW_EX_STYLE, WINDOW_STYLE, WM_RENDERFORMAT, WNDCLASSW,
};
use windows::core::w;

use crate::hotkey::OWN_KEYS;

/// How long the text stays on the clipboard if no app reads it: long enough for one that hangs.
const NOT_READ: Duration = Duration::from_secs(8);
/// The same if another program read it before the paste. Windows tells us about the first reader
/// only, so then we cannot see the app's own read.
const READ_TOO_EARLY: Duration = Duration::from_millis(1500);
/// Time between pressing and releasing the paste keys; some apps miss a shorter press.
const PRESS: Duration = Duration::from_millis(15);

struct ClipGuard;

impl ClipGuard {
    /// Other apps hold the clipboard briefly all the time; retry like a polite client.
    fn open(owner: Option<HWND>) -> Result<Self, String> {
        // Clipboard managers and Win+V hold it for tens of ms right after every change.
        for _ in 0..25 {
            if unsafe { OpenClipboard(owner) }.is_ok() {
                return Ok(ClipGuard);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Err("clipboard is locked by another app".into())
    }
}

impl Drop for ClipGuard {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

/// Formats whose handles are not HGLOBAL memory (GDI objects, private/owner-drawn data).
/// CF_BITMAP etc. are re-synthesized by Windows from CF_DIB, which we do keep.
fn restorable(fmt: u32) -> bool {
    !matches!(fmt, 2 | 3 | 9 | 14 | 0x80 | 0x82 | 0x83 | 0x8E | 0x200..=0x3FF)
}

pub struct Snapshot(Vec<(u32, Vec<u8>)>);

pub fn snapshot() -> Result<Snapshot, String> {
    let _g = ClipGuard::open(None)?;
    let mut out = Vec::new();
    let mut fmt = 0u32;
    unsafe {
        loop {
            fmt = EnumClipboardFormats(fmt);
            if fmt == 0 {
                break;
            }
            if !restorable(fmt) {
                continue;
            }
            let Ok(h) = GetClipboardData(fmt) else { continue };
            let hg = HGLOBAL(h.0);
            let p = GlobalLock(hg);
            if p.is_null() {
                continue;
            }
            let size = GlobalSize(hg);
            out.push((fmt, std::slice::from_raw_parts(p as *const u8, size).to_vec()));
            let _ = GlobalUnlock(hg);
        }
    }
    Ok(Snapshot(out))
}

fn put(fmt: u32, bytes: &[u8]) -> Result<(), String> {
    unsafe {
        let h = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1)).map_err(|e| e.to_string())?;
        let p = GlobalLock(h);
        if p.is_null() {
            return Err("GlobalLock failed".into());
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p as *mut u8, bytes.len());
        let _ = GlobalUnlock(h);
        // On success the system owns the memory.
        SetClipboardData(fmt, Some(HANDLE(h.0))).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn restore(s: &Snapshot) -> Result<(), String> {
    let _g = ClipGuard::open(None)?;
    unsafe { EmptyClipboard() }.map_err(|e| e.to_string())?;
    for (fmt, data) in &s.0 {
        if let Err(e) = put(*fmt, data) {
            tracing::debug!("clipboard format {fmt} not restored: {e}");
        }
    }
    Ok(())
}

/// Put `text` on the clipboard. `transient` hides it from clipboard history / cloud sync.
pub fn set_text(text: &str, transient: bool) -> Result<(), String> {
    let _g = ClipGuard::open(None)?;
    unsafe { EmptyClipboard() }.map_err(|e| e.to_string())?;
    put(CF_UNICODETEXT.0 as u32, &utf16(text))?;
    if transient {
        hide_from_history();
    }
    Ok(())
}

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().chain(std::iter::once(0)).flat_map(u16::to_le_bytes).collect()
}

/// Call with the clipboard open, after the text is on it.
fn hide_from_history() {
    for name in [
        w!("ExcludeClipboardContentFromMonitorProcessing"),
        w!("CanIncludeInClipboardHistory"),
        w!("CanUploadToCloudClipboard"),
    ] {
        let f = unsafe { RegisterClipboardFormatW(name) };
        if f != 0 {
            let _ = put(f, &0u32.to_le_bytes());
        }
    }
}

// ───────────────────────── the promise ─────────────────────────

/// What the promise's thread and the pasting thread tell each other.
#[derive(Default)]
struct Reads {
    /// The paste keys were sent.
    pasted: Option<Instant>,
    /// Windows asked for the text.
    read: Option<Instant>,
}

impl Reads {
    /// When the user's clipboard may come back. None: the paste keys are not sent yet.
    fn restore_at(&self, after_read: Duration) -> Option<Instant> {
        let pasted = self.pasted?;
        Some(match self.read {
            Some(read) if read >= pasted => read + after_read,
            Some(_) => pasted + READ_TOO_EARLY.max(after_read),
            None => pasted + NOT_READ,
        })
    }
}

/// A paste whose clipboard is not restored yet.
struct Pending {
    /// The next paste takes over: do not restore, hand back the user's clipboard.
    take_over: Arc<AtomicBool>,
    thread: std::thread::JoinHandle<Option<Snapshot>>,
}

static PENDING: Mutex<Option<Pending>> = Mutex::new(None);

type Promised = (Vec<u8>, Arc<Mutex<Reads>>);

thread_local! {
    /// The promised text (UTF-16) and where to note that it was read; for the window procedure.
    static PROMISED: RefCell<Option<Promised>> = const { RefCell::new(None) };
}

unsafe extern "system" fn owner_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_RENDERFORMAT && w.0 as u32 == u32::from(CF_UNICODETEXT.0) {
        PROMISED.with_borrow(|p| {
            if let Some((text, reads)) = p {
                if let Err(e) = put(w.0 as u32, text) {
                    tracing::error!("could not hand over the text: {e}");
                }
                reads.lock().unwrap().read = Some(Instant::now());
            }
        });
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

fn promise(hwnd: HWND) -> Result<(), String> {
    let _g = ClipGuard::open(Some(hwnd))?;
    unsafe {
        EmptyClipboard().map_err(|e| e.to_string())?;
        // A promise returns no handle, like a failure does; only the error code tells them apart.
        SetLastError(WIN32_ERROR(0));
        let _ = SetClipboardData(CF_UNICODETEXT.0 as u32, None);
        let e = GetLastError();
        if e.0 != 0 {
            return Err(format!("SetClipboardData failed: {}", e.0));
        }
    }
    hide_from_history();
    Ok(())
}

/// Owns the clipboard from the promise to the restore. Returns `saved` if the next paste takes over.
fn keep_promise(
    text: &str,
    saved: Snapshot,
    after_read: Duration,
    reads: Arc<Mutex<Reads>>,
    take_over: &AtomicBool,
    ready: &mpsc::Sender<Result<(), String>>,
) -> Option<Snapshot> {
    PROMISED.set(Some((utf16(text), reads.clone())));
    let window = unsafe {
        let class = w!("VoxoraClipboard");
        // Fails harmlessly from the second time on: the class is there.
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(owner_proc), lpszClassName: class, ..Default::default() });
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            None,
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        )
    };
    let made = window.map_err(|e| e.to_string()).and_then(|w| promise(w).map(|()| w));
    let hwnd = match made {
        Ok(hwnd) => hwnd,
        Err(e) => {
            let _ = ready.send(Err(e));
            return Some(saved);
        }
    };
    let _ = ready.send(Ok(()));
    let mut tries = 0;
    let give_back = loop {
        let mut msg = MSG::default();
        // Also answers what other programs send to the window, above all WM_RENDERFORMAT.
        while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
            unsafe { DispatchMessageW(&msg) };
        }
        // The user (or an app) copied something new: leave it alone.
        if unsafe { GetClipboardOwner() }.ok() != Some(hwnd) {
            break None;
        }
        if take_over.load(Ordering::SeqCst) {
            break Some(saved);
        }
        let due = reads.lock().unwrap().restore_at(after_read);
        if due.is_some_and(|t| Instant::now() >= t) {
            let r = reads.lock().unwrap();
            let ms = r.pasted.zip(r.read).map(|(p, r)| r.saturating_duration_since(p).as_millis() as u64);
            tracing::debug!(read_after_ms = ms, "clipboard restored after the paste");
            drop(r);
            // Another program can keep the clipboard to itself for a while; each try waits 0.5 s.
            match restore(&saved) {
                Err(e) if tries < 10 => tracing::warn!("clipboard restore failed, trying again: {e}"),
                Err(e) => {
                    tracing::error!("clipboard not restored: {e}");
                    break None;
                }
                Ok(()) => break None,
            }
            tries += 1;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let _ = unsafe { DestroyWindow(hwnd) };
    give_back
}

fn key(vk: VIRTUAL_KEY, up: bool) -> INPUT {
    let mut flags = if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) };
    if vk == VK_INSERT {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: unsafe { MapVirtualKeyW(vk.0 as u32, MAPVK_VK_TO_VSC) } as u16,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: OWN_KEYS,
            },
        },
    }
}

/// The re-paste shortcut (Ctrl+Alt+V) fires while the user still holds Ctrl and Alt; a paste sent
/// now would arrive as Ctrl+Alt+V. Wait for them to let go (they do within ~300 ms). Injecting an
/// Alt key-up instead would open the menu bar in many apps.
fn wait_for_ctrl_and_alt() {
    for _ in 0..50 {
        let held = |vk: VIRTUAL_KEY| unsafe { GetAsyncKeyState(vk.0 as i32) } < 0;
        if !held(VK_MENU) && !held(VK_CONTROL) {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn send_paste(keys: PasteKeys) -> Result<(), String> {
    let mut down = Vec::new();
    // A physically held Shift/Win would turn Ctrl+V into something else.
    for vk in [VK_LSHIFT, VK_RSHIFT, VK_SHIFT, VK_LWIN, VK_RWIN] {
        if unsafe { GetAsyncKeyState(vk.0 as i32) } < 0 {
            down.push(key(vk, true));
        }
    }
    let chord: &[VIRTUAL_KEY] = match keys {
        PasteKeys::CtrlV => &[VK_CONTROL, VK_V],
        PasteKeys::CtrlShiftV => &[VK_CONTROL, VK_SHIFT, VK_V],
        PasteKeys::ShiftInsert => &[VK_SHIFT, VK_INSERT],
    };
    down.extend(chord.iter().map(|k| key(*k, false)));
    let up: Vec<INPUT> = chord.iter().rev().map(|k| key(*k, true)).collect();
    let send = |inputs: &[INPUT]| {
        let sent = unsafe { SendInput(inputs, std::mem::size_of::<INPUT>() as i32) };
        if sent as usize == inputs.len() {
            Ok(())
        } else {
            Err(format!("SendInput delivered {sent}/{} events", inputs.len()))
        }
    };
    let pressed = send(&down);
    std::thread::sleep(PRESS);
    // Always let go, also if only some of the keys went down.
    send(&up).and(pressed)
}

pub struct PasteOptions {
    pub keys: PasteKeys,
    pub restore_clipboard: bool,
    pub restore_delay_ms: u64,
}

/// Paste `text` into the focused window. On error the text is still on the clipboard, or the caller
/// can put it there with [`set_text`].
pub fn paste(text: &str, opts: &PasteOptions) -> Result<(), String> {
    wait_for_ctrl_and_alt();
    paste_with(text, opts, || send_paste(opts.keys))
}

/// Voxora is quitting: give the user's clipboard back now.
pub fn finish() {
    if let Some(saved) = take_over(&mut PENDING.lock().unwrap_or_else(|e| e.into_inner())) {
        let _ = restore(&saved);
    }
}

/// The user's clipboard, if the last paste has not restored it yet.
fn take_over(pending: &mut Option<Pending>) -> Option<Snapshot> {
    let p = pending.take()?;
    p.take_over.store(true, Ordering::SeqCst);
    p.thread.join().ok().flatten()
}

fn paste_with(text: &str, opts: &PasteOptions, send: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    // The paste before this one may still have the user's clipboard in its hands. What is on the
    // clipboard now is that dictation, not theirs.
    let before = take_over(&mut pending);
    let saved = match before {
        _ if !opts.restore_clipboard => None,
        Some(s) => Some(s),
        None => snapshot().inspect_err(|e| tracing::warn!("clipboard not saved, it will not be restored: {e}")).ok(),
    };
    let Some(saved) = saved else {
        // Always tagged: hiding dictated text from clipboard history does not stop Ctrl+V.
        set_text(text, true)?;
        return send();
    };
    let (reads, take_over) = (Arc::new(Mutex::new(Reads::default())), Arc::new(AtomicBool::new(false)));
    let (ready, is_ready) = mpsc::channel();
    let thread = {
        let (text, reads, take_over) = (text.to_string(), reads.clone(), take_over.clone());
        let after_read = Duration::from_millis(opts.restore_delay_ms);
        std::thread::spawn(move || keep_promise(&text, saved, after_read, reads, &take_over, &ready))
    };
    if let Err(e) = is_ready.recv().unwrap_or_else(|e| Err(e.to_string())) {
        tracing::warn!("clipboard: {e}; it will not be restored");
        set_text(text, true)?;
        return send();
    }
    // From before the first key: a fast app reads while the keys are still being sent.
    reads.lock().unwrap().pasted = Some(Instant::now());
    let sent = send();
    *pending = Some(Pending { take_over, thread });
    sent
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_text() -> Option<String> {
        let _g = ClipGuard::open(None).ok()?;
        unsafe {
            let h = GetClipboardData(CF_UNICODETEXT.0 as u32).ok()?;
            let p = GlobalLock(HGLOBAL(h.0)) as *const u16;
            let mut n = 0;
            while *p.add(n) != 0 {
                n += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
            let _ = GlobalUnlock(HGLOBAL(h.0));
            Some(s)
        }
    }

    fn opts() -> PasteOptions {
        PasteOptions { keys: PasteKeys::CtrlV, restore_clipboard: true, restore_delay_ms: 200 }
    }

    const THEIRS: &str = "user's important URL https://example.com/π";

    fn wait(ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }

    /// The real clipboard, with this test in the role of the app that pastes. Replaces what is on
    /// the clipboard, so CI runs it: `cargo test -p voxora -- --ignored real_clipboard`.
    #[test]
    #[ignore = "uses the real clipboard"]
    fn real_clipboard_is_restored_after_the_app_has_read_the_text() {
        let theirs = || assert_eq!(read_text().as_deref(), Some(THEIRS));
        set_text(THEIRS, false).unwrap();

        // An app that is busy for longer than the old fixed wait (220 ms) still gets the text.
        paste_with("dictated", &opts(), || Ok(())).unwrap();
        wait(900);
        assert_eq!(read_text().as_deref(), Some("dictated"), "a slow app must not get the old clipboard");
        wait(400);
        theirs();

        // A second dictation before the first was read: the user's clipboard survives both.
        paste_with("one", &opts(), || Ok(())).unwrap();
        paste_with("two", &opts(), || Ok(())).unwrap();
        assert_eq!(read_text().as_deref(), Some("two"));
        wait(400);
        theirs();

        // The user copies something while we wait: theirs stays.
        paste_with("three", &opts(), || Ok(())).unwrap();
        set_text("copied just now", false).unwrap();
        wait(400);
        assert_eq!(read_text().as_deref(), Some("copied just now"));

        // A clipboard manager reads before the paste keys: the app still gets its time.
        set_text(THEIRS, false).unwrap();
        paste_with("four", &opts(), || {
            assert_eq!(read_text().as_deref(), Some("four"));
            Ok(())
        })
        .unwrap();
        wait(400);
        theirs();

        // Another program blocks the clipboard at the moment of the restore.
        paste_with("blocked", &opts(), || Ok(())).unwrap();
        assert_eq!(read_text().as_deref(), Some("blocked"));
        let block = ClipGuard::open(None).unwrap();
        wait(1200);
        drop(block);
        wait(400);
        theirs();

        // Quitting before anyone read it.
        paste_with("five", &opts(), || Ok(())).unwrap();
        finish();
        theirs();

        // The keys could not be sent: the text is there for the user to paste by hand.
        assert!(paste_with("six", &opts(), || Err("blocked".into())).is_err());
        assert_eq!(read_text().as_deref(), Some("six"));
        wait(400);
        theirs();
    }

    #[test]
    fn the_clipboard_comes_back_only_after_the_paste_was_read() {
        let t = Instant::now();
        let ms = Duration::from_millis;
        let at = |pasted: Option<u64>, read: Option<u64>| {
            let r = Reads { pasted: pasted.map(|m| t + ms(m)), read: read.map(|m| t + ms(m)) };
            r.restore_at(ms(200)).map(|d| (d - t).as_millis())
        };
        assert_eq!(at(None, None), None, "the keys are not sent yet");
        assert_eq!(at(None, Some(5)), None);
        assert_eq!(at(Some(10), Some(910)), Some(1110), "a slow app");
        assert_eq!(at(Some(10), None), Some(8010), "nobody read it");
        assert_eq!(at(Some(10), Some(5)), Some(1510), "a clipboard manager was first, the app's read is invisible");
    }

    #[test]
    fn gdi_formats_are_skipped() {
        assert!(!restorable(2)); // CF_BITMAP
        assert!(!restorable(0x300));
        assert!(restorable(13)); // CF_UNICODETEXT
        assert!(restorable(8)); // CF_DIB
        assert!(restorable(0xC0FF)); // registered formats (HTML Format, PNG)
    }
}
