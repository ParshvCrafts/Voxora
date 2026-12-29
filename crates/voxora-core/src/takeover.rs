//! Moving from the installer version to the Microsoft Store version. Windows gives the Store version
//! a data folder of its own, so what the user already has is taken over once, when that folder is new.

use std::path::Path;

/// Copy history and settings from `old` to `new`, and give `new` the models without a second
/// download. `old` is only read. Nothing happens (`None`) if `new` already has data, or `old` has
/// none; otherwise returns the models that could not come along. Nobody may be using either folder.
pub fn take_over(old: &Path, new: &Path) -> Result<Option<Vec<String>>, String> {
    let has = |d: &Path, end: &str| DATA.iter().any(|f| d.join(format!("{f}{end}")).exists());
    if !has(old, "") {
        return Ok(None);
    }
    let err = |what: &str, e: std::io::Error| format!("{what}: {e}");
    std::fs::create_dir_all(new.join("models")).map_err(|e| err("data folder", e))?;
    // Two quick clicks start Voxora twice: the second waits here, then finds the data in place.
    let lock = std::fs::File::create(new.join("takeover.lock")).map_err(|e| err("lock", e))?;
    lock.lock().map_err(|e| err("lock", e))?;
    // A `.part` left behind means the last try was cut off (power loss), so nothing is in use yet.
    if has(new, "") && !has(new, ".part") {
        return Ok(None);
    }
    let (here, gone): (Vec<_>, Vec<_>) = DATA.iter().partition(|f| old.join(f).exists());
    for f in here {
        // Only the content (`fs::copy` would also copy "read-only"), and on the disk for real before it
        // gets its final name, or a power loss could leave an empty file there.
        let copy = || {
            let mut to = std::fs::File::create(new.join(format!("{f}.part")))?;
            std::io::copy(&mut std::fs::File::open(old.join(f))?, &mut to)?;
            to.sync_all()
        };
        copy().map_err(|e| err(f, e))?;
    }
    // Left by a try that was cut off; an old -wal must not meet a newer database.
    for f in gone {
        for left in [new.join(f), new.join(format!("{f}.part"))] {
            if left.exists() {
                std::fs::remove_file(left).map_err(|e| err(f, e))?;
            }
        }
    }
    let mut missed = Vec::new();
    for f in std::fs::read_dir(old.join("models")).into_iter().flatten().flatten() {
        let to = new.join("models").join(f.file_name());
        // A second name for the same file: no copy, no extra space, and it stays when the installer
        // version is removed. Not possible across drives; setup then downloads the model.
        if f.path().extension().is_none_or(|e| e != "part")
            && !to.exists()
            && let Err(e) = std::fs::hard_link(f.path(), &to)
        {
            missed.push(format!("{}: {e}", f.file_name().display()));
        }
    }
    for f in DATA {
        let part = new.join(format!("{f}.part"));
        if part.exists() {
            std::fs::rename(part, new.join(f)).map_err(|e| err(f, e))?;
        }
    }
    Ok(Some(missed))
}

/// The newest dictations may still be only in the `-wal` file, which SQLite reads beside the database.
const DATA: [&str; 3] = ["voxora.db-wal", "voxora.db", "settings.json"];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mode::Mode;
    use crate::store::Store;

    #[test]
    fn history_settings_and_models_come_along_and_the_old_folder_stays_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let (old, new) = (dir.path().join("old"), dir.path().join("new"));
        std::fs::create_dir_all(old.join("models")).unwrap();
        std::fs::write(old.join("models/a.bin"), "model").unwrap();
        std::fs::write(old.join("models/b.gguf.part"), "half").unwrap();
        std::fs::write(old.join("settings.json"), r#"{"mode":"math"}"#).unwrap();
        // Still open, as after a crash or a kill: the dictation is in the -wal file only.
        let store = Store::open(&old.join("voxora.db")).unwrap();
        store.insert_transcribed("a.exe", Mode::Clean, "never lose this", 1, 1).unwrap();
        assert!(std::fs::metadata(old.join("voxora.db-wal")).unwrap().len() > 0);
        let before = std::fs::read(old.join("voxora.db")).unwrap();

        assert_eq!(take_over(&old, &new), Ok(Some(vec![])));
        let got = Store::open(&new.join("voxora.db")).unwrap();
        let rows = got.search("", 10, 0).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].raw_text, "never lose this");
        assert_eq!(std::fs::read_to_string(new.join("settings.json")).unwrap(), r#"{"mode":"math"}"#);
        assert_eq!(std::fs::read_to_string(new.join("models/a.bin")).unwrap(), "model");
        assert!(!new.join("models/b.gguf.part").exists(), "half a download is not a model");
        assert_eq!(std::fs::read(old.join("voxora.db")).unwrap(), before);
        assert_eq!(store.search("", 10, 0).unwrap().len(), 1);

        // From now on the two are separate: a later start must not bring old data back.
        got.clear().unwrap();
        assert_eq!(take_over(&old, &new), Ok(None));
        assert!(got.search("", 10, 0).unwrap().is_empty());
    }

    #[test]
    fn a_takeover_that_was_cut_off_starts_again() {
        let dir = tempfile::tempdir().unwrap();
        let (old, new) = (dir.path().join("old"), dir.path().join("new"));
        std::fs::create_dir_all(&old).unwrap();
        std::fs::create_dir_all(&new).unwrap();
        std::fs::write(old.join("settings.json"), "{}").unwrap();
        // The history was in place already, the settings were not.
        std::fs::write(old.join("voxora.db"), "").unwrap();
        std::fs::write(new.join("voxora.db"), "").unwrap();
        std::fs::write(new.join("settings.json.part"), "{").unwrap();
        assert_eq!(take_over(&old, &new), Ok(Some(vec![])));
        assert_eq!(std::fs::read_to_string(new.join("settings.json")).unwrap(), "{}");
    }

    #[test]
    fn a_second_try_mixes_nothing_from_the_first() {
        let dir = tempfile::tempdir().unwrap();
        let (old, new) = (dir.path().join("old"), dir.path().join("new"));
        std::fs::create_dir_all(&old).unwrap();
        std::fs::create_dir_all(&new).unwrap();
        // Between the tries the old version ran and closed its database, so its -wal is gone.
        std::fs::write(old.join("voxora.db"), "newer").unwrap();
        std::fs::write(new.join("voxora.db-wal"), "stale").unwrap();
        std::fs::write(new.join("settings.json.part"), "stale").unwrap();
        assert_eq!(take_over(&old, &new), Ok(Some(vec![])));
        assert_eq!(std::fs::read_to_string(new.join("voxora.db")).unwrap(), "newer");
        for f in ["voxora.db-wal", "settings.json", "settings.json.part"] {
            assert!(!new.join(f).exists(), "{f}");
        }
    }

    #[test]
    fn two_starts_at_once_take_over_once() {
        for _ in 0..20 {
            let dir = tempfile::tempdir().unwrap();
            let (old, new) = (dir.path().join("old"), dir.path().join("new"));
            std::fs::create_dir_all(&old).unwrap();
            std::fs::write(old.join("voxora.db"), vec![7u8; 4 << 20]).unwrap();
            std::fs::write(old.join("settings.json"), "{}").unwrap();
            let start = || {
                std::thread::scope(|s| {
                    let both = [s.spawn(|| take_over(&old, &new)), s.spawn(|| take_over(&old, &new))];
                    both.map(|t| t.join().unwrap())
                })
            };
            let mut got = start();
            got.sort_by_key(|r| r != &Ok(None));
            assert_eq!(got, [Ok(None), Ok(Some(vec![]))]);
            assert!(!new.join("voxora.db.part").exists());
        }
    }

    #[test]
    fn a_read_only_file_comes_along_and_can_be_changed_here() {
        let dir = tempfile::tempdir().unwrap();
        let (old, new) = (dir.path().join("old"), dir.path().join("new"));
        std::fs::create_dir_all(&old).unwrap();
        let file = old.join("settings.json");
        std::fs::write(&file, "{}").unwrap();
        let before = std::fs::metadata(&file).unwrap().permissions();
        let mut locked = before.clone();
        locked.set_readonly(true);
        std::fs::set_permissions(&file, locked).unwrap();
        let got = take_over(&old, &new);
        std::fs::set_permissions(&file, before).unwrap(); // so the folder can be deleted
        assert_eq!(got, Ok(Some(vec![])));
        std::fs::write(new.join("settings.json"), "changed").unwrap();
    }

    #[test]
    fn a_new_user_has_nothing_to_take_over() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(take_over(&dir.path().join("old"), &dir.path().join("new")), Ok(None));
        assert!(!dir.path().join("new").exists());
    }
}
