//! Textures the game shares between all vehicles (`models\generic\*.txd`). Vehicle TXDs leave
//! them out, so a model looks unpainted without them.

use crate::rw::txd::{parse_txd, TxdTexture};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

pub type SharedTextures = Arc<HashMap<String, TxdTexture>>;

pub fn is_game_dir(dir: &Path) -> bool {
    dir.join("models/generic/vehicle.txd").is_file()
}

/// The folder picked by the user, else the game the opened file belongs to, else the one SA-MP uses.
pub fn find_game_dir(picked: Option<&Path>, opened: Option<&Path>) -> Option<PathBuf> {
    let around = opened.into_iter().flat_map(Path::ancestors);
    picked
        .into_iter()
        .chain(around)
        .find(|d| is_game_dir(d))
        .map(Path::to_path_buf)
        .or_else(|| samp_game_dir().filter(|d| is_game_dir(d)))
}

/// SA-MP stores the path of `gta_sa.exe` in the registry.
fn samp_game_dir() -> Option<PathBuf> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| {
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let out = std::process::Command::new("reg")
                .args(["query", r"HKCU\Software\SAMP", "/v", "gta_sa_exe"])
                .creation_flags(CREATE_NO_WINDOW)
                .output()
                .ok()?;
            let text = String::from_utf8_lossy(&out.stdout);
            let exe = text.split("REG_SZ").nth(1)?.lines().next()?.trim();
            Path::new(exe).parent().map(Path::to_path_buf)
        }
        #[cfg(not(target_os = "windows"))]
        None
    })
    .clone()
}

/// All shared textures by lowercase name. Decoded once per game folder.
pub fn shared_textures(game_dir: &Path) -> SharedTextures {
    static CACHE: Mutex<Option<(PathBuf, SharedTextures)>> = Mutex::new(None);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((dir, textures)) = cache.as_ref() {
        if dir == game_dir {
            return Arc::clone(textures);
        }
    }

    let mut files: Vec<PathBuf> = std::fs::read_dir(game_dir.join("models/generic"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("txd")))
        .collect();
    // The game itself only reads vehicle.txd for vehicles, so it wins over modded extras.
    files.sort_by_key(|p| {
        let is_main = p
            .file_stem()
            .is_some_and(|s| s.eq_ignore_ascii_case("vehicle"));
        (!is_main, p.clone())
    });

    let mut textures = HashMap::new();
    for file in files {
        let Ok(bytes) = std::fs::read(&file) else {
            continue;
        };
        let Ok(txd) = parse_txd(&bytes) else {
            continue;
        };
        for tex in txd.textures {
            textures.entry(tex.name.to_ascii_lowercase()).or_insert(tex);
        }
    }
    let textures = Arc::new(textures);
    *cache = Some((game_dir.to_path_buf(), Arc::clone(&textures)));
    textures
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_game_around_an_opened_archive() {
        let root = std::env::temp_dir().join(format!("scv_game_{}", std::process::id()));
        let generic = root.join("models/generic");
        std::fs::create_dir_all(&generic).unwrap();
        std::fs::create_dir_all(root.join("SAMP")).unwrap();
        std::fs::write(generic.join("vehicle.txd"), b"broken").unwrap();

        let img = root.join("SAMP/custom.img");
        assert_eq!(find_game_dir(None, Some(&img)), Some(root.clone()));
        // A picked folder that is not the game is skipped
        let wrong = root.join("SAMP");
        assert_eq!(find_game_dir(Some(&wrong), Some(&img)), Some(root.clone()));
        // An unreadable TXD must not break the preview
        assert!(shared_textures(&root).is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
