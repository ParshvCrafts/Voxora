# Troubleshooting

Logs: `%LOCALAPPDATA%\Voxora\logs\` (`voxora.*.log`, `whisper-server.log`, `llama-server.log`).
Settings → General → **Logs** opens the folder. Set `VOXORA_LOG=debug` for more detail.

| Symptom | Cause | Fix |
|---|---|---|
| Pill says "Admin window: press Ctrl+V to paste" | The target app runs as Administrator. Windows (UIPI) blocks synthetic keystrokes from a normal app into an elevated one. | Press Ctrl+V yourself; the text is on the clipboard. Or run Voxora as admin too. |
| The dictation key does nothing in one window | That app runs as Administrator (Task Manager, some installers and games). Windows hides the keyboard from normal apps there. | Click into another window first, or start Voxora as administrator too. |
| An app pastes your *old* clipboard | It reads the clipboard twice, the second time late. | Settings → Clipboard and privacy → raise **Wait before restoring** (e.g. 500 ms). |
| "No sound from the mic. Is it muted?" | The device delivers digital silence (hardware mute switch, privacy setting). | Windows Settings → Privacy → Microphone → allow desktop apps; check the mute key. On a Mac: System Settings → Privacy & Security → Microphone → turn on Voxora. |
| "Windows blocks the mic: Settings > Privacy." | A microphone switch of Windows is off. | Windows Settings → Privacy & security → Microphone: turn on **Microphone access** and **Let desktop apps access your microphone**. |
| The dot in the pill stays grey for a moment | The microphone is still starting; a Bluetooth headset can take a second or two. | Speak when the dot turns red. |
| "No speech detected" | Voice activity detection heard less than 0.2 s of speech. | Speak after the pill appears; check the mic in Settings → Microphone. |
| Speech / Rewrite status shows `error` | A server failed to start (often GPU memory used by a game or training job). | Voxora continues on the processor and goes back to the GPU by itself once it works again. To try at once: free its memory, then tray → **Restart engines**. |
| First dictation after boot is slow | Models load into VRAM (~5–15 s) after login. | Wait for "ready" in the tray menu's status line or on the Home page. |
| Right Alt no longer types @, { or € | On many keyboard layouts Right Alt is AltGr. New installs notice and use Right Ctrl; a layout added later is not noticed. | Settings → Keyboard → choose another key (e.g. Right Ctrl, F13). |
| Dictation feels slow | Without an NVIDIA GPU everything runs on the processor. | With an AMD or Intel card, the Microsoft Store version can test it: Settings → Speech and rewriting → **Use my graphics card**. Settings → Speech and rewriting: pick **Whisper small**, or **Parakeet** if you mostly dictate ordinary text in a European language, and turn off **AI rewrite** if you can do without it. |
| Home says speech recognition did not start | The reason is in brackets, and in `whisper-server.log`. | Click **Restart**. If it stays, attach the log to a [bug report](https://github.com/ParshvCrafts/Voxora/issues). Logs never contain your words. |
| Windows blocks the installer with no "Run anyway" | Smart App Control (on some new Windows 11 PCs) blocks every unsigned app. | There is no exception for one app. Voxora cannot run while it is on. The switch is in Windows Security → App & browser control → Smart App Control; [read what it does](https://support.microsoft.com/en-us/topic/what-is-smart-app-control-285ea03d-fa88-4d56-882e-6698afdb7003) before you decide. |
| "Voxora needs Microsoft Edge WebView2" | The part of Windows that draws Voxora's window is missing (some Windows 10 PCs). | Install it from the page that opens, then start Voxora again. |
| Setup says the download failed | No connection, or a company or school network that blocks Hugging Face. Voxora uses the proxy from the Windows settings and has a second source on GitHub. | Try another network, for example a phone hotspot. What is already downloaded is kept. |
| Ctrl+Alt+V conflicts with Word/Excel Paste Special | Same shortcut. | Settings → Keyboard → change **Paste last dictation**. |
| The cleaned-up text changed or dropped something | The AI edit is checked, but no check is perfect. | Press **Ctrl+Alt+R** to paste your exact words, or open **History**, choose **Exact words** and click Copy. |
| Ctrl+Alt+R is used by another app | Same shortcut. | Settings → Keyboard → change **Paste exact words**. |
| "Windows protected your PC" when you run the installer | The installer is not signed, and Windows warns about every program it has not seen many people download. | "More info → Run anyway", or use the [Microsoft Store version](https://apps.microsoft.com/detail/9PJ43B6CWRXB). |
| Text lands in the wrong window | Voxora pastes into whatever has focus at the moment the text is ready. | Keep focus in the target until the pill disappears (typically < 1 s). |

## Your own API key

| Symptom | Cause | Fix |
|---|---|---|
| Pill says "API limit reached. Finished here." | Your key has no requests or budget left for now. Your computer did the work. | Nothing. Voxora asks the provider again when the limit ends; Settings → Your own API key shows the time. |
| Pill says "API key refused" | The key was deleted, or may not use this model. | Settings → Your own API key → **Remove**, then save a new key. |
| Pill says "API request refused" | Most often a model name the provider does not have. | Check both names; **Test** lists the ones it does not know. |
| "No API connection" or "API too slow" | No internet, or the provider is down. | Nothing. Voxora tries again after 30 seconds, then less and less often. |
| "Retry from the tray" | **Finish on this computer if the provider fails** is off. | Tray → **Retry failed recording** sends all waiting recordings again, in order. They are kept in memory until you quit. |
| Slow after "Finished here." | Without a graphics card your computer needs a few seconds. | Settings → Speech and rewriting: smaller models are faster. |
| A message says the address needs https:// | Without it others on the way could read your key. | Use https://. Only addresses in your own network may use http://. |

## Recovering text
Every dictation is saved to `%LOCALAPPDATA%\Voxora\voxora.db` *before* it is pasted. If a paste
was missed: **Ctrl+Alt+V** pastes the last dictation, or open **History** and click Copy.
If transcription itself failed, tray → **Retry failed recording** re-runs the audio (kept in RAM only).

## macOS (beta)

| Symptom | Cause | Fix |
|---|---|---|
| "Voxora can't be opened because Apple cannot check it" | The app is ad-hoc signed, not notarized (notarization needs a paid Apple account). | Open it once, close the dialog, then System Settings > Privacy & Security > scroll down > **Open Anyway**. Or in Terminal: `xattr -dr com.apple.quarantine /Applications/Voxora.app` |
| Banner "One permission to go", or the key does nothing | Voxora needs Accessibility to hear the dictation key and to press Command+V for you. | Click **Open System Settings** in the banner and turn Voxora on under Accessibility. The banner disappears within two seconds. |
| The same on macOS 27.3 or later | Apple moved this permission to a page called System & App Protection Override. | Click **Open System Settings** in the banner, then **+**, add Voxora and choose **Override System Protections**. With **Choose Apps** macOS does not let Voxora hear the dictation key. If the banner stays, quit Voxora and open it again. |
| Accessibility switch is on but the key still does nothing after an update | macOS ties the permission to the exact build, and each update is a new build. | Click **Open System Settings** in Voxora's banner. It removes the old entry, so you can turn Voxora on again. |
| Pill says "Secure input is on: press Command+V" | A password field, or a terminal with Secure Keyboard Entry enabled, blocks synthetic keystrokes. | Press Command+V yourself. In Terminal or iTerm2, turn off Secure Keyboard Entry in the app menu if you want automatic pasting. |
| No sound from the mic | Microphone permission was denied on first use. | System Settings > Privacy & Security > Microphone > turn on Voxora. |
| Esc or the dictation key also reaches the app | By design on macOS: Voxora only listens to the keyboard, it never blocks keys. | Nothing to fix. Right Option on its own types nothing. |
| Where are the logs and my history? | | Logs: `~/Library/Application Support/Voxora/logs`. History database: `voxora.db` in the same folder. Settings > Something not working? > **Logs** opens the folder. |
| An app missed the paste | | **Control+Option+V** pastes the last dictation again, or open History and click Copy. |
| App rules based on a window title don't apply | Reading other apps' window titles needs Screen Recording permission, which Voxora never asks for. | Use app-name rules (for example `Code`, `Terminal`, `Mail`). |
