use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::history::HistoryStore;
use crate::rich_overlay::SavedOverlay;

pub fn default_path() -> PathBuf {
    if let Some(path) = std::env::var_os("FREEFALL_OVERLAY_PATH") {
        return PathBuf::from(path);
    }
    HistoryStore::default_path().with_file_name("overlay-saved.json")
}

pub fn save(path: &Path, saved: &SavedOverlay) -> Result<usize, String> {
    let bytes = saved.to_bytes()?;
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|error| format!("could not create annotation folder: {error}"))?;
    }
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("saved annotation path has no file name")?;
    let temporary = path.with_file_name(format!("{file_name}.tmp"));
    fs::write(&temporary, &bytes).map_err(|error| format!("could not write saved annotations: {error}"))?;
    if path.exists() {
        fs::remove_file(path).map_err(|error| format!("could not replace saved annotations: {error}"))?;
    }
    fs::rename(&temporary, path).map_err(|error| format!("could not finish saved annotations: {error}"))?;
    Ok(saved.item_count())
}

pub fn load(path: &Path) -> Result<SavedOverlay, String> {
    let metadata = fs::metadata(path).map_err(|error| match error.kind() {
        ErrorKind::NotFound => "no saved annotations are available".to_string(),
        _ => format!("could not inspect saved annotations: {error}"),
    })?;
    if metadata.len() > SavedOverlay::MAX_FILE_BYTES as u64 {
        return Err("saved annotation file is too large".into());
    }
    let bytes = fs::read(path).map_err(|error| format!("could not read saved annotations: {error}"))?;
    SavedOverlay::from_bytes(&bytes)
}

pub fn clear(path: &Path) -> Result<bool, String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("could not remove saved annotations: {error}")),
    }
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use freefall_protocol::{InkDraw, InkShape};
    use serde_json::json;

    use super::*;
    use crate::rich_overlay::{Scene, Viewport};

    fn directory() -> PathBuf {
        std::env::temp_dir().join(format!(
            "freefall-annotation-store-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ))
    }

    fn saved() -> SavedOverlay {
        let mut scene = Scene::new(Viewport::new(0, 0, 1280, 720, 0).unwrap());
        scene
            .apply(
                &InkDraw {
                    shape: InkShape::Circle,
                    params: json!({"x":120,"y":90,"r":36}).as_object().unwrap().clone(),
                    color: Some("#806cff".into()),
                    ttl_ms: None,
                },
                1,
            )
            .unwrap();
        scene.saved_snapshot(2)
    }

    #[test]
    fn saves_loads_replaces_and_clears_annotation_files() {
        let directory = directory();
        let path = directory.join("overlay-saved.json");
        assert!(matches!(load(&path), Err(message) if message.contains("no saved annotations")));
        assert_eq!(save(&path, &saved()).unwrap(), 1);
        let loaded = load(&path).unwrap();
        assert_eq!(loaded, saved());
        assert_eq!(save(&path, &saved()).unwrap(), 1);
        assert!(clear(&path).unwrap());
        assert!(!clear(&path).unwrap());
        assert!(!path.exists());
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn rejects_oversized_annotation_files_before_parsing() {
        let directory = directory();
        fs::create_dir_all(&directory).unwrap();
        let path = directory.join("overlay-saved.json");
        fs::write(&path, vec![b' '; SavedOverlay::MAX_FILE_BYTES + 1]).unwrap();
        assert!(matches!(load(&path), Err(message) if message.contains("too large")));
        let _ = fs::remove_dir_all(directory);
    }
}
