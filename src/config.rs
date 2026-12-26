use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub last_folder: Option<String>,
    pub recent_folders: Vec<String>,
    pub favorites: BTreeSet<String>,
    pub notes: BTreeMap<String, String>,
    pub recursive_scan: bool,
    pub auto_match_txd: bool,
    pub show_grid: bool,
    pub show_axes: bool,
    pub show_bbox: bool,
    pub show_textures: bool,
    pub show_wireframe: bool,
    pub auto_rotate: bool,
    pub backface_culling: bool,
    pub bg_preset: usize,
    pub fov_degrees: f32,
    /// Picked by hand; normally the game is found on its own
    pub game_dir: Option<String>,
    /// Primary and secondary vehicle colour
    pub paint: [[u8; 3]; 2],
    pub show_damaged: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            last_folder: None,
            recent_folders: Vec::new(),
            favorites: BTreeSet::new(),
            notes: BTreeMap::new(),
            recursive_scan: false,
            auto_match_txd: true,
            show_grid: true,
            show_axes: true,
            show_bbox: false,
            show_textures: true,
            show_wireframe: false,
            auto_rotate: false,
            backface_culling: false,
            bg_preset: 0,
            fov_degrees: 45.0,
            game_dir: None,
            paint: [[214, 218, 224], [52, 58, 68]],
            show_damaged: false,
        }
    }
}

/// Folder for settings and AI tags. `SAMP_CACHE_VIEWER_CONFIG_DIR` overrides it (used by tests).
pub fn config_dir() -> Option<PathBuf> {
    match std::env::var_os("SAMP_CACHE_VIEWER_CONFIG_DIR") {
        Some(dir) => Some(PathBuf::from(dir)),
        None => dirs::config_dir().map(|d| d.join("samp-cache-viewer")),
    }
}

impl AppConfig {
    pub fn config_path() -> Option<PathBuf> {
        config_dir().map(|d| d.join("config.json"))
    }

    pub fn load() -> Self {
        let Some(path) = Self::config_path() else {
            return Self::default();
        };
        let Ok(text) = std::fs::read_to_string(&path) else {
            return Self::default();
        };
        serde_json::from_str(&text).unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(path) = Self::config_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(path, json);
        }
    }

    pub fn push_recent(&mut self, folder: &str) {
        self.last_folder = Some(folder.to_string());
        self.recent_folders.retain(|f| f != folder);
        self.recent_folders.insert(0, folder.to_string());
        self.recent_folders.truncate(12);
        self.save();
    }

    pub fn toggle_favorite(&mut self, key: &str) -> bool {
        let inserted = if self.favorites.contains(key) {
            self.favorites.remove(key);
            false
        } else {
            self.favorites.insert(key.to_string());
            true
        };
        self.save();
        inserted
    }

    pub fn is_favorite(&self, key: &str) -> bool {
        self.favorites.contains(key)
    }
}
