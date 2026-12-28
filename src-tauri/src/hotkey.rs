//! Global hotkeys via a `WH_KEYBOARD_LL` hook on a dedicated thread with its own message pump.
//!
//! The hook procedure does the minimum (classify + send on a channel) so Windows never evicts it
//! for being slow. The dictation key is swallowed entirely so a held Right Alt never reaches the
//! focused app (no menu bar flashes, no stray characters). Injected events (our own Ctrl+V) are
//! ignored.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyboardLayoutList, HKL, VK_CONTROL, VK_ESCAPE, VK_MENU, VkKeyScanExW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG, SetWindowsHookExW,
    TranslateMessage, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

use voxora_core::settings::HotkeySettings;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyEvent {
    /// Dictation key pressed; `at_ms` is the OS event time.
    Down {
        at_ms: u64,
    },
    Up {
        at_ms: u64,
    },
    Escape,
    CycleMode,
    Repaste,
    PasteExact,
}

struct HookState {
    sink: Box<dyn Fn(HotkeyEvent) + Send + Sync>,
    dictation_vk: AtomicU32,
    cycle_vk: AtomicU32,
    repaste_vk: AtomicU32,
    exact_vk: AtomicU32,
    /// We swallowed the dictation key's down (so we also own its up).
    held: AtomicBool,
    /// Same for Esc while recording.
    esc_down: AtomicBool,
    recording: AtomicBool,
    paused: AtomicBool,
}

static STATE: OnceLock<HookState> = OnceLock::new();

/// `VOXORA_TEST_INJECTED=1` lets scripted (SendInput) keystrokes drive the hotkey so the
/// end-to-end test in `scripts/e2e.ps1` can run without a human. Off unless the variable is set.
fn accept_injected() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VOXORA_TEST_INJECTED").is_some())
}

/// Selectable dictation keys (name shown in Settings → virtual-key code).
pub const KEYS: &[(&str, u32)] = &[
    ("RightAlt", 0xA5),
    ("RightCtrl", 0xA3),
    ("RightShift", 0xA1),
    ("CapsLock", 0x14),
    ("ScrollLock", 0x91),
    ("Pause", 0x13),
    ("Insert", 0x2D),
    ("F13", 0x7C),
    ("F14", 0x7D),
    ("F15", 0x7E),
    ("F16", 0x7F),
    ("F17", 0x80),
    ("F18", 0x81),
    ("F19", 0x82),
    ("F20", 0x83),
];

pub fn vk_for(name: &str) -> u32 {
    KEYS.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| *v).unwrap_or(0xA5)
}

/// True if an installed keyboard layout uses Right Alt as AltGr, to type characters such as @ on a
/// German keyboard or the euro sign on a British one.
pub fn right_alt_types_characters() -> bool {
    let mut layouts = [HKL::default(); 32];
    let n = unsafe { GetKeyboardLayoutList(Some(&mut layouts)) }.max(0) as usize;
    layouts[..n].iter().any(|&l| has_alt_gr(l))
}

fn has_alt_gr(layout: HKL) -> bool {
    "@€{[]}\\|~#ąćęłńóśźż".encode_utf16().any(|c| {
        let scan = unsafe { VkKeyScanExW(c, layout) };
        // High byte: 2 = Ctrl, 4 = Alt; both together are AltGr. -1: not on this layout.
        scan != -1 && (scan >> 8) & 6 == 6
    })
}

fn letter_vk(c: char) -> u32 {
    c.to_ascii_uppercase() as u32 // 'A'..'Z' and '0'..'9' map 1:1 to virtual-key codes
}

/// Install the hook thread. Call once.
pub fn install(sink: impl Fn(HotkeyEvent) + Send + Sync + 'static, keys: &HotkeySettings) {
    let state = HookState {
        sink: Box::new(sink),
        dictation_vk: AtomicU32::new(vk_for(&keys.dictation_key)),
        cycle_vk: AtomicU32::new(letter_vk(keys.cycle_mode_key)),
        repaste_vk: AtomicU32::new(letter_vk(keys.repaste_key)),
        exact_vk: AtomicU32::new(letter_vk(keys.exact_key)),
        held: AtomicBool::new(false),
        esc_down: AtomicBool::new(false),
        recording: AtomicBool::new(false),
        paused: AtomicBool::new(false),
    };
    if STATE.set(state).is_err() {
        tracing::warn!("hotkey hook already installed");
        return;
    }
    std::thread::Builder::new()
        .name("voxora-hotkeys".into())
        .spawn(|| unsafe {
            let hmod = GetModuleHandleW(None).ok().map(|h| HINSTANCE(h.0));
            match SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), hmod, 0) {
                Ok(_) => tracing::info!("keyboard hook installed"),
                Err(e) => {
                    tracing::error!("SetWindowsHookExW failed: {e}");
                    return;
                }
            }
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        })
        .expect("spawn hotkey thread");
}

pub fn configure(keys: &HotkeySettings) {
    if let Some(s) = STATE.get() {
        s.dictation_vk.store(vk_for(&keys.dictation_key), Ordering::Relaxed);
        s.cycle_vk.store(letter_vk(keys.cycle_mode_key), Ordering::Relaxed);
        s.repaste_vk.store(letter_vk(keys.repaste_key), Ordering::Relaxed);
        s.exact_vk.store(letter_vk(keys.exact_key), Ordering::Relaxed);
    }
}

/// While recording, Escape is captured to cancel instead of reaching the app.
pub fn set_recording(on: bool) {
    if let Some(s) = STATE.get() {
        s.recording.store(on, Ordering::Relaxed);
    }
}

pub fn set_paused(on: bool) {
    if let Some(s) = STATE.get() {
        s.paused.store(on, Ordering::Relaxed);
    }
}

pub fn is_paused() -> bool {
    STATE.get().is_some_and(|s| s.paused.load(Ordering::Relaxed))
}

/// Windows needs no special permission for a low-level keyboard hook or SendInput.
pub fn permission_problem() -> Option<&'static str> {
    None
}

pub fn request_permission() {}

unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32
        && let Some(state) = STATE.get()
    {
        let k = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        let injected = k.flags.0 & LLKHF_INJECTED.0 != 0;
        if (!injected || accept_injected()) && handle(state, wparam.0 as u32, k) {
            return LRESULT(1); // swallow
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

fn pressed(vk: u16) -> bool {
    let state = unsafe { GetAsyncKeyState(vk as i32) };
    state < 0
}

/// Returns true to swallow the key.
fn handle(s: &HookState, msg: u32, k: &KBDLLHOOKSTRUCT) -> bool {
    if s.paused.load(Ordering::Relaxed) {
        return false;
    }
    let down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
    let up = msg == WM_KEYUP || msg == WM_SYSKEYUP;
    let at_ms = u64::from(k.time);
    // A key-up is swallowed only if we swallowed its key-down. Swallowing a lone up (its down
    // went to the app) would leave Windows thinking the key is still held, so every later
    // keystroke in any app would arrive as Alt+key.
    if k.vkCode == s.dictation_vk.load(Ordering::Relaxed) {
        if down {
            if !s.held.swap(true, Ordering::Relaxed) {
                (s.sink)(HotkeyEvent::Down { at_ms });
            }
            return true;
        }
        let ours = up && s.held.swap(false, Ordering::Relaxed);
        if ours {
            (s.sink)(HotkeyEvent::Up { at_ms });
        }
        return ours;
    }
    if k.vkCode == VK_ESCAPE.0 as u32 {
        if down && s.recording.load(Ordering::Relaxed) {
            (s.sink)(HotkeyEvent::Escape);
            s.esc_down.store(true, Ordering::Relaxed);
            return true;
        }
        return up && s.esc_down.swap(false, Ordering::Relaxed);
    }
    if down && pressed(VK_CONTROL.0) && pressed(VK_MENU.0) {
        if k.vkCode == s.cycle_vk.load(Ordering::Relaxed) {
            (s.sink)(HotkeyEvent::CycleMode);
            return true;
        }
        if k.vkCode == s.repaste_vk.load(Ordering::Relaxed) {
            (s.sink)(HotkeyEvent::Repaste);
            return true;
        }
        if k.vkCode == s.exact_vk.load(Ordering::Relaxed) {
            (s.sink)(HotkeyEvent::PasteExact);
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_names_map_to_virtual_keys() {
        assert_eq!(vk_for("RightAlt"), 0xA5);
        assert_eq!(vk_for("capslock"), 0x14);
        assert_eq!(vk_for("nonsense"), 0xA5, "unknown names fall back to Right Alt");
        assert_eq!(letter_vk('m'), 0x4D);
    }

    /// Loads layouts Windows ships with, without switching to them.
    #[test]
    fn alt_gr_layouts_are_recognized() {
        use windows::Win32::UI::Input::KeyboardAndMouse::{KLF_NOTELLSHELL, LoadKeyboardLayoutW, UnloadKeyboardLayout};
        use windows::core::w;
        let installed = {
            let mut l = [HKL::default(); 32];
            let n = unsafe { GetKeyboardLayoutList(Some(&mut l)) } as usize;
            l[..n].to_vec()
        };
        for (id, want) in
            [(w!("00000409"), false), (w!("00000407"), true), (w!("0000040C"), true), (w!("00000415"), true)]
        {
            let l = unsafe { LoadKeyboardLayoutW(id, KLF_NOTELLSHELL) }.unwrap();
            assert_eq!(has_alt_gr(l), want, "{l:?}");
            if !installed.contains(&l) {
                let _ = unsafe { UnloadKeyboardLayout(l) };
            }
        }
    }

    use std::sync::Mutex;

    fn state(sink: impl Fn(HotkeyEvent) + Send + Sync + 'static) -> HookState {
        HookState {
            sink: Box::new(sink),
            dictation_vk: AtomicU32::new(0xA5),
            cycle_vk: AtomicU32::new(0),
            repaste_vk: AtomicU32::new(0),
            exact_vk: AtomicU32::new(0),
            held: AtomicBool::new(false),
            esc_down: AtomicBool::new(false),
            recording: AtomicBool::new(false),
            paused: AtomicBool::new(false),
        }
    }

    fn key(vk: u32, time: u32) -> KBDLLHOOKSTRUCT {
        KBDLLHOOKSTRUCT { vkCode: vk, time, ..Default::default() }
    }

    #[test]
    fn a_held_key_is_one_press_and_is_swallowed() {
        static SEEN: Mutex<Vec<HotkeyEvent>> = Mutex::new(Vec::new());
        let s = state(|e| SEEN.lock().unwrap().push(e));
        assert!(handle(&s, WM_SYSKEYDOWN, &key(0xA5, 1)));
        assert!(handle(&s, WM_SYSKEYDOWN, &key(0xA5, 2)), "auto-repeat is swallowed too");
        assert!(handle(&s, WM_KEYUP, &key(0xA5, 3)));
        assert_eq!(*SEEN.lock().unwrap(), vec![HotkeyEvent::Down { at_ms: 1 }, HotkeyEvent::Up { at_ms: 3 }]);
    }

    /// D15: when a key-down never reached the hook, swallowing the lone key-up would leave
    /// Windows thinking Alt is held, turning every later keystroke into Alt+key.
    #[test]
    fn a_key_up_whose_down_we_never_saw_passes_through() {
        static SEEN: Mutex<Vec<HotkeyEvent>> = Mutex::new(Vec::new());
        let s = state(|e| SEEN.lock().unwrap().push(e));
        assert!(!handle(&s, WM_KEYUP, &key(0xA5, 1)), "lone dictation key-up must pass");
        s.recording.store(true, Ordering::Relaxed);
        assert!(!handle(&s, WM_KEYUP, &key(0x1B, 2)), "lone Esc key-up must pass");
        assert!(SEEN.lock().unwrap().is_empty());
    }

    #[test]
    fn shortcuts_need_ctrl_and_alt() {
        static SEEN: Mutex<Vec<HotkeyEvent>> = Mutex::new(Vec::new());
        let s = state(|e| SEEN.lock().unwrap().push(e));
        s.exact_vk.store(letter_vk('R'), Ordering::Relaxed);
        assert!(!handle(&s, WM_KEYDOWN, &key(0x52, 1)), "a plain R belongs to the app");
        assert!(SEEN.lock().unwrap().is_empty());
    }

    #[test]
    fn esc_cancels_only_while_recording() {
        static SEEN: Mutex<Vec<HotkeyEvent>> = Mutex::new(Vec::new());
        let s = state(|e| SEEN.lock().unwrap().push(e));
        assert!(!handle(&s, WM_KEYDOWN, &key(0x1B, 1)), "Esc belongs to the app when idle");
        assert!(!handle(&s, WM_KEYUP, &key(0x1B, 2)));
        s.recording.store(true, Ordering::Relaxed);
        assert!(handle(&s, WM_KEYDOWN, &key(0x1B, 3)));
        assert!(handle(&s, WM_KEYUP, &key(0x1B, 4)));
        assert_eq!(*SEEN.lock().unwrap(), vec![HotkeyEvent::Escape]);
    }
}
