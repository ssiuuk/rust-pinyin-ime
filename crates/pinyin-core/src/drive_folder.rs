//! Sync through a Google Drive for desktop folder: no OAuth setup needed.

use std::path::{Path, PathBuf};

/// File in the user folder naming the sync folder, when one is used.
pub const FOLDER_FILE: &str = "sync_folder.txt";

/// The folder used for sync instead of the Drive API, if one is set.
pub fn sync_folder(user_dir: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(user_dir.join(FOLDER_FILE)).ok()?;
    let line = text.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#'))?;
    Some(PathBuf::from(line))
}

/// Sets (or with `None` clears) the sync folder. A folder is used as given;
/// pass e.g. `G:\My Drive\RustPinyin`.
pub fn set_sync_folder(user_dir: &Path, folder: Option<&Path>) -> Result<(), String> {
    let file = user_dir.join(FOLDER_FILE);
    match folder {
        None => {
            let _ = std::fs::remove_file(file);
            Ok(())
        }
        Some(dir) => {
            std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
            std::fs::create_dir_all(user_dir).map_err(|e| format!("cannot create the user folder: {e}"))?;
            std::fs::write(&file, format!("{}\n", dir.display())).map_err(|e| format!("cannot save the setting: {e}"))
        }
    }
}

/// True when sync is set up, either way.
pub fn is_configured(user_dir: &Path) -> bool {
    sync_folder(user_dir).is_some() || user_dir.join("google_token.bin").exists()
}

/// "My Drive" folders of Google Drive for desktop on this PC, most likely first
/// (normally `G:\My Drive`). Each result is the "My Drive" folder itself.
pub fn detect_drive_folders() -> Vec<PathBuf> {
    const NAMES: [&str; 3] = ["My Drive", "我的雲端硬碟", "我的云端硬盘"];
    let mut roots: Vec<PathBuf> = Vec::new();
    if cfg!(windows) {
        // Drive for desktop mounts a virtual drive, G: unless taken.
        for letter in std::iter::once('G').chain(('D'..='Z').filter(|&c| c != 'G')) {
            roots.push(PathBuf::from(format!("{letter}:\\")));
        }
    }
    if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
        let home = PathBuf::from(home);
        // Mirror mode puts "My Drive" straight in the user folder.
        roots.push(home.clone());
        roots.push(home.join("Google Drive"));
        roots.push(home.join("GoogleDrive"));
    }
    let mut out = Vec::new();
    for root in roots {
        for n in NAMES {
            let p = root.join(n);
            if p.is_dir() && !out.contains(&p) {
                out.push(p);
            }
        }
    }
    out
}

