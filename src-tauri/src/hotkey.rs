//! Global hotkeys via a `WH_KEYBOARD_LL` hook on a dedicated thread with its own message pump.
//!
//! The hook procedure does the minimum (classify + send on a channel) so Windows never evicts it
//! for being slow. The dictation key is swallowed entirely so a held Right Alt never reaches the
//! focused app (no menu bar flashes, no stray characters). Only our own keystrokes (the paste) are
//! ignored: keys from remappers, mouse software and on-screen keyboards count like real ones.
//!
//! Windows drops a hook without telling anyone when its thread answers too slowly, for example while
//! the PC goes to sleep or is overloaded. [`Watch`] notices such moments and installs it again. Not
//! simply every few seconds: the newest hook gets the keys first, and Voxora must not take them from
//! a virtual machine or remote desktop that has grabbed the keyboard.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, DESKTOP_CONTROL_FLAGS, DESKTOP_READOBJECTS, OpenInputDesktop,
};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyboardLayoutList, GetLastInputInfo, HKL, LASTINPUTINFO, VK_CONTROL, VK_ESCAPE, VK_LMENU,
    VK_RMENU, VkKeyScanExW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT, MSG, SetTimer, SetWindowsHookExW,
    TranslateMessage, UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_TIMER,
};

use voxora_core::settings::HotkeySettings;

/// Marks the keystrokes Voxora sends itself (`dwExtraInfo`), so the hook can tell them apart.
pub const OWN_KEYS: usize = 0x566F_786F;
/// How often [`Watch`] looks. Half the time after which Windows gives up on a hook (1 s), so a
/// thread that was held up for that long always shows.
const LOOK: Duration = Duration::from_millis(500);
/// Looks until a hook that saw no key, while the user did something, is suspected dead.
const SUSPECT_AFTER: u32 = if cfg!(test) { 4 } else { 60 };
/// Programs that grab the whole keyboard on purpose: seeing no keys is normal there.
const GRABS_KEYBOARD: &[&str] = &[
    "mstsc.exe",
    "msrdc.exe",
    "vmconnect.exe",
    "virtualboxvm.exe",
    "vmware.exe",
    "vmplayer.exe",
    "vmware-view.exe",
    "wfica32.exe",
    "cdviewer.exe",
];
/// A held key repeats at least this often (the slowest setting in Windows is 2 s). A later
/// key-down is a new press, and the release before it was lost.
const LONGEST_REPEAT_MS: u32 = 2500;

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
    /// OS time of the last key-down of the dictation key.
    last_down: AtomicU32,
    /// Same for Esc while recording.
    esc_down: AtomicBool,
    recording: AtomicBool,
    paused: AtomicBool,
    /// The hook has seen a key since this was last cleared.
    seen: AtomicBool,
}

static STATE: OnceLock<HookState> = OnceLock::new();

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
        last_down: AtomicU32::new(0),
        esc_down: AtomicBool::new(false),
        recording: AtomicBool::new(false),
        paused: AtomicBool::new(false),
        seen: AtomicBool::new(false),
    };
    if STATE.set(state).is_err() {
        tracing::warn!("hotkey hook already installed");
        return;
    }
    std::thread::Builder::new().name("voxora-hotkeys".into()).spawn(run).expect("spawn hotkey thread");
}

fn run() {
    let mut hook = arm();
    match &hook {
        Ok(_) => tracing::info!("keyboard hook installed"),
        Err(e) => tracing::error!("SetWindowsHookExW failed, trying again: {e}"),
    }
    let mut msg = MSG::default();
    unsafe {
        SetTimer(None, 0, LOOK.as_millis() as u32, None);
        let mut watch = Watch { last: GetTickCount(), reachable: true, input: last_input(), looks: 0 };
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if msg.message == WM_TIMER {
                let Some(s) = STATE.get() else { continue };
                let (now, reachable) = (GetTickCount(), desktop_reachable());
                let why = watch.look(
                    now,
                    reachable,
                    last_input(),
                    || s.seen.swap(false, Ordering::Relaxed),
                    || {
                        let exe = crate::target::foreground().ctx.exe.to_lowercase();
                        GRABS_KEYBOARD.contains(&exe.as_str())
                    },
                );
                if hook.is_err() || why.is_some() {
                    tracing::info!("keyboard hook installed again: {}", why.unwrap_or("it failed before"));
                    // The new hook first, so there is no gap. No key is handled twice: this thread
                    // answers the hook, and it is busy right here.
                    let new = arm();
                    if let (Ok(_), Ok(old)) = (&new, &hook) {
                        let _ = UnhookWindowsHookEx(*old);
                    }
                    if new.is_ok() {
                        hook = new;
                    }
                }
                end_unreachable_press(s, now, || !reachable || crate::target::foreground().ctx.elevated);
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// Finds the moments at which Windows may have dropped the hook.
struct Watch {
    /// OS time of the last look.
    last: u32,
    /// The user's desktop was in front, not the lock screen or a UAC question.
    reachable: bool,
    /// OS time of the last key or mouse input at the last check for a dead hook.
    input: u32,
    looks: u32,
}

impl Watch {
    /// Returns why the hook should be installed again, if it should.
    fn look(
        &mut self,
        now: u32,
        reachable: bool,
        input: u32,
        seen: impl Fn() -> bool,
        grabbed: impl Fn() -> bool,
    ) -> Option<&'static str> {
        let late = now.wrapping_sub(std::mem::replace(&mut self.last, now)) > LOOK.as_millis() as u32 * 9 / 5;
        let back = !std::mem::replace(&mut self.reachable, reachable) && reachable;
        self.looks += 1;
        let mut suspect = false;
        if self.looks >= SUSPECT_AFTER {
            self.looks = 0;
            let active = std::mem::replace(&mut self.input, input) != input;
            suspect = !seen() && active && reachable && !grabbed();
        }
        if late {
            Some("the computer slept or was busy")
        } else if back {
            Some("the desktop is back")
        } else {
            suspect.then_some("no key seen for a while")
        }
    }
}

fn last_input() -> u32 {
    let mut i = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    let _ = unsafe { GetLastInputInfo(&mut i) };
    i.dwTime
}

fn desktop_reachable() -> bool {
    let desktop = unsafe { OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS) };
    desktop.map(|d| unsafe { CloseDesktop(d) }).is_ok()
}

fn arm() -> windows::core::Result<HHOOK> {
    let hook = unsafe {
        let hmod = GetModuleHandleW(None).ok().map(|h| HINSTANCE(h.0));
        SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), hmod, 0)
    }?;
    #[cfg(test)]
    tests::HOOK.store(hook.0 as isize, Ordering::SeqCst);
    Ok(hook)
}

/// On the lock screen, a UAC question or an administrator's window, Windows shows us no keys. A key
/// held on the way there is let go unseen, and the recording would run on until its time limit.
/// While the held key still repeats, keys do reach us, whatever the window looks like.
fn end_unreachable_press(s: &HookState, now: u32, out_of_reach: impl Fn() -> bool) {
    let quiet_for = now.wrapping_sub(s.last_down.load(Ordering::Relaxed));
    if s.held.load(Ordering::Relaxed) && quiet_for > LONGEST_REPEAT_MS && out_of_reach() {
        tracing::info!("the dictation key went out of sight; ending the press");
        s.held.store(false, Ordering::Relaxed);
        (s.sink)(HotkeyEvent::Up { at_ms: u64::from(now) });
    }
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
        state.seen.store(true, Ordering::Relaxed);
        if k.dwExtraInfo != OWN_KEYS && handle(state, wparam.0 as u32, k, pressed) {
            return LRESULT(1); // swallow
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

fn pressed(vk: u16) -> bool {
    let state = unsafe { GetAsyncKeyState(vk as i32) };
    state < 0
}

/// AltGr reaches Windows as Ctrl + Right Alt. Where it types characters (AltGr+M is µ in German),
/// only the left Alt makes a shortcut.
fn ctrl_alt(pressed: &impl Fn(u16) -> bool, alt_gr: impl Fn() -> bool) -> bool {
    pressed(VK_CONTROL.0) && (pressed(VK_LMENU.0) || (pressed(VK_RMENU.0) && !alt_gr()))
}

/// Returns true to swallow the key.
fn handle(s: &HookState, msg: u32, k: &KBDLLHOOKSTRUCT, pressed: impl Fn(u16) -> bool) -> bool {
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
            if !s.held.load(Ordering::Relaxed) && pressed(k.vkCode as u16) {
                // Held since before the hook was installed again: the app has the key-down, so it
                // must get the key-up too.
                return false;
            }
            let since_last = k.time.wrapping_sub(s.last_down.swap(k.time, Ordering::Relaxed));
            let mut new_press = !s.held.swap(true, Ordering::Relaxed);
            if !new_press && since_last > LONGEST_REPEAT_MS {
                // If the recording still runs, this press is the user trying to stop it.
                new_press = !s.recording.load(Ordering::Relaxed);
                (s.sink)(HotkeyEvent::Up { at_ms });
            }
            if new_press {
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
    if down && ctrl_alt(&pressed, right_alt_types_characters) {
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
    use std::sync::atomic::AtomicIsize;

    /// The hook now installed, so a test can take it away like Windows does.
    pub static HOOK: AtomicIsize = AtomicIsize::new(0);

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
            last_down: AtomicU32::new(0),
            esc_down: AtomicBool::new(false),
            recording: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            seen: AtomicBool::new(false),
        }
    }

    fn key(vk: u32, time: u32) -> KBDLLHOOKSTRUCT {
        KBDLLHOOKSTRUCT { vkCode: vk, time, ..Default::default() }
    }

    #[test]
    fn a_held_key_is_one_press_and_is_swallowed() {
        static SEEN: Mutex<Vec<HotkeyEvent>> = Mutex::new(Vec::new());
        let s = state(|e| SEEN.lock().unwrap().push(e));
        assert!(handle(&s, WM_SYSKEYDOWN, &key(0xA5, 1), |_| false));
        assert!(handle(&s, WM_SYSKEYDOWN, &key(0xA5, 2), |_| false), "auto-repeat is swallowed too");
        assert!(handle(&s, WM_KEYUP, &key(0xA5, 3), |_| false));
        assert_eq!(*SEEN.lock().unwrap(), vec![HotkeyEvent::Down { at_ms: 1 }, HotkeyEvent::Up { at_ms: 3 }]);
    }

    /// When a key-down never reached the hook, swallowing the lone key-up would leave
    /// Windows thinking Alt is held, turning every later keystroke into Alt+key.
    #[test]
    fn a_key_up_whose_down_we_never_saw_passes_through() {
        static SEEN: Mutex<Vec<HotkeyEvent>> = Mutex::new(Vec::new());
        let s = state(|e| SEEN.lock().unwrap().push(e));
        assert!(!handle(&s, WM_KEYUP, &key(0xA5, 1), |_| false), "lone dictation key-up must pass");
        s.recording.store(true, Ordering::Relaxed);
        assert!(!handle(&s, WM_KEYUP, &key(0x1B, 2), |_| false), "lone Esc key-up must pass");
        assert!(SEEN.lock().unwrap().is_empty());
    }

    #[test]
    fn a_key_held_since_before_the_hook_came_back_stays_with_the_app() {
        let (s, seen) = watched();
        assert!(!handle(&s, WM_SYSKEYDOWN, &key(0xA5, 1), |vk| vk == 0xA5), "a repeat, not a press");
        assert!(!handle(&s, WM_KEYUP, &key(0xA5, 2), |_| false), "swallowed, it would leave Alt stuck");
        assert!(seen.lock().unwrap().is_empty());
        assert!(handle(&s, WM_SYSKEYDOWN, &key(0xA5, 3), |_| false), "the next press works");
    }

    #[test]
    fn shortcuts_need_ctrl_and_alt() {
        static SEEN: Mutex<Vec<HotkeyEvent>> = Mutex::new(Vec::new());
        let s = state(|e| SEEN.lock().unwrap().push(e));
        s.exact_vk.store(letter_vk('R'), Ordering::Relaxed);
        assert!(!handle(&s, WM_KEYDOWN, &key(0x52, 1), |_| false), "a plain R belongs to the app");
        assert!(SEEN.lock().unwrap().is_empty());
    }

    #[test]
    fn esc_cancels_only_while_recording() {
        static SEEN: Mutex<Vec<HotkeyEvent>> = Mutex::new(Vec::new());
        let s = state(|e| SEEN.lock().unwrap().push(e));
        assert!(!handle(&s, WM_KEYDOWN, &key(0x1B, 1), |_| false), "Esc belongs to the app when idle");
        assert!(!handle(&s, WM_KEYUP, &key(0x1B, 2), |_| false));
        s.recording.store(true, Ordering::Relaxed);
        assert!(handle(&s, WM_KEYDOWN, &key(0x1B, 3), |_| false));
        assert!(handle(&s, WM_KEYUP, &key(0x1B, 4), |_| false));
        assert_eq!(*SEEN.lock().unwrap(), vec![HotkeyEvent::Escape]);
    }

    type Seen = std::sync::Arc<Mutex<Vec<HotkeyEvent>>>;

    fn watched() -> (HookState, Seen) {
        let seen = Seen::default();
        let s = seen.clone();
        (state(move |e| s.lock().unwrap().push(e)), seen)
    }

    /// The release happened where we cannot see it. The next press must stop the recording, and the
    /// one after it must start a new one.
    #[test]
    fn a_lost_release_is_noticed_at_the_next_press() {
        use HotkeyEvent::{Down, Up};
        let (s, seen) = watched();
        s.recording.store(true, Ordering::Relaxed);
        handle(&s, WM_KEYDOWN, &key(0xA5, 1000), |_| false);
        handle(&s, WM_KEYDOWN, &key(0xA5, 3000), |_| false); // slowest repeat
        handle(&s, WM_KEYDOWN, &key(0xA5, 9000), |_| false);
        assert_eq!(*seen.lock().unwrap(), vec![Down { at_ms: 1000 }, Up { at_ms: 9000 }]);
        // The recording had already ended by itself: the press starts the next one.
        s.recording.store(false, Ordering::Relaxed);
        handle(&s, WM_KEYDOWN, &key(0xA5, 20_000), |_| false);
        assert_eq!(seen.lock().unwrap()[2..], [Up { at_ms: 20_000 }, Down { at_ms: 20_000 }]);
    }

    #[test]
    fn a_press_ends_when_the_keyboard_goes_out_of_reach() {
        let (s, seen) = watched();
        end_unreachable_press(&s, 9000, || true);
        assert!(seen.lock().unwrap().is_empty(), "nothing was held");
        handle(&s, WM_KEYDOWN, &key(0xA5, 1000), |_| false);
        end_unreachable_press(&s, 9000, || false);
        end_unreachable_press(&s, 1500, || true);
        assert_eq!(seen.lock().unwrap().len(), 1, "a normal long press goes on");
        end_unreachable_press(&s, 9000, || true);
        assert_eq!(*seen.lock().unwrap(), [HotkeyEvent::Down { at_ms: 1000 }, HotkeyEvent::Up { at_ms: 9000 }]);
        assert!(!s.held.load(Ordering::Relaxed));
    }

    #[test]
    fn the_hook_is_installed_again_only_for_a_reason() {
        let mut w = Watch { last: 0, reachable: true, input: 0, looks: 0 };
        let mut t = 0;
        // (ms since the last look, desktop in front, the user did something, a key was seen, a VM has the keyboard)
        let mut look = |ms: u32, reachable, active: bool, seen: bool, grabbed: bool| {
            t += ms;
            w.look(t, reachable, if active { t } else { 0 }, || seen, || grabbed).is_some()
        };
        assert!(!look(500, true, true, true, false));
        assert!(look(30_000, true, true, true, false), "after sleep");
        assert!(look(1000, true, true, true, false), "held up long enough for Windows to drop it");
        assert!(!look(500, false, true, false, false), "nothing to gain on the lock screen");
        assert!(look(500, true, true, true, false), "after unlocking");
        let mut any = |active, seen, grabbed| (0..SUSPECT_AFTER * 2).any(|_| look(500, true, active, seen, grabbed));
        any(false, true, false);
        assert!(!any(true, true, false), "keys arrive: alive");
        assert!(!any(true, false, true), "a virtual machine has the keyboard");
        assert!(any(true, false, false), "input, but no key for a long time");
        any(false, false, false);
        assert!(!any(false, false, false), "nobody is there");
    }

    #[test]
    fn alt_gr_is_not_ctrl_alt_where_it_types_characters() {
        let alt_gr = |vk: u16| vk == VK_CONTROL.0 || vk == VK_RMENU.0;
        assert!(!ctrl_alt(&alt_gr, || true), "German AltGr+M types µ");
        assert!(ctrl_alt(&alt_gr, || false), "on a US keyboard right Alt is a normal Alt");
        assert!(ctrl_alt(&|vk| vk == VK_CONTROL.0 || vk == VK_LMENU.0, || true));
        assert!(!ctrl_alt(&|vk| vk == VK_LMENU.0, || false));
    }

    /// The real hook, with real (sent) keys: F20 works on nothing else. Run by CI, or
    /// `cargo test -p voxora -- --ignored real_hook`.
    #[test]
    #[ignore = "sends key presses to this computer"]
    fn real_hook_comes_back_and_ignores_only_our_own_keys() {
        use windows::Win32::UI::Input::KeyboardAndMouse::{KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, keybd_event};
        const F20: u8 = 0x83;
        let seen = Seen::default();
        let s = seen.clone();
        install(
            move |e| s.lock().unwrap().push(e),
            &HotkeySettings { dictation_key: "F20".into(), ..Default::default() },
        );
        let tap = |tag: usize| {
            std::thread::sleep(Duration::from_millis(200));
            unsafe {
                keybd_event(F20, 0, KEYBD_EVENT_FLAGS(0), tag);
                keybd_event(F20, 0, KEYEVENTF_KEYUP, tag);
            }
            std::thread::sleep(Duration::from_millis(200));
            std::mem::take(&mut *seen.lock().unwrap()).len()
        };
        assert_eq!(tap(0), 2, "a key from another program counts");
        assert_eq!(tap(OWN_KEYS), 0, "our own paste does not");
        // Take the hook away, like Windows does.
        unsafe { UnhookWindowsHookEx(HHOOK(HOOK.load(Ordering::SeqCst) as *mut _)) }.unwrap();
        assert_eq!(tap(0), 0, "the hook is really gone");
        // The user keeps trying: only input without a key seen makes the hook suspect.
        assert!((0..20).any(|_| tap(0) == 2), "and comes back by itself");
    }
}
