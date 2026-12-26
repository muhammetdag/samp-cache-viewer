use crate::archive::{safe_file_name, Archive, Source};
use crate::rw::{dff, txd};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Dff,
    Txd,
    /// Anything else an IMG archive can hold (.col, .ifp, .ipl, ...). Never listed for folders.
    Other,
}

impl FileKind {
    pub fn label(&self) -> &'static str {
        match self {
            FileKind::Dff => "DFF",
            FileKind::Txd => "TXD",
            FileKind::Other => "Diğer",
        }
    }

    pub fn from_name(name: &str) -> Self {
        match name.rsplit_once('.') {
            Some((_, ext)) if ext.eq_ignore_ascii_case("dff") => FileKind::Dff,
            Some((_, ext)) if ext.eq_ignore_ascii_case("txd") => FileKind::Txd,
            _ => FileKind::Other,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelCategory {
    Unknown,
    Skin,
    Vehicle,
    Weapon,
    Object,
}

impl ModelCategory {
    pub fn label(&self) -> &'static str {
        match self {
            ModelCategory::Unknown => "Diğer",
            ModelCategory::Skin => "Skin",
            ModelCategory::Vehicle => "Araç",
            ModelCategory::Weapon => "Silah",
            ModelCategory::Object => "Obje",
        }
    }
}

pub fn classify_model(kind: FileKind, frame_names: &[String], tex_names: &[String]) -> ModelCategory {
    if kind != FileKind::Dff {
        return ModelCategory::Unknown;
    }

    let mut veh_hits = 0usize;
    let mut ped_hits = 0usize;
    let mut wep_hits = 0usize;

    for raw in frame_names {
        let f = raw.to_ascii_lowercase();
        if f.contains("chassis")
            || f.contains("wheel_")
            || f.contains("bump_")
            || f.contains("bonnet")
            || f.contains("boot")
            || f.contains("windscreen")
            || f.contains("exhaust")
            || f.contains("headlights")
            || f.contains("taillights")
            || f.contains("ped_frontseat")
            || f.contains("door_lf")
            || f.contains("door_rf")
        {
            veh_hits += 1;
        }
        if f.contains("pelvis")
            || f.contains("spine")
            || f.contains("l thigh")
            || f.contains("r thigh")
            || f.contains("l calf")
            || f.contains("r calf")
            || f.contains("l upperarm")
            || f.contains("r upperarm")
            || f.contains("bip01")
            || f == "head"
            || f == "neck"
            || f == "jaw"
        {
            ped_hits += 1;
        }
        if f.contains("gun_")
            || f.contains("muzzle")
            || f.contains("barrel")
            || f.contains("gunflash")
        {
            wep_hits += 1;
        }
    }

    if veh_hits >= 2 {
        return ModelCategory::Vehicle;
    }
    if ped_hits >= 3 {
        return ModelCategory::Skin;
    }
    if wep_hits >= 1 {
        return ModelCategory::Weapon;
    }

    // Fallback check on texture names for weapons & vehicles
    for raw in tex_names {
        let t = raw.to_ascii_lowercase();
        if t.contains("ak47")
            || t.contains("m4a")
            || t.contains("deagle")
            || t.contains("desert_eagle")
            || t.contains("shotgun")
            || t.contains("sniper")
            || t.contains("glock")
            || t.contains("beretta")
            || t.contains("mp5")
            || t.contains("uzi")
            || t.contains("colt45")
            || t.contains("tec9")
        {
            return ModelCategory::Weapon;
        }
        if t.contains("remapbody") || t.contains("vehiclelights") || t.contains("vehiclegrunge") {
            return ModelCategory::Vehicle;
        }
    }

    ModelCategory::Object
}

/// Expands a user query into weighted semantic keywords (Turkish & English) for SA-MP assets.
pub fn expand_search_terms(query_lower: &str) -> Vec<&'static str> {
    match query_lower {
        "fbi" | "fib" => vec![
            "fbi", "fib", "fed", "federal", "agent", "dea", "cia", "swat", "police", "cop", "pd",
            "lspd", "sfpd", "lvpd", "lapd", "sheriff", "badge", "vest", "kevlar", "tactical",
            "armor", "enforcer", "suit",
        ],
        "polis" | "police" | "cop" | "pd" | "lspd" | "lapd" => vec![
            "police", "polis", "cop", "pd", "lspd", "sfpd", "lvpd", "lapd", "sheriff", "swat",
            "fbi", "fib", "officer", "trooper", "badge", "siren", "cruiser", "patrol", "vest",
        ],
        "swat" | "ozel" | "özel" | "tactical" => vec![
            "swat", "tactical", "riot", "kevlar", "vest", "helmet", "armor", "specops", "fbi",
            "police", "enforcer", "gasmask", "mask", "balaclava",
        ],
        "asker" | "army" | "military" | "soldier" => vec![
            "army", "military", "soldier", "camo", "desert", "navy", "marine", "helmet", "vest",
            "swat", "khaki", "patriot", "barracks", "rhino",
        ],
        "doktor" | "doctor" | "ems" | "medic" | "saglik" | "sağlık" => vec![
            "medic", "ems", "doctor", "doktor", "paramedic", "ambulance", "hospital", "nurse",
            "health", "med", "emt",
        ],
        "itfaiye" | "fire" | "fd" | "lafd" => vec![
            "fire", "fd", "lafd", "lsfd", "firefighter", "firetruck", "rescue", "ems",
        ],
        "silah" | "gun" | "weapon" => vec![
            "gun", "weapon", "ak47", "ak", "m4", "deagle", "pistol", "colt", "shotgun", "sniper",
            "rifle", "mp5", "uzi", "tec9", "glock", "beretta", "knife", "bat", "muzzle", "scope",
            "mag", "ammo", "suppressor", "silencer",
        ],
        "araba" | "arac" | "araç" | "car" | "vehicle" => vec![
            "chassis", "wheel", "sedan", "coupe", "suv", "truck", "van", "bmw", "merc", "mercedes",
            "audi", "ford", "nissan", "toyota", "ferrari", "lambo", "porsche", "dodge", "chevy",
            "mustang", "civic", "golf", "passat", "corolla", "gtr", "supra", "charger", "tahoe",
        ],
        "motor" | "bike" | "moto" => vec![
            "bike", "moto", "nrg", "pcj", "sanchez", "faggio", "harley", "yamaha", "honda",
            "ducati", "kawasaki", "chopper", "bf400", "fcr",
        ],
        "kadin" | "kadın" | "female" | "woman" | "girl" => vec![
            "female", "woman", "girl", "lady", "bitch", "dress", "skirt", "hair", "makeup",
            "bikini", "heel",
        ],
        "cete" | "çete" | "gang" | "mafia" => vec![
            "gang", "ballas", "grove", "vagos", "azteca", "crip", "blood", "mafia", "triad",
            "yakuza", "biker", "hood", "bandana", "thug", "og", "fam", "dnb",
        ],
        "yelek" | "vest" | "zirh" | "zırh" => vec![
            "vest", "kevlar", "armor", "armour", "plate", "swat", "fbi", "tactical", "carrier",
        ],
        "sapka" | "şapka" | "hat" | "kask" | "helmet" => vec![
            "hat", "cap", "helmet", "kask", "beanie", "beret", "bandana", "mask", "skully",
        ],
        _ => Vec::new(),
    }
}

#[derive(Debug, Clone)]
pub struct CacheEntry {
    pub id: usize,
    pub name: String,
    pub name_lower: String,
    pub stem: String,
    /// Location shown to the user. For archive entries this is `<archive>\<name>`, not a real file.
    pub path: PathBuf,
    /// Where the bytes are read from.
    pub source: Source,
    /// Id of the matching `archive::Entry` when an IMG archive is open.
    pub archive_id: Option<u64>,
    pub kind: FileKind,
    pub category: ModelCategory,
    pub size_bytes: u64,
    // Populated by background indexing
    pub indexed: bool,
    pub parse_error: Option<String>,
    pub rw_version: u32,
    pub texture_names: Vec<String>,
    pub textures_lower: Vec<String>,
    pub frame_names: Vec<String>,
    pub frames_lower: Vec<String>,
    pub vertex_count: usize,
    pub triangle_count: usize,
    pub geometry_count: usize,
    pub texture_count: usize,
    /// Cached count of textures matched in at least one TXD (for DFF entries)
    pub matched_tex_count: usize,
    /// Cached best TXD candidate index (for DFF entries)
    pub best_txd_id: Option<usize>,
}

impl CacheEntry {
    fn new(name: String, stem: String, path: PathBuf, source: Source, size_bytes: u64) -> Self {
        let kind = FileKind::from_name(&name);
        CacheEntry {
            id: 0,
            name_lower: name.to_ascii_lowercase(),
            name,
            stem,
            path,
            source,
            archive_id: None,
            kind,
            category: ModelCategory::Unknown,
            size_bytes,
            // There is nothing to index in other file types.
            indexed: kind == FileKind::Other,
            parse_error: None,
            rw_version: 0,
            texture_names: Vec::new(),
            textures_lower: Vec::new(),
            frame_names: Vec::new(),
            frames_lower: Vec::new(),
            vertex_count: 0,
            triangle_count: 0,
            geometry_count: 0,
            texture_count: 0,
            matched_tex_count: 0,
            best_txd_id: None,
        }
    }

    /// Extension in upper case, for file types without their own label.
    /// Takes over the result of indexing this entry.
    pub fn set_index(&mut self, res: IndexResult) {
        self.indexed = true;
        self.parse_error = res.parse_error;
        self.rw_version = res.rw_version;
        self.textures_lower = res.texture_names.iter().map(|s| s.to_lowercase()).collect();
        self.texture_names = res.texture_names;
        self.frames_lower = res.frame_names.iter().map(|s| s.to_lowercase()).collect();
        self.frame_names = res.frame_names;
        self.category = res.category;
        self.vertex_count = res.vertex_count;
        self.triangle_count = res.triangle_count;
        self.geometry_count = res.geometry_count;
        self.texture_count = res.texture_count;
    }

    pub fn type_label(&self) -> String {
        match (self.kind, self.name.rsplit_once('.')) {
            (FileKind::Other, Some((_, ext))) if !ext.is_empty() => ext.to_uppercase(),
            _ => self.kind.label().to_string(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct IndexResult {
    pub id: usize,
    pub parse_error: Option<String>,
    pub rw_version: u32,
    pub texture_names: Vec<String>,
    pub frame_names: Vec<String>,
    pub category: ModelCategory,
    pub vertex_count: usize,
    pub triangle_count: usize,
    pub geometry_count: usize,
    pub texture_count: usize,
}

#[derive(Debug, Clone)]
pub struct TxdMatch {
    pub entry_id: usize,
    pub matched: usize,
    pub total: usize,
}

impl TxdMatch {
    pub fn ratio(&self) -> f32 {
        if self.total == 0 {
            0.0
        } else {
            (self.matched as f32 / self.total as f32).clamp(0.0, 1.0)
        }
    }

    pub fn percent(&self) -> u32 {
        (self.ratio() * 100.0).round() as u32
    }
}

#[derive(Default)]
pub struct CacheIndex {
    pub tex_to_txds: HashMap<String, Vec<usize>>,
    pub tex_to_dffs: HashMap<String, Vec<usize>>,
}

impl CacheIndex {
    pub fn clear(&mut self) {
        self.tex_to_txds.clear();
        self.tex_to_dffs.clear();
    }

    pub fn insert_entry(&mut self, entry: &CacheEntry) {
        let mut seen = HashSet::new();
        for name in &entry.texture_names {
            let key = name.trim().to_ascii_lowercase();
            if key.is_empty() || !seen.insert(key.clone()) {
                continue;
            }
            match entry.kind {
                FileKind::Txd => self.tex_to_txds.entry(key).or_default().push(entry.id),
                FileKind::Dff => self.tex_to_dffs.entry(key).or_default().push(entry.id),
                FileKind::Other => {}
            }
        }
    }

    /// Returns ranked TXD candidates that supply textures for a given DFF entry.
    pub fn find_txds_for_dff(&self, dff_entry: &CacheEntry, limit: usize) -> Vec<TxdMatch> {
        let mut required = HashSet::new();
        for t in &dff_entry.texture_names {
            let k = t.trim().to_ascii_lowercase();
            if !k.is_empty() {
                required.insert(k);
            }
        }
        let total = required.len();
        if total == 0 {
            return Vec::new();
        }

        let mut scores: HashMap<usize, usize> = HashMap::new();
        for tex_key in &required {
            if let Some(txds) = self.tex_to_txds.get(tex_key) {
                for &txd_id in txds {
                    *scores.entry(txd_id).or_insert(0) += 1;
                }
            }
        }

        let mut out: Vec<TxdMatch> = scores
            .into_iter()
            .map(|(entry_id, matched)| TxdMatch {
                entry_id,
                matched,
                total,
            })
            .collect();

        out.sort_by(|a, b| b.matched.cmp(&a.matched).then_with(|| a.entry_id.cmp(&b.entry_id)));
        out.truncate(limit);
        out
    }

    /// Returns ranked DFF models that use textures contained in a given TXD entry.
    pub fn find_dffs_for_txd(
        &self,
        txd_entry: &CacheEntry,
        entries: &[CacheEntry],
        limit: usize,
    ) -> Vec<TxdMatch> {
        let mut provided = HashSet::new();
        for t in &txd_entry.texture_names {
            let k = t.trim().to_ascii_lowercase();
            if !k.is_empty() {
                provided.insert(k);
            }
        }
        if provided.is_empty() {
            return Vec::new();
        }

        let mut scores: HashMap<usize, usize> = HashMap::new();
        for tex_key in &provided {
            if let Some(dffs) = self.tex_to_dffs.get(tex_key) {
                for &dff_id in dffs {
                    *scores.entry(dff_id).or_insert(0) += 1;
                }
            }
        }

        let mut out: Vec<TxdMatch> = scores
            .into_iter()
            .filter_map(|(entry_id, matched)| {
                let dff = entries.get(entry_id)?;
                let total = dff.texture_names.len().max(matched);
                Some(TxdMatch {
                    entry_id,
                    matched,
                    total,
                })
            })
            .collect();

        out.sort_by(|a, b| {
            let ra = a.ratio();
            let rb = b.ratio();
            rb.partial_cmp(&ra)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| b.matched.cmp(&a.matched))
        });
        out.truncate(limit);
        out
    }

    /// Finds a TXD containing a specific texture name (lowercase).
    pub fn find_txd_for_texture(&self, tex_name: &str) -> Option<usize> {
        let key = tex_name.trim().to_ascii_lowercase();
        self.tex_to_txds
            .get(&key)
            .and_then(|v| v.first().copied())
    }
}

/// Scans a folder for .dff and .txd files (non-recursive first, plus optional recursive).
pub fn scan_cache_folder(dir: &Path, recursive: bool) -> Vec<CacheEntry> {
    let mut entries = Vec::new();
    let mut stack = vec![dir.to_path_buf()];

    while let Some(current) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&current) else {
            continue;
        };
        for item in rd.flatten() {
            let path = item.path();
            if path.is_dir() {
                if recursive {
                    stack.push(path);
                }
                continue;
            }
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            if FileKind::from_name(&name) == FileKind::Other {
                continue;
            }
            let stem = path
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            let size_bytes = item.metadata().map(|m| m.len()).unwrap_or(0);
            let source = Source::Disk(path.clone());
            entries.push(CacheEntry::new(name, stem, path, source, size_bytes));
        }
    }

    entries.sort_by(|a, b| a.name_lower.cmp(&b.name_lower));
    for (i, e) in entries.iter_mut().enumerate() {
        e.id = i;
    }
    entries
}

/// Lists an IMG archive in archive order, so an entry's id is its position there.
pub fn archive_entries(archive: &Archive) -> Vec<CacheEntry> {
    let base = archive.path.clone().unwrap_or_default();
    archive
        .entries
        .iter()
        .enumerate()
        .map(|(id, a)| {
            // The name is untrusted and ends up in export file names.
            let safe = safe_file_name(&a.name);
            let stem = safe.rsplit_once('.').map_or(safe.as_str(), |(s, _)| s);
            let mut entry = CacheEntry::new(
                a.name.clone(),
                stem.to_string(),
                base.join(&safe),
                a.source.clone(),
                a.size(),
            );
            entry.id = id;
            entry.archive_id = Some(a.id);
            entry
        })
        .collect()
}

pub fn index_entry(id: usize, source: &Source, kind: FileKind) -> IndexResult {
    let bytes = match source.read() {
        Ok(b) => b,
        Err(e) => {
            return IndexResult {
                id,
                parse_error: Some(format!("Read error: {}", e)),
                rw_version: 0,
                texture_names: Vec::new(),
                frame_names: Vec::new(),
                category: ModelCategory::Unknown,
                vertex_count: 0,
                triangle_count: 0,
                geometry_count: 0,
                texture_count: 0,
            };
        }
    };

    match kind {
        FileKind::Dff => match dff::read_dff_index_info(&bytes) {
            Ok(info) => {
                let category = classify_model(FileKind::Dff, &info.frame_names, &info.texture_names);
                IndexResult {
                    id,
                    parse_error: None,
                    rw_version: info.rw_version,
                    texture_names: info.texture_names,
                    frame_names: info.frame_names,
                    category,
                    vertex_count: info.vertex_count,
                    triangle_count: info.triangle_count,
                    geometry_count: info.geometry_count,
                    texture_count: 0,
                }
            }
            Err(e) => IndexResult {
                id,
                parse_error: Some(e.message),
                rw_version: 0,
                texture_names: Vec::new(),
                frame_names: Vec::new(),
                category: ModelCategory::Unknown,
                vertex_count: 0,
                triangle_count: 0,
                geometry_count: 0,
                texture_count: 0,
            },
        },
        FileKind::Txd => match txd::read_txd_texture_names(&bytes) {
            Ok(info) => IndexResult {
                id,
                parse_error: None,
                rw_version: info.rw_version,
                texture_names: info.texture_names,
                frame_names: Vec::new(),
                category: ModelCategory::Unknown,
                vertex_count: 0,
                triangle_count: 0,
                geometry_count: 0,
                texture_count: info.texture_count,
            },
            Err(e) => IndexResult {
                id,
                parse_error: Some(e.message),
                rw_version: 0,
                texture_names: Vec::new(),
                frame_names: Vec::new(),
                category: ModelCategory::Unknown,
                vertex_count: 0,
                triangle_count: 0,
                geometry_count: 0,
                texture_count: 0,
            },
        },
        FileKind::Other => IndexResult {
            id,
            parse_error: None,
            rw_version: 0,
            texture_names: Vec::new(),
            frame_names: Vec::new(),
            category: ModelCategory::Unknown,
            vertex_count: 0,
            triangle_count: 0,
            geometry_count: 0,
            texture_count: 0,
        },
    }
}

/// Automatically discovers SA-MP cache server folders under Documents\GTA San Andreas User Files\SAMP\cache.
pub fn detect_samp_cache_dirs() -> Vec<PathBuf> {
    let mut dirs_found = Vec::new();
    let Some(docs) = dirs::document_dir() else {
        return dirs_found;
    };
    let root = docs
        .join("GTA San Andreas User Files")
        .join("SAMP")
        .join("cache");
    if let Ok(rd) = std::fs::read_dir(&root) {
        for item in rd.flatten() {
            let p = item.path();
            if p.is_dir() {
                dirs_found.push(p);
            }
        }
    }
    dirs_found.sort();
    dirs_found
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.2} MB", b / MB)
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{} B", bytes)
    }
}
