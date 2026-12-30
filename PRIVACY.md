# Privacy

Voxora turns speech into text on your own computer, unless you choose to use an online provider with
your own API key. Its developer receives nothing either way: there is no account, no telemetry, no
advertising and no server of ours.

## What stays on your computer

| Data | Where and how long |
|---|---|
| Your voice | Only in memory, while a dictation is being recognized. Voxora never writes audio to disk. |
| Your dictations (exact words, final text, name of the app they went to, times) | In a database in Voxora's data folder, so you can find and copy them again. **Settings** turns history off or deletes entries after a number of days; the **History** page deletes one entry or all of them. |
| Your settings, dictionary and app rules | In the same folder, until you delete them. |
| Your API key, if you add one | In Windows Credential Manager or the macOS keychain, never in a file of Voxora. It is sent only to the provider you saved it for. **Settings** removes it; uninstalling Voxora does not. |
| Logs | In the same folder, to find the cause of problems. They hold technical events, timings and the names of the apps you dictated into, never what you said. |

While you dictate, Voxora looks at the name of the app you are typing in (on Windows also its window
title) to pick a writing mode. The microphone is on only while you dictate.

The data folder is `%LOCALAPPDATA%\Voxora` on Windows, a folder of its own that Windows manages for
the Microsoft Store version, and `~/Library/Application Support/Voxora` on macOS. **Settings > Open
data folder** shows it. Uninstalling the Microsoft Store version deletes it. With the other versions it stays until
you delete it.

If you move from the installer to the Microsoft Store version, your history is copied. The first copy stays in
`%LOCALAPPDATA%\Voxora`, also after you uninstall that version and when you clear the history in the new one. Delete that folder
to remove it; what you dictated in that version after moving is only there.

## When Voxora uses the internet

- **Setup** downloads the speech and rewrite models, and for some versions the programs that run them, from Hugging Face and
  GitHub. Like every website you visit, they see your IP address.
- **"Tell me about new versions"**, off unless you turn it on, asks GitHub once a day for the number of
  the newest version. The Microsoft Store version does not have this; the Store updates it.
- **Links you click** (report a problem, release notes) open in your browser.
- **Your own API key**, off unless you turn it on. Then the provider you chose (for example Groq or OpenAI)
  gets the recording of each dictation, its text for the rewrite, and the words in your dictionary. Its own
  terms say what it does with them. The words shown while you speak are still recognized on your computer.
  **Settings** can also send only the recordings or only the text. While it is on, Voxora's window
  shows the name of the server.
- **Your own AI server.** If you enter the address of another rewrite server in Settings, the text of
  your dictations goes to that server. The built-in one runs on your computer.

Nothing you say or type is part of any of the first three.

## AI-written text

The optional AI rewrite is a language model that runs on your computer, or at the provider you chose. It can make mistakes: read
what it wrote before you rely on it. **History** always has your exact words. Please report wrong or
offensive output with **Settings > Report a problem**.

## Questions

Open an issue at <https://github.com/ParshvCrafts/Voxora/issues>. Issues are public, so leave out
private text. Changes to this page are visible in its
[history](https://github.com/ParshvCrafts/Voxora/commits/main/PRIVACY.md).

Last changed: December 30, 2026
