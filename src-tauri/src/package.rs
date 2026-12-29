//! What is different when Voxora runs as its Microsoft Store package. Windows then gives it a data
//! folder of its own, asks the user about the microphone, starts it at login through a declared
//! task instead of the registry, and may only run engines that came with the package.
#![cfg_attr(not(windows), allow(dead_code))]

#[cfg(windows)]
pub use win::*;

/// Whether this is the Microsoft Store version.
pub fn is_store() -> bool {
    family().is_some()
}

#[cfg(not(windows))]
pub fn family() -> Option<&'static str> {
    None
}

#[cfg(windows)]
mod win {
    use std::path::{Path, PathBuf};
    use std::sync::OnceLock;

    use windows::ApplicationModel::Activation::ActivationKind;
    use windows::ApplicationModel::{AppInstance, StartupTask, StartupTaskState};
    use windows::Security::Authorization::AppCapabilityAccess::AppCapability;
    use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE};
    use windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFamilyName;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
        QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        IDYES, MB_ICONINFORMATION, MB_OK, MB_SETFOREGROUND, MB_YESNO, MESSAGEBOX_STYLE, MessageBoxW,
    };
    use windows::core::{HSTRING, PWSTR, h};

    /// `TaskId` in src-tauri/msix/AppxManifest.xml.
    const STARTUP_TASK: &HSTRING = h!("VoxoraStartup");

    /// The package's family name, or None for the installer version.
    pub fn family() -> Option<&'static str> {
        static NAME: OnceLock<Option<String>> = OnceLock::new();
        NAME.get_or_init(|| {
            let (mut buf, mut len) = ([0u16; 128], 128u32);
            let r = unsafe { GetCurrentPackageFamilyName(&mut len, Some(PWSTR(buf.as_mut_ptr()))) };
            (r == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&buf[..(len as usize).saturating_sub(1)]))
        })
        .as_deref()
    }

    /// The engines inside the package.
    pub fn engines() -> Option<PathBuf> {
        family()?;
        Some(std::env::current_exe().ok()?.parent()?.join("engines"))
    }

    /// Windows shows its own question the first time; later calls change nothing. Without it the
    /// first dictation would fail while the question is still open.
    pub fn ask_for_microphone() {
        let asked = AppCapability::Create(h!("microphone")).and_then(|c| c.RequestAccessAsync());
        if let Err(e) = asked {
            tracing::warn!("cannot ask for the microphone: {e}");
        }
    }

    /// Whether Windows started us at login.
    pub fn started_at_login() -> bool {
        AppInstance::GetActivatedEventArgs().and_then(|a| a.Kind()).is_ok_and(|k| k == ActivationKind::StartupTask)
    }

    /// Off the main thread: it waits for Windows.
    pub fn set_autostart(on: bool) {
        std::thread::spawn(move || {
            let set = || -> windows::core::Result<StartupTaskState> {
                let task = StartupTask::GetAsync(STARTUP_TASK)?.join()?;
                if on {
                    return task.RequestEnableAsync()?.join();
                }
                task.Disable()?;
                task.State()
            };
            match set() {
                // The user switched it off in Task Manager or Settings; only they can undo that.
                Ok(StartupTaskState::DisabledByUser) if on => {
                    tracing::info!("start with Windows is switched off in Windows' own settings");
                }
                Ok(s) => tracing::info!(state = s.0, "start with Windows"),
                Err(e) => tracing::warn!("start with Windows: {e}"),
            }
        });
    }

    /// The installer version keeps the dictation key and the history to itself while it runs. Returns
    /// false if this version should not start. The file `moved` is
    /// there once the user moved to this version.
    pub fn replace_running_installer_version(at_login: bool, moved: &Path) -> bool {
        let running = other_versions();
        if running.is_empty() {
            return true;
        }
        if at_login {
            // No questions while someone logs in. Windows started both; new dictations belong in the
            // history that has come along, not in the one left behind.
            return moved.exists() && end_all(&running);
        }
        let yes = message(
            "Another version of Voxora is running. Close it and use the Microsoft Store version?\n\n\
             The first time, your history, settings and models come along.",
            MB_YESNO,
        );
        // Listed again: the question may have been open for hours.
        if yes && !end_all(&other_versions()) {
            // It runs as administrator, for example.
            tell(
                "Windows did not let Voxora close the other version. Quit it from its icon in the tray, then start this one again.",
            );
            return false;
        }
        if yes {
            let _ = std::fs::write(moved, "");
        }
        yes
    }

    pub fn tell(text: &str) {
        message(text, MB_OK);
    }

    fn message(text: &str, buttons: MESSAGEBOX_STYLE) -> bool {
        let style = buttons | MB_ICONINFORMATION | MB_SETFOREGROUND;
        unsafe { MessageBoxW(None, &HSTRING::from(text), h!("Voxora"), style) == IDYES }
    }

    /// Voxora processes that are not from the Store. Another start of the Store version, also one from
    /// before an update, is left to the single-instance check.
    fn other_versions() -> Vec<(u32, PathBuf)> {
        let me = std::env::current_exe().unwrap_or_default();
        let store = |p: &Path| p.components().any(|c| c.as_os_str().eq_ignore_ascii_case("WindowsApps"));
        processes_named("voxora.exe").into_iter().filter(|(_, p)| p != &me && !store(p)).collect()
    }

    fn processes_named(name: &str) -> Vec<(u32, PathBuf)> {
        let mut found = Vec::new();
        unsafe {
            let Ok(list) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return found };
            let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            let mut more = Process32FirstW(list, &mut e).is_ok();
            while more {
                let exe = String::from_utf16_lossy(&e.szExeFile);
                if exe.trim_end_matches('\0').split('\0').next().is_some_and(|n| n.eq_ignore_ascii_case(name))
                    && let Some(path) = path_of(e.th32ProcessID)
                {
                    found.push((e.th32ProcessID, path));
                }
                more = Process32NextW(list, &mut e).is_ok();
            }
            let _ = CloseHandle(list);
        }
        found
    }

    unsafe fn path_of(pid: u32) -> Option<PathBuf> {
        unsafe {
            let p = Handle(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?);
            let (mut buf, mut len) = ([0u16; 1024], 1024u32);
            QueryFullProcessImageNameW(p.0, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).ok()?;
            Some(Path::new(&String::from_utf16_lossy(&buf[..len as usize])).to_path_buf())
        }
    }

    /// Ends them and waits for their engines, which hold the ports and the graphics memory a moment longer.
    fn end_all(versions: &[(u32, PathBuf)]) -> bool {
        let ended = versions.iter().all(|(pid, _)| end(*pid));
        let theirs = |p: &Path| versions.iter().any(|(_, exe)| exe.parent().is_some_and(|dir| p.starts_with(dir)));
        for _ in 0..50 {
            let engines = ["whisper-server.exe", "llama-server.exe"].into_iter().flat_map(processes_named);
            if !ended || !engines.into_iter().any(|(_, p)| theirs(&p)) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        ended
    }

    /// Also true if it is gone already: the Parakeet engine is a second voxora.exe that ends with the first.
    /// Ending it is safe: every dictation is on disk the moment it was recognized, and its engines
    /// end with it (`winutil::adopt_child`).
    fn end(pid: u32) -> bool {
        unsafe {
            match OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, pid) {
                Ok(p) => {
                    let p = Handle(p);
                    // Fails if it is ending at this moment. Only the wait tells.
                    let _ = TerminateProcess(p.0, 0);
                    WaitForSingleObject(p.0, 10_000).0 == 0
                }
                Err(e) => e.code() == windows::Win32::Foundation::ERROR_INVALID_PARAMETER.to_hresult(),
            }
        }
    }

    struct Handle(HANDLE);
    impl Drop for Handle {
        fn drop(&mut self) {
            let _ = unsafe { CloseHandle(self.0) };
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn ending_a_version_waits_for_its_engines() {
            let dir = tempfile::tempdir().unwrap();
            let start = |name: &str, pings: &str| {
                let exe = dir.path().join(name);
                std::fs::copy(r"C:\Windows\System32\ping.exe", &exe).unwrap();
                let mut cmd = std::process::Command::new(&exe);
                (cmd.args(["-n", pings, "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap(), exe)
            };
            let (mut app, _) = start("voxora-test-app.exe", "30");
            let (mut engine, _) = start("whisper-server.exe", "3"); // gone after about 2 s
            let versions = processes_named("voxora-test-app.exe");
            assert!(end_all(&versions));
            assert!(app.try_wait().unwrap().is_some());
            assert!(engine.try_wait().unwrap().is_some(), "its engine still runs");
        }

        #[test]
        fn a_process_is_found_by_name_with_its_folder_and_can_be_ended() {
            assert_eq!(family(), None, "tests do not run inside a package");
            assert_eq!(engines(), None);
            let dir = tempfile::tempdir().unwrap();
            let exe = dir.path().join("voxora-test-copy.exe");
            std::fs::copy(r"C:\Windows\System32\ping.exe", &exe).unwrap();
            let mut child = std::process::Command::new(&exe)
                .args(["-n", "30", "127.0.0.1"])
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap();
            let found = processes_named("Voxora-Test-Copy.exe");
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].0, child.id());
            assert_eq!(found[0].1.file_name(), exe.file_name());
            assert!(end(child.id()));
            assert!(child.try_wait().unwrap().is_some());
            let pid = child.id();
            drop(child); // Windows forgets an ended process once nobody holds it
            assert!(end(pid), "gone already is as good as ended");
        }
    }
}
