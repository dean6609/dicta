//! Per-user settings and model cache locations. Program files live elsewhere.
use crate::engine::{Error, Result};
use std::path::{Path, PathBuf};

/// Settings, the model cache and the optional word list share one folder.
pub fn data_dir() -> Result<PathBuf> {
    data_dir_for("Dicta", "dicta")
}

/// Previous Dictado Lite data folder, kept read-only for one-way migration.
pub fn legacy_data_dir() -> Result<PathBuf> {
    data_dir_for("DictadoLite", "dictado-lite")
}

fn data_dir_for(app_name: &str, xdg_name: &str) -> Result<PathBuf> {
    #[cfg(windows)]
    {
        let _ = xdg_name;
        Ok(PathBuf::from(
            std::env::var_os("LOCALAPPDATA")
                .ok_or_else(|| Error::message("LOCALAPPDATA unavailable"))?,
        )
        .join(app_name))
    }
    #[cfg(target_os = "macos")]
    {
        let _ = xdg_name;
        Ok(home()?.join("Library/Application Support").join(app_name))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = app_name;
        Ok(
            match std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
                Some(base) => PathBuf::from(base),
                None => home()?.join(".local/share"),
            }
            .join(xdg_name),
        )
    }
}

#[cfg(not(windows))]
fn home() -> Result<PathBuf> {
    std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| Error::message("HOME unavailable"))
}

/// Refuse paths that pass through a symbolic link or Windows reparse point.
pub fn no_link(path: &Path) -> Result<()> {
    for ancestor in path.ancestors() {
        match std::fs::symlink_metadata(ancestor) {
            Ok(metadata) => {
                if is_link(&metadata) {
                    return Err(Error::message("Linked path refused"));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(Error::message(e)),
        }
    }
    Ok(())
}

fn is_link(metadata: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

/// Safely migrate settings, word list and cached GGUF models from an earlier
/// Dictado Lite folder into Dicta's data folder. Existing files in Dicta are
/// never overwritten, and legacy files are never deleted.
pub fn migrate_legacy_data() -> Result<()> {
    let legacy = legacy_data_dir()?;
    let target = data_dir()?;
    migrate_legacy_data_in(&legacy, &target)
}

pub fn migrate_legacy_data_in(legacy: &Path, target: &Path) -> Result<()> {
    if legacy == target {
        return Ok(());
    }
    let meta = match std::fs::symlink_metadata(legacy) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(Error::message(e)),
    };
    if is_link(&meta) || !meta.is_dir() {
        return Ok(());
    }
    no_link(legacy)?;
    no_link(target)?;

    for name in ["settings.json", crate::cleanup::REPLACEMENTS_FILE] {
        copy_missing_file(&legacy.join(name), &target.join(name), false)?;
    }

    let legacy_models = legacy.join("models");
    if let Ok(models_meta) = std::fs::symlink_metadata(&legacy_models) {
        if !is_link(&models_meta) && models_meta.is_dir() {
            let target_models = target.join("models");
            for entry in std::fs::read_dir(&legacy_models).map_err(Error::message)? {
                let entry = entry.map_err(Error::message)?;
                let src = entry.path();
                let Some(name) = src.file_name().and_then(|s| s.to_str()) else {
                    continue;
                };
                if !name.ends_with(".gguf") {
                    continue;
                }
                copy_missing_file(&src, &target_models.join(name), true)?;
            }
        }
    }
    Ok(())
}

fn copy_missing_file(src: &Path, dst: &Path, prefer_hard_link: bool) -> Result<()> {
    let src_meta = match std::fs::symlink_metadata(src) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(Error::message(e)),
    };
    if is_link(&src_meta) || !src_meta.is_file() {
        return Ok(());
    }
    if std::fs::symlink_metadata(dst).is_ok() {
        return Ok(());
    }
    let parent = dst
        .parent()
        .ok_or_else(|| Error::message("Invalid migration target"))?;
    std::fs::create_dir_all(parent).map_err(Error::message)?;
    no_link(parent)?;
    if prefer_hard_link {
        match std::fs::hard_link(src, dst) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Ok(()),
            Err(_) => {}
        }
        if std::fs::symlink_metadata(dst).is_ok() {
            return Ok(());
        }
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(Error::message)?
        .as_nanos();
    let temp = dst.with_extension(format!("migrate-{}-{stamp}.part", std::process::id()));
    no_link(&temp)?;
    let copy_result = std::fs::copy(src, &temp).map_err(Error::message);
    if let Err(e) = copy_result {
        let _ = std::fs::remove_file(&temp);
        return Err(e);
    }
    #[cfg(windows)]
    {
        let result = std::fs::rename(&temp, dst);
        if result.is_ok() {
            return Ok(());
        }
        let _ = std::fs::remove_file(&temp);
        if std::fs::symlink_metadata(dst).is_ok() {
            return Ok(());
        }
        Err(Error::message(result.unwrap_err()))
    }
    #[cfg(not(windows))]
    {
        let result = std::fs::hard_link(&temp, dst);
        let _ = std::fs::remove_file(&temp);
        match result {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
            Err(e) => Err(Error::message(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(label: &str) -> PathBuf {
        #[cfg(unix)]
        let base = std::fs::canonicalize(std::env::temp_dir()).unwrap();
        #[cfg(not(unix))]
        let base = std::env::temp_dir();
        let root = base.join(format!(
            "dicta-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn data_dir_is_absolute_and_named() {
        let dir = data_dir().unwrap();
        let legacy = legacy_data_dir().unwrap();
        assert!(dir.is_absolute());
        assert!(dir
            .file_name()
            .unwrap()
            .to_string_lossy()
            .eq_ignore_ascii_case("dicta"));
        assert_ne!(dir, legacy);
        assert!(legacy.to_string_lossy().to_lowercase().contains("dictado"));
    }

    #[test]
    fn migrates_legacy_settings_wordlist_and_models_without_deleting_or_overwriting() {
        let root = temp_root("migrate");
        let legacy = root.join("DictadoLite");
        let target = root.join("Dicta");
        std::fs::create_dir_all(legacy.join("models")).unwrap();
        std::fs::write(legacy.join("settings.json"), r#"{"cleanup":false}"#).unwrap();
        std::fs::write(legacy.join("replacements.txt"), "hit have = GitHub\n").unwrap();
        std::fs::write(legacy.join("models/007a5976-parakeet.gguf"), b"weights").unwrap();
        std::fs::write(legacy.join("models/incomplete.part"), b"partial").unwrap();

        migrate_legacy_data_in(&legacy, &target).unwrap();

        assert_eq!(
            std::fs::read_to_string(target.join("settings.json")).unwrap(),
            r#"{"cleanup":false}"#
        );
        assert_eq!(
            std::fs::read_to_string(target.join("replacements.txt")).unwrap(),
            "hit have = GitHub\n"
        );
        assert_eq!(
            std::fs::read(target.join("models/007a5976-parakeet.gguf")).unwrap(),
            b"weights"
        );
        assert!(!target.join("models/incomplete.part").exists());
        // Legacy files must remain untouched.
        assert!(legacy.join("settings.json").is_file());
        assert!(legacy.join("replacements.txt").is_file());
        assert!(legacy.join("models/007a5976-parakeet.gguf").is_file());

        // Existing Dicta files must never be overwritten on subsequent runs.
        std::fs::write(target.join("settings.json"), r#"{"cleanup":true}"#).unwrap();
        std::fs::write(target.join("replacements.txt"), "doker = Docker\n").unwrap();
        std::fs::write(target.join("models/007a5976-parakeet.gguf"), b"newer").unwrap();
        migrate_legacy_data_in(&legacy, &target).unwrap();
        assert_eq!(
            std::fs::read_to_string(target.join("settings.json")).unwrap(),
            r#"{"cleanup":true}"#
        );
        assert_eq!(
            std::fs::read_to_string(target.join("replacements.txt")).unwrap(),
            "doker = Docker\n"
        );
        assert_eq!(
            std::fs::read(target.join("models/007a5976-parakeet.gguf")).unwrap(),
            b"newer"
        );

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn migration_is_noop_when_legacy_folder_is_absent() {
        let root = temp_root("migrate-noop");
        let legacy = root.join("missing");
        let target = root.join("Dicta");
        migrate_legacy_data_in(&legacy, &target).unwrap();
        assert!(!target.exists());
        std::fs::remove_dir_all(root).unwrap();
    }
}
