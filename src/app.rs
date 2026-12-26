use crate::ai::{
    analyze_model_colors, probe_ollama_models, render_entry_thumbnail_rgb, score_entry_search,
    tag_thumbnail_with_ollama, AiCacheStore, AiRecord,
};
use crate::archive::{is_archive_path, safe_file_name, Archive, Source};
use crate::cache::{
    archive_entries, detect_samp_cache_dirs, format_bytes, index_entry, scan_cache_folder,
    CacheEntry, CacheIndex, FileKind, IndexResult, ModelCategory, TxdMatch,
};
use crate::config::AppConfig;
use crate::export::{export_dff_obj, export_txd_textures_png, reveal_in_explorer, save_rgba_png};
use crate::renderer::{GlScene, OrbitCamera, RenderMode, RenderSettings, BG_PRESETS};
use crate::game;
use crate::rw::dff::{parse_dff, DffModel};
use crate::vehicle;
use crate::rw::txd::{parse_txd, TxdArchive, TxdTexture};
use crate::rw::{format_rw_version, parse_chunk_tree, ChunkNode};
use egui::{
    Align, Color32, ColorImage, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Id,
    Key, Layout, RichText, ScrollArea, Sense, Stroke, TextureHandle, TextureOptions, Vec2,
};
use egui_phosphor::regular as ic;
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};

mod editor;
use editor::{Dialog, EditAction, Pending};
mod model_editor;
use model_editor::{EditSession, History};

// Modern neutral dark palette (Linear / Blender / Raycast inspired)
const BG_APP: Color32 = Color32::from_rgb(13, 15, 19);
const BG_PANEL: Color32 = Color32::from_rgb(19, 22, 28);
const BG_ELEVATED: Color32 = Color32::from_rgb(26, 30, 38);
const BG_HOVER: Color32 = Color32::from_rgb(33, 38, 48);
const BG_SELECTED: Color32 = Color32::from_rgb(34, 58, 92);
const BORDER: Color32 = Color32::from_rgb(38, 43, 53);
const ACCENT: Color32 = Color32::from_rgb(66, 148, 255);
const ACCENT_SOFT: Color32 = Color32::from_rgb(31, 66, 114);
const TEXT_PRIMARY: Color32 = Color32::from_rgb(232, 236, 243);
const TEXT_MUTED: Color32 = Color32::from_rgb(139, 149, 166);
const TEXT_DIM: Color32 = Color32::from_rgb(98, 108, 126);
const SUCCESS: Color32 = Color32::from_rgb(74, 204, 128);
const WARNING: Color32 = Color32::from_rgb(240, 186, 82);
const DANGER: Color32 = Color32::from_rgb(235, 96, 96);
const DFF_BG: Color32 = Color32::from_rgb(28, 56, 94);
const DFF_FG: Color32 = Color32::from_rgb(126, 190, 255);
const TXD_BG: Color32 = Color32::from_rgb(78, 52, 26);
const TXD_FG: Color32 = Color32::from_rgb(255, 194, 114);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FilterMode {
    All,
    Dff,
    Txd,
    /// Other file types; only offered while an archive is open
    Other,
    Favorites,
    Errors,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SortMode {
    Name,
    Size,
    Triangles,
    Kind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InspectorTab {
    General,
    Textures,
    Edit,
    ChunkTree,
    Warnings,
}

fn default_rot_for_category(cat: ModelCategory) -> [f32; 3] {
    match cat {
        ModelCategory::Skin => [0.0, 0.0, 90.0],
        _ => [0.0, 0.0, 0.0],
    }
}

enum LoadResult {
    Dff {
        entry_id: usize,
        model: Box<Result<DffModel, String>>,
        textures: HashMap<String, TxdTexture>,
        loaded_txd_ids: Vec<usize>,
        matched_tex_count: usize,
        chunk_tree: Vec<ChunkNode>,
    },
    Txd {
        entry_id: usize,
        archive: Result<TxdArchive, String>,
        chunk_tree: Vec<ChunkNode>,
    },
}

struct LoadedDffState {
    entry_id: usize,
    model: DffModel,
    textures: HashMap<String, TxdTexture>,
    loaded_txd_ids: Vec<usize>,
    chunk_tree: Vec<ChunkNode>,
}

struct LoadedTxdState {
    entry_id: usize,
    archive: TxdArchive,
    tex_handles: Vec<Option<TextureHandle>>,
    selected_tex_idx: Option<usize>,
    tex_zoom: f32,
    tex_pan: Vec2,
    chunk_tree: Vec<ChunkNode>,
}

pub struct SampCacheApp {
    config: AppConfig,
    /// The open folder or .img file; `None` for an archive that was never saved
    location: Option<PathBuf>,
    /// GTA San Andreas folder the shared vehicle textures come from
    game_dir: Option<PathBuf>,
    detected_cache_dirs: Vec<PathBuf>,
    entries: Vec<CacheEntry>,
    cache_index: CacheIndex,
    filtered_ids: Vec<usize>,

    // Filtering & sorting
    search_query: String,
    search_in_textures: bool,
    filter_mode: FilterMode,
    category_filter: Option<ModelCategory>,
    sort_mode: SortMode,
    sort_asc: bool,
    focus_search_next: bool,

    // Selection & preview
    selected_id: Option<usize>,
    pending_load: Option<(usize, f64)>,
    loaded_dff: Option<LoadedDffState>,
    loaded_txd: Option<LoadedTxdState>,
    load_error: Option<String>,
    loading_entry_id: Option<usize>,
    load_rx: Option<Receiver<LoadResult>>,
    manual_txd_override: Option<PathBuf>,

    // Background indexing
    index_rx: Option<Receiver<Vec<IndexResult>>>,
    indexed_count: usize,
    indexing_active: bool,
    index_quiet: bool,
    index_cancel: Arc<std::sync::atomic::AtomicBool>,

    // Local AI indexing & tagging
    ai_store: AiCacheStore,
    ai_modal_open: bool,
    ai_endpoint: String,
    ai_ollama_models: Vec<String>,
    ai_selected_model: String,
    ai_ollama_status: String,
    ai_use_ollama: bool,
    ai_new_tag: String,
    ai_running: bool,
    ai_done: usize,
    ai_total: usize,
    ai_rx: Option<Receiver<(String, AiRecord)>>,
    ai_cancel: Arc<std::sync::atomic::AtomicBool>,

    // 3D viewport
    gl_scene: Arc<Mutex<GlScene>>,
    camera: OrbitCamera,
    render_mode: RenderMode,
    model_rot_deg: [f32; 3],
    pending_screenshot: Option<PathBuf>,
    last_frame_time: f64,

    // UI state
    inspector_open: bool,
    inspector_tab: InspectorTab,
    show_help_modal: bool,
    status_message: String,
    status_is_error: bool,
    list_needs_refresh: bool,
    scroll_to_selected: Option<isize>,
    sidebar_scroll_y: f32,
    sidebar_view_h: f32,
    cached_txd_candidates: Vec<TxdMatch>,
    cached_dff_users: Vec<TxdMatch>,

    // IMG archive editing (see `editor`)
    archive: Option<Archive>,
    /// `archive_id`s the edit actions apply to
    marked: HashSet<u64>,
    mark_anchor: Option<u64>,
    archive_note: String,
    dialog: Option<Dialog>,
    allow_close: bool,

    // Model editing (see `model_editor`)
    edit: Option<EditSession>,
    /// `archive_id` of a model that cannot be edited, so it is not tried again every frame
    edit_refused: Option<u64>,
    edit_history: HashMap<u64, History>,
}

impl SampCacheApp {
    pub fn new(cc: &eframe::CreationContext<'_>, initial_path: Option<PathBuf>) -> Self {
        let mut app = Self::build(&cc.egui_ctx, AppConfig::load());
        let usable = |p: &PathBuf| p.is_dir() || (p.is_file() && is_archive_path(p));
        let start = initial_path
            .filter(usable)
            .or_else(|| app.config.last_folder.as_ref().map(PathBuf::from).filter(usable))
            .or_else(|| app.detected_cache_dirs.first().cloned());
        if let Some(path) = start {
            app.open_location(path);
        }
        app
    }

    fn build(ctx: &egui::Context, config: AppConfig) -> Self {
        install_fonts(ctx);
        apply_studio_theme(ctx);
        let detected_cache_dirs = detect_samp_cache_dirs();

        let camera = OrbitCamera {
            fov_degrees: config.fov_degrees,
            ..Default::default()
        };

        let render_mode = match (config.show_wireframe, config.show_textures) {
            (true, true) => RenderMode::TexturedWire,
            (true, false) => RenderMode::Wireframe,
            (false, true) => RenderMode::Textured,
            (false, false) => RenderMode::Solid,
        };

        Self {
            config,
            location: None,
            game_dir: None,
            detected_cache_dirs,
            entries: Vec::new(),
            cache_index: CacheIndex::default(),
            filtered_ids: Vec::new(),
            search_query: String::new(),
            search_in_textures: true,
            filter_mode: FilterMode::All,
            category_filter: None,
            sort_mode: SortMode::Name,
            sort_asc: true,
            focus_search_next: false,
            selected_id: None,
            pending_load: None,
            loaded_dff: None,
            loaded_txd: None,
            load_error: None,
            loading_entry_id: None,
            load_rx: None,
            manual_txd_override: None,
            index_rx: None,
            indexed_count: 0,
            indexing_active: false,
            index_quiet: false,
            index_cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            ai_store: AiCacheStore::default(),
            ai_modal_open: false,
            ai_endpoint: "http://127.0.0.1:11434".to_string(),
            ai_ollama_models: Vec::new(),
            ai_selected_model: String::new(),
            ai_ollama_status: "Kontrol edilmedi".to_string(),
            ai_use_ollama: false,
            ai_new_tag: String::new(),
            ai_running: false,
            ai_done: 0,
            ai_total: 0,
            ai_rx: None,
            ai_cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            gl_scene: Arc::new(Mutex::new(GlScene::default())),
            camera,
            render_mode,
            model_rot_deg: [0.0, 0.0, 90.0],
            pending_screenshot: None,
            last_frame_time: 0.0,
            inspector_open: true,
            inspector_tab: InspectorTab::General,
            show_help_modal: false,
            status_message: "Bir cache klasörü ya da IMG arşivi açarak başlayın.".to_string(),
            status_is_error: false,
            list_needs_refresh: false,
            scroll_to_selected: None,
            sidebar_scroll_y: 0.0,
            sidebar_view_h: 500.0,
            cached_txd_candidates: Vec::new(),
            cached_dff_users: Vec::new(),
            archive: None,
            marked: HashSet::new(),
            mark_anchor: None,
            archive_note: String::new(),
            dialog: None,
            allow_close: false,
            edit: None,
            edit_refused: None,
            edit_history: HashMap::new(),
        }
    }

    /// Folder to start file dialogs in.
    fn location_dir(&self) -> Option<&Path> {
        let loc = self.location.as_deref()?;
        if self.archive.is_some() {
            loc.parent()
        } else {
            Some(loc)
        }
    }

    fn find_game(&mut self) {
        let picked = self.config.game_dir.as_deref().map(Path::new);
        self.game_dir = game::find_game_dir(picked, self.location.as_deref());
    }

    fn pick_game_dir(&mut self) {
        let mut dialog = rfd::FileDialog::new().set_title("GTA San Andreas klasörünü seç");
        if let Some(cur) = &self.game_dir {
            dialog = dialog.set_directory(cur);
        }
        let Some(dir) = dialog.pick_folder() else {
            return;
        };
        if !game::is_game_dir(&dir) {
            self.set_status(
                "Bu klasörde models\\generic\\vehicle.txd yok; GTA San Andreas klasörünü seç.",
                true,
            );
            return;
        }
        self.config.game_dir = Some(dir.to_string_lossy().into_owned());
        self.config.save();
        self.find_game();
        if let Some(id) = self.selected_id {
            self.select_entry(id);
        }
    }

    fn set_status(&mut self, msg: impl Into<String>, is_error: bool) {
        self.status_message = msg.into();
        self.status_is_error = is_error;
    }

    fn open_folder_dialog(&mut self, ctx: &egui::Context) {
        let mut dialog = rfd::FileDialog::new().set_title("SA-MP Cache Klasörü Seç");
        if let Some(cur) = self.location_dir() {
            dialog = dialog.set_directory(cur);
        } else if let Some(first) = self.detected_cache_dirs.first() {
            if let Some(parent) = first.parent() {
                dialog = dialog.set_directory(parent);
            }
        }
        if let Some(folder) = dialog.pick_folder() {
            self.request(Pending::Open(folder), ctx);
        }
    }

    /// Opens a cache folder or an IMG archive. If the archive is unreadable, what is open stays.
    fn open_location(&mut self, path: PathBuf) {
        if path.is_dir() {
            let entries = scan_cache_folder(&path, self.config.recursive_scan);
            self.install(Some(path), None, entries);
            return;
        }
        match Archive::open(&path) {
            Ok(archive) => {
                let entries = archive_entries(&archive);
                self.install(Some(path), Some(archive), entries);
            }
            Err(e) => self.dialog = Some(Dialog::Error(format!("{}\n{e}", path.display()))),
        }
    }

    fn clear_preview(&mut self) {
        self.selected_id = None;
        self.pending_load = None;
        self.load_rx = None;
        self.loaded_dff = None;
        self.loaded_txd = None;
        self.load_error = None;
        self.loading_entry_id = None;
        self.manual_txd_override = None;
        self.cached_txd_candidates.clear();
        self.cached_dff_users.clear();
        if let Ok(mut scene) = self.gl_scene.lock() {
            scene.queue_clear();
        }
    }

    /// Replaces everything that is open with a new folder or archive.
    fn install(
        &mut self,
        location: Option<PathBuf>,
        archive: Option<Archive>,
        entries: Vec<CacheEntry>,
    ) {
        let dff_count = entries.iter().filter(|e| e.kind == FileKind::Dff).count();
        let txd_count = entries.iter().filter(|e| e.kind == FileKind::Txd).count();
        let total = entries.len();

        self.ai_store = AiCacheStore::default();
        if let Some(path) = &location {
            self.config.push_recent(&path.to_string_lossy());
            self.ai_store = AiCacheStore::load(path);
        }
        let is_archive = archive.is_some();
        self.location = location;
        self.find_game();
        self.archive = archive;
        self.marked.clear();
        self.mark_anchor = None;
        self.archive_note.clear();
        self.edit = None;
        self.edit_refused = None;
        self.edit_history.clear();
        if !is_archive && self.filter_mode == FilterMode::Other {
            self.filter_mode = FilterMode::All;
        }
        self.ai_cancel
            .store(true, std::sync::atomic::Ordering::Relaxed);
        self.ai_cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.ai_running = false;
        self.ai_rx = None;
        self.entries = entries;
        self.cache_index.clear();
        self.clear_preview();

        self.refresh_filter();
        self.set_status(
            format!(
                "{} dosya ({} DFF, {} TXD) — Arka planda indeksleniyor...",
                total, dff_count, txd_count
            ),
            false,
        );

        self.start_indexing(false);
        if total > 0 {
            // In list order, so the selection is visible at the top.
            let first_dff = self
                .filtered_ids
                .iter()
                .find(|&&i| self.entries[i].kind == FileKind::Dff);
            if let Some(&id) = first_dff.or(self.filtered_ids.first()) {
                self.focus_entry(id);
            }
        } else if is_archive {
            self.set_status("Arşiv boş.", false);
        } else {
            self.set_status("Bu klasörde .dff veya .txd dosyası bulunamadı.", true);
        }
    }

    /// Indexes the entries that are not indexed yet, replacing any run in progress.
    /// `quiet` keeps the final summary out of the status bar.
    fn start_indexing(&mut self, quiet: bool) {
        self.index_cancel
            .store(true, std::sync::atomic::Ordering::Relaxed);
        self.index_cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.index_rx = None;
        self.index_quiet = quiet;

        let mut jobs: Vec<(usize, Source, FileKind)> = self
            .entries
            .iter()
            .filter(|e| !e.indexed)
            .map(|e| (e.id, e.source.clone(), e.kind))
            .collect();
        self.indexed_count = self.entries.len() - jobs.len();
        self.indexing_active = !jobs.is_empty();
        if jobs.is_empty() {
            return;
        }
        // TXDs first, so models find their textures as soon as they are indexed.
        jobs.sort_by_key(|j| j.2 != FileKind::Txd);

        let (tx, rx) = channel();
        let cancel = Arc::clone(&self.index_cancel);
        self.index_rx = Some(rx);
        std::thread::spawn(move || {
            for chunk in jobs.chunks(96) {
                if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                let results: Vec<IndexResult> = chunk
                    .par_iter()
                    .map(|(id, source, kind)| index_entry(*id, source, *kind))
                    .collect();
                if tx.send(results).is_err() {
                    break;
                }
            }
        });
    }

    fn refresh_filter(&mut self) {
        let q = self.search_query.trim().to_lowercase();
        let favs = &self.config.favorites;
        let cat_filter = self.category_filter;

        let mut scored: Vec<(usize, u32)> = self
            .entries
            .iter()
            .filter(|e| match self.filter_mode {
                FilterMode::All => true,
                FilterMode::Dff => e.kind == FileKind::Dff,
                FilterMode::Txd => e.kind == FileKind::Txd,
                FilterMode::Other => e.kind == FileKind::Other,
                FilterMode::Favorites => favs.contains(&e.name),
                FilterMode::Errors => e.parse_error.is_some(),
            })
            .filter(|e| match cat_filter {
                Some(cat) => e.category == cat,
                None => true,
            })
            .filter_map(|e| {
                let ai_rec = self.ai_store.records.get(&e.name);
                let score = score_entry_search(e, &q, self.search_in_textures, ai_rec);
                if score > 0 {
                    Some((e.id, score))
                } else {
                    None
                }
            })
            .collect();

        let entries = &self.entries;
        let asc = self.sort_asc;
        scored.sort_by(|&(a, sa), &(b, sb)| {
            // When searching, rank by relevance score first!
            if !q.is_empty() && sa != sb {
                return sb.cmp(&sa);
            }
            let ea = &entries[a];
            let eb = &entries[b];
            let ord = match self.sort_mode {
                SortMode::Name => ea.name_lower.cmp(&eb.name_lower),
                SortMode::Size => ea.size_bytes.cmp(&eb.size_bytes),
                SortMode::Triangles => ea
                    .triangle_count
                    .cmp(&eb.triangle_count)
                    .then_with(|| ea.texture_count.cmp(&eb.texture_count)),
                SortMode::Kind => (ea.kind as u8)
                    .cmp(&(eb.kind as u8))
                    .then_with(|| ea.name_lower.cmp(&eb.name_lower)),
            };
            if asc {
                ord
            } else {
                ord.reverse()
            }
        });

        self.filtered_ids = scored.into_iter().map(|(id, _)| id).collect();
        self.list_needs_refresh = false;
        // Hidden entries must not come back marked once the search is cleared.
        self.marked = self.targets().into_iter().collect();
    }

    fn start_ai_indexing(&mut self) {
        if self.ai_running {
            return;
        }
        let use_ollama = self.ai_use_ollama && !self.ai_selected_model.is_empty();
        let endpoint = self.ai_endpoint.clone();
        let model_name = self.ai_selected_model.clone();

        // Build job list for DFF entries that aren't already fully analyzed for the selected mode
        let mut jobs = Vec::new();
        for e in &self.entries {
            if e.kind != FileKind::Dff {
                continue;
            }
            let existing = self.ai_store.records.get(&e.name);
            let skip = match existing {
                Some(r) if use_ollama => r.from_vlm,
                Some(r) => !r.colors.is_empty(),
                None => false,
            };
            if skip {
                continue;
            }
            let txds: Vec<Source> = self
                .cache_index
                .find_txds_for_dff(e, 4)
                .into_iter()
                .filter_map(|m| self.entries.get(m.entry_id).map(|te| te.source.clone()))
                .collect();
            jobs.push((
                e.name.clone(),
                e.source.clone(),
                txds,
                e.texture_names.clone(),
                e.category,
                existing.cloned().unwrap_or_default(),
            ));
        }

        if jobs.is_empty() {
            self.set_status("Tüm DFF modelleri zaten AI indekslenmiş.", false);
            return;
        }

        self.ai_total = jobs.len();
        self.ai_done = 0;
        self.ai_running = true;
        self.ai_cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let cancel = Arc::clone(&self.ai_cancel);
        let (tx, rx) = channel();
        self.ai_rx = Some(rx);
        self.set_status(
            format!(
                "AI indeksleme başladı ({} model, mod: {})...",
                self.ai_total,
                if use_ollama {
                    model_name.as_str()
                } else {
                    "Hızlı Renk/Kategori"
                }
            ),
            false,
        );

        std::thread::spawn(move || {
            let thumb_size = if use_ollama { 256 } else { 72 };
            if use_ollama {
                for (name, source, txds, tex_names, category, mut rec) in jobs {
                    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                        break;
                    }
                    if let Ok(rgb) = render_entry_thumbnail_rgb(&source, &txds, thumb_size) {
                        rec.colors = analyze_model_colors(&rgb);
                        if let Ok((tags, caption)) = tag_thumbnail_with_ollama(
                            &endpoint,
                            &model_name,
                            &rgb,
                            thumb_size as u32,
                            &tex_names,
                            category,
                        ) {
                            for t in tags {
                                if !rec.tags.contains(&t) {
                                    rec.tags.push(t);
                                }
                            }
                            if !caption.is_empty() {
                                rec.caption = caption;
                            }
                            rec.from_vlm = true;
                        }
                    }
                    if tx.send((name, rec)).is_err() {
                        break;
                    }
                }
            } else {
                // Fast pure-Rust color/thumbnail mode runs in parallel across all CPU cores
                jobs.into_par_iter()
                    .for_each(|(name, source, txds, _tex_names, _category, mut rec)| {
                        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                            return;
                        }
                        if let Ok(rgb) = render_entry_thumbnail_rgb(&source, &txds, thumb_size) {
                            rec.colors = analyze_model_colors(&rgb);
                        }
                        let _ = tx.send((name, rec));
                    });
            }
        });
    }

    fn select_entry(&mut self, entry_id: usize) {
        if entry_id >= self.entries.len() {
            return;
        }
        self.selected_id = Some(entry_id);
        self.pending_load = None;
        self.load_error = None;
        self.loading_entry_id = Some(entry_id);
        self.manual_txd_override = None;
        self.model_rot_deg = default_rot_for_category(self.entries[entry_id].category);
        self.refresh_relations(entry_id);

        let entry = self.entries[entry_id].clone();
        if entry.kind == FileKind::Other {
            self.clear_preview();
            self.selected_id = Some(entry_id);
            return;
        }
        let auto_match = self.config.auto_match_txd;

        let mut candidate_txds: Vec<(usize, Source)> = Vec::new();
        let mut own_txd: Option<(usize, Source)> = None;
        if entry.kind == FileKind::Dff && auto_match {
            if let Some(same_stem) = self
                .entries
                .iter()
                .find(|e| e.kind == FileKind::Txd && e.stem.eq_ignore_ascii_case(&entry.stem))
            {
                own_txd = Some((same_stem.id, same_stem.source.clone()));
            }
            for m in self.cache_index.find_txds_for_dff(&entry, 6) {
                if own_txd.as_ref().map(|(id, _)| *id) != Some(m.entry_id) {
                    if let Some(te) = self.entries.get(m.entry_id) {
                        candidate_txds.push((te.id, te.source.clone()));
                    }
                }
            }
        }

        let tex_lookup: HashMap<String, (usize, Source)> =
            if entry.kind == FileKind::Dff && auto_match {
                let mut map = HashMap::new();
                for tname in &entry.texture_names {
                    if let Some(txd_id) = self.cache_index.find_txd_for_texture(tname) {
                        if let Some(te) = self.entries.get(txd_id) {
                            map.insert(tname.to_ascii_lowercase(), (te.id, te.source.clone()));
                        }
                    }
                }
                map
            } else {
                HashMap::new()
            };

        let game_dir = self.game_dir.clone().filter(|_| auto_match);
        let (tx, rx) = channel();
        self.load_rx = Some(rx);

        std::thread::spawn(move || {
            let bytes = match entry.source.read() {
                Ok(b) => b,
                Err(e) => {
                    let res = match entry.kind {
                        FileKind::Dff => LoadResult::Dff {
                            entry_id,
                            model: Box::new(Err(format!("Dosya okunamadı: {}", e))),
                            textures: HashMap::new(),
                            loaded_txd_ids: Vec::new(),
                            matched_tex_count: 0,
                            chunk_tree: Vec::new(),
                        },
                        FileKind::Txd | FileKind::Other => LoadResult::Txd {
                            entry_id,
                            archive: Err(format!("Dosya okunamadı: {}", e)),
                            chunk_tree: Vec::new(),
                        },
                    };
                    let _ = tx.send(res);
                    return;
                }
            };

            let chunk_tree = parse_chunk_tree(&bytes, 6, 300);

            match entry.kind {
                FileKind::Dff => {
                    let model_res = parse_dff(&bytes).map_err(|e| e.message);
                    let mut textures = HashMap::<String, TxdTexture>::new();
                    let mut loaded_txd_ids = Vec::new();
                    let mut matched_tex_count = 0usize;

                    if let Ok(ref model) = model_res {
                        let required: HashSet<String> = model
                            .texture_names
                            .iter()
                            .map(|t| t.to_ascii_lowercase())
                            .collect();

                        let mut tried = HashSet::<usize>::new();
                        // Same order as the game: the model's own TXD, then the shared
                        // textures (None). Other TXDs are only a guess.
                        let order = own_txd
                            .into_iter()
                            .map(Some)
                            .chain([None])
                            .chain(candidate_txds.into_iter().map(Some));
                        for step in order {
                            if required.iter().all(|k| textures.contains_key(k)) {
                                break;
                            }
                            let Some((tid, source)) = step else {
                                if let Some(dir) = &game_dir {
                                    let shared = game::shared_textures(dir);
                                    for key in &required {
                                        if let (false, Some(tex)) =
                                            (textures.contains_key(key), shared.get(key))
                                        {
                                            textures.insert(key.clone(), tex.clone());
                                        }
                                    }
                                }
                                continue;
                            };
                            if !tried.insert(tid) {
                                continue;
                            }
                            if let Ok(tbytes) = source.read() {
                                if let Ok(archive) = parse_txd(&tbytes) {
                                    let mut used_any = false;
                                    for tex in archive.textures {
                                        let key = tex.name.to_ascii_lowercase();
                                        if required.contains(&key) && !textures.contains_key(&key) {
                                            textures.insert(key, tex);
                                            used_any = true;
                                        }
                                    }
                                    if used_any {
                                        loaded_txd_ids.push(tid);
                                    }
                                }
                            }
                        }

                        for req_key in &required {
                            if textures.contains_key(req_key) {
                                continue;
                            }
                            if let Some((tid, source)) = tex_lookup.get(req_key) {
                                if tried.insert(*tid) {
                                    if let Ok(tbytes) = source.read() {
                                        if let Ok(archive) = parse_txd(&tbytes) {
                                            for tex in archive.textures {
                                                let k = tex.name.to_ascii_lowercase();
                                                if required.contains(&k)
                                                    && !textures.contains_key(&k)
                                                {
                                                    textures.insert(k, tex);
                                                    if !loaded_txd_ids.contains(tid) {
                                                        loaded_txd_ids.push(*tid);
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        matched_tex_count =
                            required.iter().filter(|k| textures.contains_key(*k)).count();
                    }

                    let _ = tx.send(LoadResult::Dff {
                        entry_id,
                        model: Box::new(model_res),
                        textures,
                        loaded_txd_ids,
                        matched_tex_count,
                        chunk_tree,
                    });
                }
                FileKind::Txd | FileKind::Other => {
                    let archive_res = parse_txd(&bytes).map_err(|e| e.message);
                    let _ = tx.send(LoadResult::Txd {
                        entry_id,
                        archive: archive_res,
                        chunk_tree,
                    });
                }
            }
        });
    }

    /// `txd_id` is the list entry the TXD comes from; `None` for a file picked by hand.
    fn reload_dff_with_txd(&mut self, txd_path: PathBuf, source: Source, txd_id: Option<usize>) {
        let Some(ref dff_state) = self.loaded_dff else {
            return;
        };
        let entry_id = dff_state.entry_id;
        let model = dff_state.model.clone();
        let chunk_tree = dff_state.chunk_tree.clone();
        let mut textures = dff_state.textures.clone();
        let mut loaded_txd_ids = dff_state.loaded_txd_ids.clone();

        match source.read() {
            Ok(bytes) => match parse_txd(&bytes) {
                Ok(archive) => {
                    let mut count = 0usize;
                    for tex in archive.textures {
                        let key = tex.name.to_ascii_lowercase();
                        textures.insert(key, tex);
                        count += 1;
                    }
                    if let Some(id) = txd_id {
                        if !loaded_txd_ids.contains(&id) {
                            loaded_txd_ids.insert(0, id);
                        }
                    } else {
                        self.manual_txd_override = Some(txd_path.clone());
                    }
                    let matched = model
                        .texture_names
                        .iter()
                        .filter(|n| textures.contains_key(&n.to_ascii_lowercase()))
                        .count();
                    let req = model.texture_names.len();
                    if let Ok(mut scene) = self.gl_scene.lock() {
                        scene.queue_model(model.clone(), textures.clone());
                    }
                    self.loaded_dff = Some(LoadedDffState {
                        entry_id,
                        model,
                        textures,
                        loaded_txd_ids,
                        chunk_tree,
                    });
                    self.set_status(
                        format!(
                            "TXD yüklendi ({} doku, {}/{} eşleşti): {}",
                            count,
                            matched,
                            req,
                            txd_path
                                .file_name()
                                .map(|n| n.to_string_lossy().to_string())
                                .unwrap_or_default()
                        ),
                        false,
                    );
                }
                Err(e) => self.set_status(format!("TXD okunamadı: {}", e), true),
            },
            Err(e) => self.set_status(format!("TXD dosyası açılamadı: {}", e), true),
        }
    }

    fn refresh_relations(&mut self, entry_id: usize) {
        let Some(entry) = self.entries.get(entry_id) else {
            self.cached_txd_candidates.clear();
            self.cached_dff_users.clear();
            return;
        };
        match entry.kind {
            FileKind::Dff => {
                self.cached_txd_candidates = self.cache_index.find_txds_for_dff(entry, 16);
                self.cached_dff_users.clear();
            }
            FileKind::Txd => {
                self.cached_dff_users =
                    self.cache_index.find_dffs_for_txd(entry, &self.entries, 24);
                self.cached_txd_candidates.clear();
            }
            FileKind::Other => {
                self.cached_txd_candidates.clear();
                self.cached_dff_users.clear();
            }
        }
    }

    /// A model opened before indexing finished may have found none of its TXDs.
    fn retry_missing_textures(&mut self, id: usize) {
        let Some(dff) = self.loaded_dff.as_ref().filter(|d| d.entry_id == id) else {
            return;
        };
        let missing = dff
            .model
            .texture_names
            .iter()
            .any(|n| {
                !dff.textures.contains_key(&n.to_ascii_lowercase())
                    && self.cache_index.find_txd_for_texture(n).is_some()
            });
        if missing && self.config.auto_match_txd && self.manual_txd_override.is_none() {
            self.select_entry(id);
        }
    }

    fn poll_background_tasks(&mut self, ctx: &egui::Context) {
        let mut received_any = false;
        let mut finished_indexing = false;
        if let Some(ref rx) = self.index_rx {
            for _ in 0..8 {
                match rx.try_recv() {
                    Ok(batch) => {
                        received_any = true;
                        for res in batch {
                            self.indexed_count += 1;
                            if let Some(entry) = self.entries.get_mut(res.id) {
                                entry.set_index(res);
                                self.cache_index.insert_entry(entry);
                            }
                        }
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        finished_indexing = true;
                        break;
                    }
                }
            }
        }

        if finished_indexing {
            self.indexing_active = false;
            self.index_rx = None;
            let err_count = self
                .entries
                .iter()
                .filter(|e| e.parse_error.is_some())
                .count();
            if !self.index_quiet {
                self.set_status(
                    format!(
                        "İndeksleme hazır: {} dosya ({} hatalı).",
                        self.entries.len(),
                        err_count
                    ),
                    false,
                );
            }
            if let Some(id) = self.selected_id {
                self.refresh_relations(id);
                self.retry_missing_textures(id);
            }
            self.list_needs_refresh = true;
        } else if received_any {
            if let Some(id) = self.selected_id {
                self.refresh_relations(id);
            }
            self.list_needs_refresh = true;
            ctx.request_repaint();
        }

        if self.list_needs_refresh {
            self.refresh_filter();
        }

        if let Some(ref rx) = self.load_rx {
            if let Ok(result) = rx.try_recv() {
                self.load_rx = None;
                match result {
                    LoadResult::Dff {
                        entry_id,
                        model,
                        textures,
                        loaded_txd_ids,
                        matched_tex_count,
                        chunk_tree,
                    } => {
                        if self.selected_id != Some(entry_id) {
                            return;
                        }
                        self.loading_entry_id = None;
                        self.loaded_txd = None;
                        match *model {
                            Ok(m) => {
                                self.camera.frame_bounds(m.bbox_min, m.bbox_max);
                                if let Some(entry) = self.entries.get_mut(entry_id) {
                                    entry.vertex_count = m.total_vertices;
                                    entry.triangle_count = m.total_triangles;
                                    entry.geometry_count = m.geometries.len();
                                    entry.matched_tex_count = matched_tex_count;
                                    entry.best_txd_id = loaded_txd_ids.first().copied();
                                    if entry.texture_names.is_empty() {
                                        entry.texture_names = m.texture_names.clone();
                                    }
                                }
                                if let Ok(mut scene) = self.gl_scene.lock() {
                                    scene.queue_model(m.clone(), textures.clone());
                                }
                                let req_cnt = m.texture_names.len();
                                self.loaded_dff = Some(LoadedDffState {
                                    entry_id,
                                    model: m,
                                    textures,
                                    loaded_txd_ids,
                                    chunk_tree,
                                });
                                self.load_error = None;
                                if req_cnt > 0 {
                                    self.set_status(
                                        format!(
                                            "Model yüklendi — Doku eşleşmesi: {}/{}",
                                            matched_tex_count, req_cnt
                                        ),
                                        false,
                                    );
                                }
                            }
                            Err(e) => {
                                self.loaded_dff = None;
                                self.load_error = Some(e.clone());
                                if let Ok(mut scene) = self.gl_scene.lock() {
                                    scene.queue_clear();
                                }
                                self.set_status(format!("DFF hatası: {}", e), true);
                            }
                        }
                    }
                    LoadResult::Txd {
                        entry_id,
                        archive,
                        chunk_tree,
                    } => {
                        if self.selected_id != Some(entry_id) {
                            return;
                        }
                        self.loading_entry_id = None;
                        self.loaded_dff = None;
                        if let Ok(mut scene) = self.gl_scene.lock() {
                            scene.queue_clear();
                        }
                        match archive {
                            Ok(arch) => {
                                let tex_count = arch.textures.len();
                                let handles: Vec<Option<TextureHandle>> = arch
                                    .textures
                                    .iter()
                                    .enumerate()
                                    .map(|(idx, t)| {
                                        let expected = (t.width as usize) * (t.height as usize) * 4;
                                        if t.rgba.len() >= expected && t.width > 0 && t.height > 0 {
                                            let img = ColorImage::from_rgba_unmultiplied(
                                                [t.width as usize, t.height as usize],
                                                &t.rgba[..expected],
                                            );
                                            Some(ctx.load_texture(
                                                format!("txd_{}_{}", entry_id, idx),
                                                img,
                                                TextureOptions::LINEAR,
                                            ))
                                        } else {
                                            None
                                        }
                                    })
                                    .collect();
                                self.loaded_txd = Some(LoadedTxdState {
                                    entry_id,
                                    archive: arch,
                                    tex_handles: handles,
                                    selected_tex_idx: if tex_count > 0 { Some(0) } else { None },
                                    tex_zoom: 1.0,
                                    tex_pan: Vec2::ZERO,
                                    chunk_tree,
                                });
                                self.load_error = None;
                                self.set_status(
                                    format!("TXD yüklendi — {} doku bulundu.", tex_count),
                                    false,
                                );
                            }
                            Err(e) => {
                                self.loaded_txd = None;
                                self.load_error = Some(e.clone());
                                self.set_status(format!("TXD hatası: {}", e), true);
                            }
                        }
                    }
                }
                ctx.request_repaint();
            }
        }

        let screenshot_status = self
            .gl_scene
            .lock()
            .ok()
            .and_then(|mut s| s.last_screenshot_status.take());
        if let Some(status) = screenshot_status {
            match status {
                Ok(msg) => self.set_status(msg, false),
                Err(err) => self.set_status(format!("Ekran görüntüsü hatası: {}", err), true),
            }
        }

        let gl_err = self.gl_scene.lock().ok().and_then(|s| s.gl_error.clone());
        if let Some(err) = gl_err {
            if !self.status_is_error {
                self.set_status(format!("OpenGL hatası: {}", err), true);
            }
        }

        // Poll debounced arrow-key selection load (70 ms delay avoids thrashing disk on rapid scroll)
        if let Some((pid, ready_at)) = self.pending_load {
            let now = ctx.input(|i| i.time);
            if now >= ready_at {
                self.pending_load = None;
                self.select_entry(pid);
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(25));
            }
        }

        // Poll AI indexing results
        let mut ai_finished = false;
        let mut ai_got_any = false;
        if let Some(ref rx) = self.ai_rx {
            for _ in 0..16 {
                match rx.try_recv() {
                    Ok((name, rec)) => {
                        self.ai_done += 1;
                        self.ai_store.records.insert(name, rec);
                        ai_got_any = true;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        ai_finished = true;
                        break;
                    }
                }
            }
        }
        if ai_got_any {
            if !self.search_query.is_empty() {
                self.list_needs_refresh = true;
            }
            if self.ai_done % 25 == 0 {
                if let Some(ref folder) = self.location {
                    self.ai_store.save(folder);
                }
            }
            ctx.request_repaint();
        }
        if ai_finished {
            self.ai_running = false;
            self.ai_rx = None;
            if let Some(ref folder) = self.location {
                self.ai_store.save(folder);
            }
            self.set_status(
                format!("AI indeksleme tamamlandı ({} model analiz edildi).", self.ai_done),
                false,
            );
            self.list_needs_refresh = true;
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if self.dialog.is_some() {
            return;
        }
        let typing = ctx.wants_keyboard_input();
        let (ctrl, shift) = ctx.input(|i| (i.modifiers.command, i.modifiers.shift));
        let pressed = |key| ctx.input(|i| i.key_pressed(key));

        // Ctrl combinations never fall through to the single-key view shortcuts.
        if ctrl {
            if pressed(Key::O) && shift {
                self.open_archive_dialog(ctx);
            } else if pressed(Key::O) {
                self.open_folder_dialog(ctx);
            } else if pressed(Key::F) {
                self.focus_search_next = true;
            } else if pressed(Key::S) {
                self.run_edit(if shift { EditAction::SaveAs } else { EditAction::Save });
            } else if pressed(Key::A) && !typing {
                self.mark_all_visible();
            } else if self.editing_model() && !typing {
                if pressed(Key::Y) || (pressed(Key::Z) && shift) {
                    self.redo_edit();
                } else if pressed(Key::Z) {
                    self.undo_edit();
                }
            }
            return;
        }
        if typing {
            return;
        }
        if pressed(Key::F2) {
            self.run_edit(EditAction::Rename);
            return;
        }
        // While a model is edited, Delete is about its parts and never removes the whole file
        if self.editing_model() {
            if pressed(Key::Delete) {
                if self.part_selected() {
                    self.remove_selected_part();
                }
                return;
            }
            if pressed(Key::Escape) {
                self.escape_edit();
            }
        }
        if pressed(Key::Delete) {
            self.run_edit(EditAction::Delete);
            return;
        }

        if ctx.input(|i| i.key_pressed(Key::ArrowDown) || i.key_pressed(Key::J)) {
            self.step_selection(1, ctx.input(|i| i.time));
        }
        if ctx.input(|i| i.key_pressed(Key::ArrowUp) || i.key_pressed(Key::K)) {
            self.step_selection(-1, ctx.input(|i| i.time));
        }
        if ctx.input(|i| i.key_pressed(Key::F) || i.key_pressed(Key::Home)) {
            if let Some(ref dff) = self.loaded_dff {
                self.camera
                    .frame_bounds(dff.model.bbox_min, dff.model.bbox_max);
            }
        }
        if ctx.input(|i| i.key_pressed(Key::W)) {
            self.render_mode = match self.render_mode {
                RenderMode::Wireframe => RenderMode::Textured,
                RenderMode::Textured => RenderMode::TexturedWire,
                RenderMode::TexturedWire => RenderMode::Wireframe,
                _ => RenderMode::Wireframe,
            };
        }
        if ctx.input(|i| i.key_pressed(Key::T)) {
            self.config.show_textures = !self.config.show_textures;
            self.config.save();
        }
        if ctx.input(|i| i.key_pressed(Key::G)) {
            self.config.show_grid = !self.config.show_grid;
            self.config.save();
        }
        if ctx.input(|i| i.key_pressed(Key::R)) {
            self.config.auto_rotate = !self.config.auto_rotate;
            self.config.save();
        }
        if ctx.input(|i| i.key_pressed(Key::B)) {
            self.config.show_bbox = !self.config.show_bbox;
            self.config.save();
        }
        if ctx.input(|i| i.key_pressed(Key::X)) {
            self.model_rot_deg[0] = (self.model_rot_deg[0] + 90.0) % 360.0;
        }
        if ctx.input(|i| i.key_pressed(Key::Y)) {
            self.model_rot_deg[1] = (self.model_rot_deg[1] + 90.0) % 360.0;
        }
        if ctx.input(|i| i.key_pressed(Key::Z)) {
            self.model_rot_deg[2] = (self.model_rot_deg[2] + 90.0) % 360.0;
        }
        if ctx.input(|i| i.key_pressed(Key::Num0)) {
            let cat = self
                .selected_id
                .and_then(|id| self.entries.get(id))
                .map(|e| e.category)
                .unwrap_or(ModelCategory::Unknown);
            self.model_rot_deg = default_rot_for_category(cat);
        }
        if ctx.input(|i| i.key_pressed(Key::S)) {
            if let Some(id) = self.selected_id {
                let name = self.entries[id].name.clone();
                let fav = self.config.toggle_favorite(&name);
                self.set_status(
                    if fav {
                        format!("{} favorilere eklendi.", name)
                    } else {
                        format!("{} favorilerden çıkarıldı.", name)
                    },
                    false,
                );
                if self.filter_mode == FilterMode::Favorites {
                    self.list_needs_refresh = true;
                }
            }
        }
    }

    fn step_selection(&mut self, delta: isize, now: f64) {
        if self.filtered_ids.is_empty() {
            return;
        }
        let next_pos = match self
            .selected_id
            .and_then(|sid| self.filtered_ids.iter().position(|&id| id == sid))
        {
            Some(pos) => {
                let p = pos as isize + delta;
                p.clamp(0, self.filtered_ids.len() as isize - 1) as usize
            }
            None => 0,
        };
        let target_id = self.filtered_ids[next_pos];
        if self.selected_id != Some(target_id) {
            self.selected_id = Some(target_id);
            self.mark_only(target_id);
            self.model_rot_deg = default_rot_for_category(self.entries[target_id].category);
            self.refresh_relations(target_id);
            self.scroll_to_selected = Some(delta);
            // Debounce disk read + parse when rapidly holding arrow keys
            self.pending_load = Some((target_id, now + 0.07));
        }
    }

    fn draw_top_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("top_bar")
            .exact_height(48.0)
            .frame(
                egui::Frame::NONE
                    .fill(BG_PANEL)
                    .stroke(Stroke::new(1.0_f32, BORDER))
                    .inner_margin(egui::Margin::symmetric(14, 7)),
            )
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.spacing_mut().interact_size.y = 30.0;
                    ui.spacing_mut().button_padding = Vec2::new(10.0, 5.0);

                    // Minimal brand icon + title
                    ui.label(RichText::new(ic::CUBE).size(20.0).color(ACCENT));
                    // The minimum window is too narrow for the title next to all the buttons
                    if ui.available_width() > 1150.0 {
                        ui.label(
                            RichText::new("SA-MP Cache Viewer")
                                .size(14.5)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.add_space(6.0);
                        ui.separator();
                        ui.add_space(2.0);
                    }

                    if bar_button(ui, &format!("{}  Klasör Aç", ic::FOLDER_OPEN), false)
                        .on_hover_text("Cache klasörü seç (Ctrl+O)")
                        .clicked()
                    {
                        self.open_folder_dialog(ctx);
                    }
                    if bar_button(ui, &format!("{}  IMG Aç", ic::FILE_ARCHIVE), false)
                        .on_hover_text("IMG arşivi aç ve düzenle (Ctrl+Shift+O)")
                        .clicked()
                    {
                        self.open_archive_dialog(ctx);
                    }
                    if bar_button(ui, ic::PLUS, false)
                        .on_hover_text("Yeni, boş IMG arşivi")
                        .clicked()
                    {
                        self.request(Pending::NewArchive, ctx);
                    }

                    // Server switcher — uniform 30px height and border matching neighbors
                    if !self.detected_cache_dirs.is_empty() || !self.config.recent_folders.is_empty()
                    {
                        let current_label = self
                            .location
                            .as_ref()
                            .and_then(|p| p.file_name())
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_else(|| {
                                let new = self.archive.is_some();
                                if new { "Yeni arşiv" } else { "Sunucu Seç" }.to_string()
                            });

                        ui.scope(|ui| {
                            let v = ui.visuals_mut();
                            v.widgets.inactive.bg_fill = BG_ELEVATED;
                            v.widgets.inactive.weak_bg_fill = BG_ELEVATED;
                            v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER);
                            v.widgets.inactive.corner_radius = CornerRadius::same(6);

                            egui::ComboBox::from_id_salt("server_switcher")
                                .selected_text(
                                    RichText::new(format!("{}  {}", ic::HARD_DRIVES, current_label))
                                        .size(12.5)
                                        .color(TEXT_PRIMARY),
                                )
                                .width(210.0)
                                .height(260.0)
                                .show_ui(ui, |ui| {
                                    if !self.detected_cache_dirs.is_empty() {
                                        ui.label(
                                            RichText::new("ALGILANAN SUNUCULAR")
                                                .size(10.0)
                                                .strong()
                                                .color(TEXT_DIM),
                                        );
                                        for p in self.detected_cache_dirs.clone() {
                                            let label = p
                                                .file_name()
                                                .map(|n| n.to_string_lossy().to_string())
                                                .unwrap_or_else(|| p.display().to_string());
                                            let is_cur = self.location.as_ref() == Some(&p);
                                            if ui
                                                .selectable_label(
                                                    is_cur,
                                                    format!("{}  {}", ic::DATABASE, label),
                                                )
                                                .clicked()
                                            {
                                                self.request(Pending::Open(p), ctx);
                                            }
                                        }
                                        ui.separator();
                                    }
                                    if !self.config.recent_folders.is_empty() {
                                        ui.label(
                                            RichText::new("SON AÇILANLAR")
                                                .size(10.0)
                                                .strong()
                                                .color(TEXT_DIM),
                                        );
                                        for rf in self.config.recent_folders.clone() {
                                            let p = PathBuf::from(&rf);
                                            let is_cur = self.location.as_ref() == Some(&p);
                                            let icon = if is_archive_path(&p) {
                                                ic::FILE_ARCHIVE
                                            } else {
                                                ic::FOLDER
                                            };
                                            if ui
                                                .selectable_label(is_cur, format!("{icon}  {rf}"))
                                                .on_hover_text(&rf)
                                                .clicked()
                                            {
                                                if p.exists() {
                                                    self.request(Pending::Open(p), ctx);
                                                } else {
                                                    self.set_status(format!("Artık yok: {rf}"), true);
                                                }
                                            }
                                        }
                                    }
                                });
                        });
                    }

                    // Uniform bordered 30x30 refresh button
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(ic::ARROWS_CLOCKWISE)
                                    .size(15.0)
                                    .color(TEXT_MUTED),
                            )
                            .fill(BG_ELEVATED)
                            .stroke(Stroke::new(1.0_f32, BORDER))
                            .corner_radius(CornerRadius::same(6))
                            .min_size(Vec2::new(30.0, 30.0)),
                        )
                        .on_hover_text("Diskten yeniden oku")
                        .clicked()
                    {
                        if let Some(path) = self.location.clone() {
                            self.request(Pending::Open(path), ctx);
                        }
                    }

                    // Right side: clean minimal actions
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_button(
                            ui,
                            ic::SIDEBAR_SIMPLE,
                            "İnspektör panelini aç / kapat",
                            self.inspector_open,
                        ) {
                            self.inspector_open = !self.inspector_open;
                        }

                        if icon_button(ui, ic::QUESTION, "Klavye kısayolları", false) {
                            self.show_help_modal = !self.show_help_modal;
                        }

                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(format!("{}  AI", ic::SPARKLE))
                                        .size(12.0)
                                        .color(if self.ai_running {
                                            ACCENT
                                        } else {
                                            TEXT_PRIMARY
                                        }),
                                )
                                .fill(if self.ai_modal_open || self.ai_running {
                                    ACCENT_SOFT
                                } else {
                                    BG_ELEVATED
                                })
                                .stroke(Stroke::new(
                                    1.0_f32,
                                    if self.ai_modal_open || self.ai_running {
                                        ACCENT
                                    } else {
                                        BORDER
                                    },
                                ))
                                .corner_radius(CornerRadius::same(6))
                                .min_size(Vec2::new(0.0, 28.0)),
                            )
                            .on_hover_text("Yerel AI Görsel & Renk İndeksleme / Ollama Etiketleme")
                            .clicked()
                        {
                            self.ai_modal_open = !self.ai_modal_open;
                        }

                        // Compact settings popover for less-frequent options
                        ui.menu_button(
                            RichText::new(format!("{}  Ayarlar", ic::SLIDERS_HORIZONTAL)).size(12.5),
                            |ui| {
                                egui::Frame::NONE
                                    .inner_margin(egui::Margin::symmetric(8, 6))
                                    .show(ui, |ui| {
                                        ui.set_min_width(182.0);
                                        ui.spacing_mut().item_spacing.y = 4.0;
                                        ui.spacing_mut().interact_size.y = 20.0;

                                        ui.label(
                                            RichText::new("GÖRÜNÜM & TARAMA")
                                                .size(9.5)
                                                .strong()
                                                .color(TEXT_DIM),
                                        );

                                        let mut rec = self.config.recursive_scan;
                                        if ui.checkbox(&mut rec, RichText::new(" Alt klasörleri tara").size(12.0)).changed() {
                                            self.config.recursive_scan = rec;
                                            self.config.save();
                                            if let Some(dir) = self.location.clone().filter(|_| self.archive.is_none()) {
                                                self.open_location(dir);
                                            }
                                        }
                                        let mut auto_m = self.config.auto_match_txd;
                                        if ui.checkbox(&mut auto_m, RichText::new(" Otomatik TXD eşleştir").size(12.0)).changed() {
                                            self.config.auto_match_txd = auto_m;
                                            self.config.save();
                                            if let Some(id) = self.selected_id {
                                                self.select_entry(id);
                                            }
                                        }
                                        let mut cull = self.config.backface_culling;
                                        if ui.checkbox(&mut cull, RichText::new(" Arka yüz gizle (Cull)").size(12.0)).changed() {
                                            self.config.backface_culling = cull;
                                            self.config.save();
                                        }
                                        let mut axes = self.config.show_axes;
                                        if ui.checkbox(&mut axes, RichText::new(" XYZ eksenlerini göster").size(12.0)).changed() {
                                            self.config.show_axes = axes;
                                            self.config.save();
                                        }

                                        ui.add_space(2.0);
                                        ui.separator();
                                        ui.add_space(1.0);
                                        ui.label(
                                            RichText::new("OYUN KLASÖRÜ (ORTAK DOKULAR)")
                                                .size(9.5)
                                                .strong()
                                                .color(TEXT_DIM),
                                        );
                                        let dir = match &self.game_dir {
                                            Some(d) => d.display().to_string(),
                                            None => "Bulunamadı".to_string(),
                                        };
                                        ui.label(RichText::new(dir).size(11.5).color(TEXT_MUTED));
                                        if ui
                                            .button(RichText::new("Klasör seç...").size(12.0))
                                            .clicked()
                                        {
                                            self.pick_game_dir();
                                            ui.close_menu();
                                        }

                                        ui.add_space(2.0);
                                        ui.separator();
                                        ui.add_space(1.0);

                                        ui.label(
                                            RichText::new("ARKA PLAN TEMASI")
                                                .size(9.5)
                                                .strong()
                                                .color(TEXT_DIM),
                                        );
                                        ui.spacing_mut().item_spacing.y = 3.0;
                                        for (i, p) in BG_PRESETS.iter().enumerate() {
                                            let active = self.config.bg_preset == i;
                                            let (row_rect, row_resp) = ui.allocate_exact_size(
                                                Vec2::new(ui.available_width(), 24.0),
                                                Sense::click(),
                                            );
                                            let fill = if active {
                                                ACCENT_SOFT
                                            } else if row_resp.hovered() {
                                                BG_HOVER
                                            } else {
                                                Color32::TRANSPARENT
                                            };
                                            ui.painter().rect(
                                                row_rect,
                                                CornerRadius::same(5),
                                                fill,
                                                Stroke::new(
                                                    1.0_f32,
                                                    if active {
                                                        ACCENT
                                                    } else {
                                                        Color32::TRANSPARENT
                                                    },
                                                ),
                                                egui::StrokeKind::Inside,
                                            );
                                            ui.painter().text(
                                                egui::pos2(row_rect.min.x + 10.0, row_rect.center().y),
                                                egui::Align2::LEFT_CENTER,
                                                p.name,
                                                FontId::proportional(12.0),
                                                if active {
                                                    Color32::WHITE
                                                } else {
                                                    TEXT_PRIMARY
                                                },
                                            );
                                            if row_resp.clicked() {
                                                self.config.bg_preset = i;
                                                self.config.save();
                                            }
                                        }
                                    });
                            },
                        );

                        let fav_count = self.config.favorites.len();
                        if fav_count > 0 && !self.entries.is_empty() {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(format!(
                                            "{}  Kopyala ({})",
                                            ic::STAR,
                                            fav_count
                                        ))
                                        .size(12.0)
                                        .color(WARNING),
                                    )
                                    .fill(BG_ELEVATED)
                                    .stroke(Stroke::new(1.0_f32, BORDER))
                                    .corner_radius(CornerRadius::same(6)),
                                )
                                .on_hover_text("Favori dosyaları seçeceğin klasöre kopyala")
                                .clicked()
                            {
                                if let Some(dest) = rfd::FileDialog::new()
                                    .set_title("Favorilerin Kopyalanacağı Klasör")
                                    .pick_folder()
                                {
                                    let mut copied = 0usize;
                                    for e in &self.entries {
                                        if !self.config.favorites.contains(&e.name) {
                                            continue;
                                        }
                                        let target = dest.join(safe_file_name(&e.name));
                                        let ok = match &e.source {
                                            Source::Disk(path) => std::fs::copy(path, target).is_ok(),
                                            other => other
                                                .read()
                                                .is_ok_and(|b| std::fs::write(target, b).is_ok()),
                                        };
                                        copied += ok as usize;
                                    }
                                    self.set_status(
                                        format!(
                                            "{} favori dosya {} klasörüne kopyalandı.",
                                            copied,
                                            dest.display()
                                        ),
                                        false,
                                    );
                                }
                            }
                        }
                    });
                });
            });
    }

    fn draw_sidebar(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("file_sidebar")
            .resizable(true)
            .default_width(300.0)
            .width_range(240.0..=460.0)
            .frame(
                egui::Frame::NONE
                    .fill(BG_PANEL)
                    .stroke(Stroke::new(1.0_f32, BORDER))
                    .inner_margin(egui::Margin::same(12)),
            )
            .show(ctx, |ui| {
                // Search box with icon
                egui::Frame::NONE
                    .fill(BG_APP)
                    .stroke(Stroke::new(1.0_f32, BORDER))
                    .corner_radius(CornerRadius::same(7))
                    .inner_margin(egui::Margin::symmetric(8, 5))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(ic::MAGNIFYING_GLASS).size(14.0).color(TEXT_DIM));
                            let search_id = Id::new("sidebar_search");
                            let te = egui::TextEdit::singleline(&mut self.search_query)
                                .id(search_id)
                                .frame(false)
                                .hint_text("Ara (fbi, siyah skin, ak47)...")
                                .desired_width(ui.available_width() - 22.0);
                            let resp = ui.add(te);
                            if self.focus_search_next {
                                resp.request_focus();
                                self.focus_search_next = false;
                            }
                            if resp.changed() {
                                self.refresh_filter();
                            }
                            if !self.search_query.is_empty()
                                && ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(ic::X).size(12.0).color(TEXT_MUTED),
                                        )
                                        .frame(false),
                                    )
                                    .clicked()
                            {
                                self.search_query.clear();
                                self.refresh_filter();
                            }
                        });
                    });

                ui.add_space(6.0);

                // Clean symmetrical segmented filter tabs filling full sidebar width
                ui.horizontal(|ui| {
                    let mut modes = vec![
                        (FilterMode::All, "Tümü"),
                        (FilterMode::Dff, "DFF"),
                        (FilterMode::Txd, "TXD"),
                        (FilterMode::Favorites, ic::STAR),
                        (FilterMode::Errors, ic::WARNING),
                    ];
                    if self.archive.is_some() {
                        modes.insert(3, (FilterMode::Other, "Diğer"));
                    }
                    let gap = 4.0_f32;
                    let count = modes.len() as f32;
                    let chip_w = ((ui.available_width() - gap * (count - 1.0)) / count).max(32.0);
                    ui.spacing_mut().item_spacing.x = gap;
                    ui.spacing_mut().button_padding.x = 2.0;
                    for (mode, label) in modes {
                        let active = self.filter_mode == mode;
                        let fg = if active { Color32::WHITE } else { TEXT_MUTED };
                        let btn = egui::Button::new(RichText::new(label).size(12.0).color(fg))
                            .fill(if active { ACCENT_SOFT } else { BG_ELEVATED })
                            .stroke(Stroke::new(
                                1.0_f32,
                                if active { ACCENT } else { Color32::TRANSPARENT },
                            ))
                            .corner_radius(CornerRadius::same(6))
                            .min_size(Vec2::new(chip_w, 26.0));
                        if ui.add(btn).clicked() {
                            self.filter_mode = mode;
                            self.refresh_filter();
                        }
                    }
                });

                ui.add_space(6.0);

                // Symmetrical model category filter strip (auto-detected from RenderWare frames/textures)
                ui.horizontal(|ui| {
                    let gap = 4.0_f32;
                    let count = 4.0_f32;
                    let chip_w = ((ui.available_width() - gap * (count - 1.0)) / count).max(40.0);
                    ui.spacing_mut().item_spacing.x = gap;
                    for (cat, label) in [
                        (None, "Hepsi"),
                        (Some(ModelCategory::Skin), "Skin"),
                        (Some(ModelCategory::Vehicle), "Araç"),
                        (Some(ModelCategory::Weapon), "Silah"),
                    ] {
                        let active = self.category_filter == cat;
                        let fg = if active { Color32::WHITE } else { TEXT_DIM };
                        let btn = egui::Button::new(RichText::new(label).size(11.0).color(fg))
                            .fill(if active { BG_SELECTED } else { BG_APP })
                            .stroke(Stroke::new(
                                1.0_f32,
                                if active { ACCENT } else { BORDER },
                            ))
                            .corner_radius(CornerRadius::same(5))
                            .min_size(Vec2::new(chip_w, 22.0));
                        if ui.add(btn).clicked() {
                            self.category_filter = cat;
                            if cat.is_some()
                                && matches!(self.filter_mode, FilterMode::Txd | FilterMode::Other)
                            {
                                self.filter_mode = FilterMode::Dff;
                            }
                            self.refresh_filter();
                        }
                    }
                });

                ui.add_space(8.0);

                // Count + Sort bar
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("{} / {} dosya", self.filtered_ids.len(), self.entries.len()))
                            .size(11.0)
                            .color(TEXT_DIM),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let arrow = if self.sort_asc {
                            ic::SORT_ASCENDING
                        } else {
                            ic::SORT_DESCENDING
                        };
                        if ui
                            .add(
                                egui::Button::new(RichText::new(arrow).size(14.0).color(TEXT_MUTED))
                                    .frame(false),
                            )
                            .on_hover_text("Sıralama yönünü değiştir")
                            .clicked()
                        {
                            self.sort_asc = !self.sort_asc;
                            self.refresh_filter();
                        }
                        let mut sort_changed = false;
                        egui::ComboBox::from_id_salt("sort_mode")
                            .selected_text(match self.sort_mode {
                                SortMode::Name => "İsim",
                                SortMode::Size => "Boyut",
                                SortMode::Triangles => "Üçgen",
                                SortMode::Kind => "Tip",
                            })
                            .width(74.0)
                            .show_ui(ui, |ui| {
                                for (m, l) in [
                                    (SortMode::Name, "İsim"),
                                    (SortMode::Size, "Boyut"),
                                    (SortMode::Triangles, "Üçgen / Doku"),
                                    (SortMode::Kind, "Tip"),
                                ] {
                                    if ui.selectable_label(self.sort_mode == m, l).clicked() {
                                        self.sort_mode = m;
                                        sort_changed = true;
                                    }
                                }
                            });
                        if sort_changed {
                            self.refresh_filter();
                        }
                    });
                });

                if self.indexing_active && !self.entries.is_empty() {
                    let frac = self.indexed_count as f32 / self.entries.len() as f32;
                    ui.add_space(4.0);
                    ui.add(
                        egui::ProgressBar::new(frac)
                            .desired_height(5.0)
                            .animate(true)
                            .fill(ACCENT),
                    );
                }

                ui.add_space(6.0);
                ui.separator();

                // Virtualized file list — outer spacing.y MUST be 0.0 so show_rows stride == row_height exactly!
                let row_height = 46.0_f32;
                let total_rows = self.filtered_ids.len();
                let mut clicked_id = None;
                let mut toggle_fav_name = None;
                let mut context_id = None;
                let mut menu_action = None;
                let marked_count = self.marked.len();

                ui.scope(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;

                    let mut scroll_area = ScrollArea::vertical()
                        .id_salt("sidebar_file_scroll")
                        .auto_shrink([false, false]);

                    if let Some(dir) = self.scroll_to_selected.take() {
                        if let Some(sel_id) = self.selected_id {
                            if let Some(row_idx) = self.filtered_ids.iter().position(|&id| id == sel_id) {
                                let view_h = self.sidebar_view_h.max(row_height);
                                let row_top = row_idx as f32 * row_height;
                                let row_bot = row_top + row_height;
                                let current_y = self.sidebar_scroll_y;
                                let max_scroll = ((total_rows as f32 * row_height) - view_h).max(0.0);

                                let new_offset = if dir > 0 {
                                    if row_bot > current_y + view_h {
                                        Some((row_bot - view_h).clamp(0.0, max_scroll))
                                    } else if row_top < current_y {
                                        Some(row_top.clamp(0.0, max_scroll))
                                    } else {
                                        None
                                    }
                                } else if row_top < current_y {
                                    Some(row_top.clamp(0.0, max_scroll))
                                } else if row_bot > current_y + view_h {
                                    Some((row_bot - view_h).clamp(0.0, max_scroll))
                                } else {
                                    None
                                };

                                if let Some(off) = new_offset {
                                    scroll_area = scroll_area.vertical_scroll_offset(off);
                                    ctx.request_repaint();
                                }
                            }
                        }
                    }

                    let scroll_out = scroll_area.show_rows(ui, row_height, total_rows, |ui, row_range| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for row_idx in row_range {
                            let id = self.filtered_ids[row_idx];
                            let entry = &self.entries[id];
                            let is_selected = self.selected_id == Some(id);
                            let is_marked = entry.archive_id.is_some_and(|a| self.marked.contains(&a));
                            let is_fav = self.config.is_favorite(&entry.name);

                            let (outer_rect, resp) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), row_height),
                                Sense::click(),
                            );
                            let rect = outer_rect.shrink2(Vec2::new(0.0, 2.0));

                            if resp.clicked() {
                                clicked_id = Some(id);
                            }
                            if entry.archive_id.is_some() {
                                if resp.secondary_clicked() && !is_marked {
                                    context_id = Some(id);
                                }
                                resp.context_menu(|ui| {
                                    ui.set_min_width(170.0);
                                    let single = marked_count <= 1;
                                    for (action, icon, label, on) in [
                                        (EditAction::Extract, ic::DOWNLOAD_SIMPLE, "Çıkar...", true),
                                        (EditAction::Replace, ic::SWAP, "Değiştir...", single),
                                        (EditAction::Rename, ic::PENCIL_SIMPLE, "Yeniden adlandır", single),
                                        (EditAction::Delete, ic::TRASH, "Sil", true),
                                    ] {
                                        let button = egui::Button::new(format!("{icon}  {label}"));
                                        if ui.add_enabled(on, button).clicked() {
                                            menu_action = Some(action);
                                            ui.close_menu();
                                        }
                                    }
                                });
                            }

                            let bg = if is_selected || is_marked {
                                BG_SELECTED
                            } else if resp.hovered() {
                                BG_HOVER
                            } else {
                                Color32::TRANSPARENT
                            };
                            ui.painter().rect_filled(rect, CornerRadius::same(6), bg);

                            if is_selected {
                                let bar = egui::Rect::from_min_size(
                                    rect.min + Vec2::new(0.0, 6.0),
                                    Vec2::new(3.0, rect.height() - 12.0),
                                );
                                ui.painter().rect_filled(bar, CornerRadius::same(2), ACCENT);
                            }

                            // Crisp type icon badge
                            let (badge_bg, badge_fg, badge_icon) = match entry.kind {
                                FileKind::Dff => (DFF_BG, DFF_FG, ic::CUBE),
                                FileKind::Txd => (TXD_BG, TXD_FG, ic::IMAGE),
                                FileKind::Other => (BG_ELEVATED, TEXT_MUTED, ic::FILE),
                            };
                            let badge_rect = egui::Rect::from_min_size(
                                rect.min + Vec2::new(10.0, 7.0),
                                Vec2::new(28.0, 28.0),
                            );
                            ui.painter()
                                .rect_filled(badge_rect, CornerRadius::same(6), badge_bg);
                            ui.painter().text(
                                badge_rect.center(),
                                egui::Align2::CENTER_CENTER,
                                badge_icon,
                                FontId::proportional(15.0),
                                badge_fg,
                            );

                            // Title + metadata
                            let text_x = rect.min.x + 48.0;
                            ui.painter().text(
                                egui::pos2(text_x, rect.min.y + 13.0),
                                egui::Align2::LEFT_CENTER,
                                &entry.name,
                                FontId::proportional(12.5),
                                if entry.parse_error.is_some() {
                                    DANGER
                                } else {
                                    TEXT_PRIMARY
                                },
                            );

                            let mut sub = if entry.parse_error.is_some() {
                                format!("{} · Hatalı", format_bytes(entry.size_bytes))
                            } else if entry.indexed {
                                match entry.kind {
                                    FileKind::Dff => {
                                        let cat_lbl = if entry.category != ModelCategory::Unknown {
                                            entry.category.label()
                                        } else {
                                            "DFF"
                                        };
                                        format!(
                                            "{} · {} · {} üçgen",
                                            cat_lbl,
                                            format_bytes(entry.size_bytes),
                                            entry.triangle_count
                                        )
                                    }
                                    FileKind::Txd => format!(
                                        "TXD · {} · {} doku",
                                        format_bytes(entry.size_bytes),
                                        entry.texture_count
                                    ),
                                    FileKind::Other => format!(
                                        "{} · {}",
                                        entry.type_label(),
                                        format_bytes(entry.size_bytes)
                                    ),
                                }
                            } else {
                                format!("{} · {}", entry.kind.label(), format_bytes(entry.size_bytes))
                            };
                            if entry.source.is_unsaved() {
                                sub.push_str(" · kaydedilmedi");
                            }
                            ui.painter().text(
                                egui::pos2(text_x, rect.min.y + 29.0),
                                egui::Align2::LEFT_CENTER,
                                sub,
                                FontId::proportional(10.5),
                                TEXT_MUTED,
                            );

                            // Favorite button on right
                            let star_rect = egui::Rect::from_center_size(
                                egui::pos2(rect.max.x - 16.0, rect.center().y),
                                Vec2::new(24.0, 24.0),
                            );
                            let star_resp = ui.interact(
                                star_rect,
                                Id::new(("fav_star", id)),
                                Sense::click(),
                            );
                            if star_resp.clicked() {
                                toggle_fav_name = Some(entry.name.clone());
                            }
                            if is_fav || resp.hovered() || star_resp.hovered() {
                                ui.painter().text(
                                    star_rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    ic::STAR,
                                    FontId::proportional(13.5),
                                    if is_fav { WARNING } else { TEXT_DIM },
                                );
                            }
                        }
                    });
                    self.sidebar_scroll_y = scroll_out.state.offset.y;
                    self.sidebar_view_h = scroll_out.inner_rect.height();
                });

                if let Some(name) = toggle_fav_name {
                    self.config.toggle_favorite(&name);
                    if self.filter_mode == FilterMode::Favorites {
                        self.refresh_filter();
                    }
                }
                if let Some(id) = clicked_id {
                    self.click_entry(id, ctx.input(|i| i.modifiers));
                }
                if let Some(id) = context_id {
                    self.focus_entry(id);
                }
                if let Some(action) = menu_action {
                    self.run_edit(action);
                }
            });
    }

    fn draw_inspector(&mut self, ctx: &egui::Context) {
        if !self.inspector_open {
            return;
        }
        egui::SidePanel::right("inspector_panel")
            .resizable(true)
            .default_width(300.0)
            .width_range(240.0..=460.0)
            .frame(
                egui::Frame::NONE
                    .fill(BG_PANEL)
                    .stroke(Stroke::new(1.0_f32, BORDER))
                    .inner_margin(egui::Margin::same(12)),
            )
            .show(ctx, |ui| {
                // Clean symmetrical tab strip filling full inspector width
                ui.horizontal(|ui| {
                    let gap = 4.0_f32;
                    let count = 5.0_f32;
                    ui.spacing_mut().button_padding.x = 2.0;
                    let tab_w = ((ui.available_width() - gap * (count - 1.0)) / count).max(40.0);
                    ui.spacing_mut().item_spacing.x = gap;
                    for (tab, label) in [
                        (InspectorTab::General, "Genel"),
                        (InspectorTab::Edit, "Düzenle"),
                        (InspectorTab::Textures, "Doku"),
                        (InspectorTab::ChunkTree, "RW"),
                        (InspectorTab::Warnings, "Uyarı"),
                    ] {
                        let active = self.inspector_tab == tab;
                        let btn = egui::Button::new(
                            RichText::new(label)
                                .size(11.0)
                                .color(if active { Color32::WHITE } else { TEXT_MUTED }),
                        )
                        .fill(if active { ACCENT_SOFT } else { BG_ELEVATED })
                        .stroke(Stroke::new(
                            1.0_f32,
                            if active { ACCENT } else { Color32::TRANSPARENT },
                        ))
                        .corner_radius(CornerRadius::same(6))
                        .min_size(Vec2::new(tab_w, 26.0));
                        if ui.add(btn).clicked() {
                            self.inspector_tab = tab;
                        }
                    }
                });
                ui.add_space(6.0);
                ui.separator();
                ui.add_space(6.0);

                let Some(sel_id) = self.selected_id else {
                    ui.label(RichText::new("Soldan bir dosya seçin.").color(TEXT_MUTED));
                    return;
                };
                let entry = self.entries[sel_id].clone();

                ScrollArea::vertical()
                    .drag_to_scroll(false)
                    .auto_shrink([false, false])
                    .show(ui, |ui| match self.inspector_tab {
                        InspectorTab::General => self.draw_inspector_general(ui, &entry),
                        InspectorTab::Textures => self.draw_inspector_textures(ui, &entry),
                        InspectorTab::Edit => self.draw_model_editor(ui, &entry),
                        InspectorTab::ChunkTree => self.draw_inspector_chunks(ui),
                        InspectorTab::Warnings => self.draw_inspector_warnings(ui),
                    });
            });
    }

    fn draw_inspector_general(&mut self, ui: &mut egui::Ui, entry: &CacheEntry) {
        section_header(ui, "DOSYA BİLGİLERİ");
        egui::Grid::new("gen_info_grid")
            .num_columns(2)
            .spacing([14.0, 6.0])
            .min_col_width(92.0)
            .show(ui, |ui| {
                kv_row(ui, "Dosya", &entry.name);
                kv_row(ui, "Tip", &entry.type_label());
                kv_row(ui, "Boyut", &format_bytes(entry.size_bytes));
                if let Some(ref dff) = self.loaded_dff {
                    if dff.entry_id == entry.id {
                        kv_row(ui, "RW Sürümü", &dff.model.rw_version_str);
                    }
                } else if let Some(ref txd) = self.loaded_txd {
                    if txd.entry_id == entry.id {
                        kv_row(ui, "RW Sürümü", &txd.archive.rw_version_str);
                    }
                } else if entry.rw_version != 0 {
                    kv_row(ui, "RW Sürümü", &format_rw_version(entry.rw_version));
                }
            });

        if let Some(ref dff) = self.loaded_dff {
            if dff.entry_id == entry.id {
                ui.add_space(12.0);
                section_header(ui, "MODEL İSTATİSTİKLERİ");
                let matched = dff
                    .model
                    .texture_names
                    .iter()
                    .filter(|n| dff.textures.contains_key(&n.to_ascii_lowercase()))
                    .count();
                let dx = dff.model.bbox_max[0] - dff.model.bbox_min[0];
                let dy = dff.model.bbox_max[1] - dff.model.bbox_min[1];
                let dz = dff.model.bbox_max[2] - dff.model.bbox_min[2];

                egui::Grid::new("model_stats_grid")
                    .num_columns(2)
                    .spacing([14.0, 6.0])
                    .min_col_width(92.0)
                    .show(ui, |ui| {
                        kv_row(ui, "Üçgen", &dff.model.total_triangles.to_string());
                        kv_row(ui, "Vertex", &dff.model.total_vertices.to_string());
                        kv_row(ui, "Geometri", &dff.model.geometries.len().to_string());
                        kv_row(ui, "Submesh", &dff.model.render_meshes.len().to_string());
                        kv_row(ui, "Material", &dff.model.total_materials.to_string());
                        kv_row(ui, "Frame", &dff.model.frames.len().to_string());
                        kv_row(ui, "Boyutlar", &format!("{:.2} × {:.2} × {:.2}", dx, dy, dz));
                        kv_row(
                            ui,
                            "Doku Eşleşme",
                            &format!("{} / {}", matched, dff.model.texture_names.len()),
                        );
                    });
            }
        } else if let Some(ref txd) = self.loaded_txd {
            if txd.entry_id == entry.id {
                ui.add_space(12.0);
                section_header(ui, "DOKU DETAYI");
                egui::Grid::new("txd_stats_grid")
                    .num_columns(2)
                    .spacing([14.0, 6.0])
                    .min_col_width(92.0)
                    .show(ui, |ui| {
                        kv_row(ui, "Doku Sayısı", &txd.archive.textures.len().to_string());
                        if let Some(sel_tex) = txd
                            .selected_tex_idx
                            .and_then(|i| txd.archive.textures.get(i))
                        {
                            kv_row(ui, "Seçili Doku", &sel_tex.name);
                            kv_row(
                                ui,
                                "Çözünürlük",
                                &format!("{}×{}", sel_tex.width, sel_tex.height),
                            );
                            kv_row(ui, "Format", &sel_tex.format_name);
                            kv_row(ui, "Platform", &sel_tex.platform);
                            kv_row(ui, "Mipmap", &sel_tex.mipmap_count.to_string());
                            kv_row(
                                ui,
                                "Alfa",
                                if sel_tex.has_alpha { "Var" } else { "Yok" },
                            );
                        }
                    });
            }
        }

        ui.add_space(14.0);
        section_header(ui, "AI ETİKETLERİ");
        let rec_opt = self.ai_store.records.get(&entry.name).cloned();
        if let Some(ref rec) = rec_opt {
            if !rec.caption.is_empty() {
                ui.label(
                    RichText::new(&rec.caption)
                        .size(11.5)
                        .color(TEXT_PRIMARY)
                        .italics(),
                );
                ui.add_space(4.0);
            }
            if !rec.tags.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
                    let mut remove_tag = None;
                    for tag in &rec.tags {
                        egui::Frame::NONE
                            .fill(ACCENT_SOFT)
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(egui::Margin::symmetric(7, 2))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    ui.label(RichText::new(tag).size(10.5).color(DFF_FG));
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("×").size(10.5).color(TEXT_MUTED),
                                            )
                                            .frame(false),
                                        )
                                        .clicked()
                                    {
                                        remove_tag = Some(tag.clone());
                                    }
                                });
                            });
                    }
                    if let Some(rm) = remove_tag {
                        if let Some(r) = self.ai_store.records.get_mut(&entry.name) {
                            r.tags.retain(|t| t != &rm);
                        }
                        if let Some(ref folder) = self.location {
                            self.ai_store.save(folder);
                        }
                    }
                });
                ui.add_space(4.0);
            }
            if !rec.colors.is_empty() {
                let unique_tr: Vec<&str> = rec.colors.iter().step_by(2).map(|s| s.as_str()).collect();
                ui.label(
                    RichText::new(format!("Renkler: {}", unique_tr.join(", ")))
                        .size(10.5)
                        .color(TEXT_DIM),
                );
                ui.add_space(4.0);
            }
        } else {
            ui.label(
                RichText::new("Henüz etiket yok. Üstteki AI butonundan indeksleyebilirsin.")
                    .size(10.5)
                    .color(TEXT_DIM),
            );
            ui.add_space(4.0);
        }
        ui.horizontal(|ui| {
            let te = egui::TextEdit::singleline(&mut self.ai_new_tag)
                .font(FontId::proportional(11.0))
                .margin(egui::Margin::symmetric(6, 3))
                .hint_text("Etiket ekle (örn: fbi)...")
                // Leaves room for the "+" button; overflowing would widen the panel every frame
                .desired_width(ui.available_width() - 48.0);
            let resp = ui.add(te);
            let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if (ui.button("+").clicked() || enter) && !self.ai_new_tag.trim().is_empty() {
                let tag = self.ai_new_tag.trim().to_ascii_lowercase();
                let r = self
                    .ai_store
                    .records
                    .entry(entry.name.clone())
                    .or_default();
                if !r.tags.contains(&tag) {
                    r.tags.push(tag);
                }
                self.ai_new_tag.clear();
                if let Some(ref folder) = self.location {
                    self.ai_store.save(folder);
                }
                self.list_needs_refresh = true;
            }
        });

        ui.add_space(14.0);
        section_header(ui, "KİŞİSEL NOT");
        let mut note = self
            .config
            .notes
            .get(&entry.name)
            .cloned()
            .unwrap_or_default();
        if ui
            .add(
                egui::TextEdit::multiline(&mut note)
                    .font(FontId::proportional(11.5))
                    .margin(egui::Margin::symmetric(8, 6))
                    .desired_rows(3)
                    .desired_width(f32::INFINITY)
                    .hint_text("Not ekleyin (otomatik kaydedilir)..."),
            )
            .changed()
        {
            if note.trim().is_empty() {
                self.config.notes.remove(&entry.name);
            } else {
                self.config.notes.insert(entry.name.clone(), note);
            }
            self.config.save();
        }

        ui.add_space(14.0);
        section_header(ui, "KONUM");
        let mut path_str = entry.path.display().to_string();
        ui.add(
            egui::TextEdit::singleline(&mut path_str)
                .interactive(false)
                .font(FontId::proportional(11.0))
                .margin(egui::Margin::symmetric(8, 5))
                .desired_width(f32::INFINITY),
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui
                .add(
                    egui::Button::new(format!("{}  Explorer", ic::FOLDER_OPEN))
                        .fill(BG_ELEVATED)
                        .stroke(Stroke::new(1.0_f32, BORDER))
                        .corner_radius(CornerRadius::same(6)),
                )
                .clicked()
            {
                // For archive entries this shows the .img itself.
                match (&entry.source, &self.location) {
                    (Source::Disk(path), _) | (_, Some(path)) => reveal_in_explorer(path),
                    _ => self.set_status("Arşiv henüz kaydedilmedi.", true),
                }
            }
            if ui
                .add(
                    egui::Button::new(format!("{}  Yolu Kopyala", ic::COPY))
                        .fill(BG_ELEVATED)
                        .stroke(Stroke::new(1.0_f32, BORDER))
                        .corner_radius(CornerRadius::same(6)),
                )
                .clicked()
            {
                ui.ctx().copy_text(entry.path.display().to_string());
                self.set_status("Dosya yolu panoya kopyalandı.", false);
            }
        });
    }

    fn draw_inspector_textures(&mut self, ui: &mut egui::Ui, entry: &CacheEntry) {
        match entry.kind {
            FileKind::Dff => {
                if ui
                    .add(
                        egui::Button::new(format!("{}  Elle TXD Yükle...", ic::PLUS_CIRCLE))
                            .fill(BG_ELEVATED)
                            .stroke(Stroke::new(1.0_f32, BORDER))
                            .corner_radius(CornerRadius::same(6)),
                    )
                    .clicked()
                {
                    let mut d = rfd::FileDialog::new()
                        .set_title("TXD Dosyası Seç")
                        .add_filter("RenderWare TXD", &["txd"]);
                    if let Some(folder) = self.location_dir() {
                        d = d.set_directory(folder);
                    }
                    if let Some(p) = d.pick_file() {
                        self.reload_dff_with_txd(p.clone(), Source::Disk(p), None);
                    }
                }

                ui.add_space(10.0);
                section_header(ui, "EŞLEŞEN TXD ADAYLARI");
                if self.cached_txd_candidates.is_empty() {
                    ui.label(
                        RichText::new(if self.indexing_active {
                            "İndeksleme devam ediyor..."
                        } else {
                            "Otomatik eşleşen TXD bulunamadı."
                        })
                        .small()
                        .color(TEXT_MUTED),
                    );
                } else {
                    let cands = self.cached_txd_candidates.clone();
                    for c in cands {
                        let Some(te) = self.entries.get(c.entry_id).cloned() else {
                            continue;
                        };
                        ui.horizontal(|ui| {
                            let color = if c.percent() == 100 {
                                SUCCESS
                            } else if c.percent() >= 50 {
                                WARNING
                            } else {
                                TEXT_MUTED
                            };
                            ui.label(
                                RichText::new(format!("{}%", c.percent()))
                                    .small()
                                    .strong()
                                    .color(color),
                            );
                            if ui
                                .button(format!("{} ({}/{})", te.name, c.matched, c.total))
                                .on_hover_text("Bu TXD'yi modele uygula")
                                .clicked()
                            {
                                self.reload_dff_with_txd(te.path.clone(), te.source.clone(), Some(te.id));
                            }
                            if icon_button(ui, ic::ARROW_RIGHT, "TXD galerisini aç", false) {
                                self.focus_entry(te.id);
                            }
                        });
                    }
                }

                ui.add_space(12.0);
                section_header(ui, "MODEL DOKULARI");
                if let Some(ref dff) = self.loaded_dff {
                    if dff.entry_id == entry.id {
                        if dff.model.texture_names.is_empty() {
                            ui.label(RichText::new("Doku referansı yok.").small().color(TEXT_MUTED));
                        }
                        for name in &dff.model.texture_names {
                            let loaded = dff.textures.get(&name.to_ascii_lowercase());
                            ui.horizontal(|ui| {
                                if let Some(tex) = loaded {
                                    ui.label(RichText::new(ic::CHECK_CIRCLE).color(SUCCESS).size(13.0));
                                    ui.label(
                                        RichText::new(format!(
                                            "{}  ({}×{} {})",
                                            name, tex.width, tex.height, tex.format_name
                                        ))
                                        .small(),
                                    );
                                } else {
                                    ui.label(RichText::new(ic::X_CIRCLE).color(DANGER).size(13.0));
                                    ui.label(
                                        RichText::new(format!("{} (eksik)", name))
                                            .small()
                                            .color(Color32::from_rgb(235, 150, 150)),
                                    );
                                }
                            });
                        }
                    }
                }
            }
            FileKind::Txd => {
                section_header(ui, "BU TXD'Yİ KULLANAN MODELLER");
                if self.cached_dff_users.is_empty() {
                    ui.label(
                        RichText::new(if self.indexing_active {
                            "İndeksleme devam ediyor..."
                        } else {
                            "Eşleşen DFF modeli bulunamadı."
                        })
                        .small()
                        .color(TEXT_MUTED),
                    );
                } else {
                    let users = self.cached_dff_users.clone();
                    for u in users {
                        let Some(de) = self.entries.get(u.entry_id).cloned() else {
                            continue;
                        };
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("{}%", u.percent()))
                                    .small()
                                    .strong()
                                    .color(DFF_FG),
                            );
                            if ui
                                .button(format!("{} ({}/{})", de.name, u.matched, u.total))
                                .on_hover_text("3D modeli aç")
                                .clicked()
                            {
                                self.focus_entry(de.id);
                            }
                        });
                    }
                }
            }
            FileKind::Other => {
                ui.label(RichText::new("Bu dosya türünde doku yok.").small().color(TEXT_MUTED));
            }
        }
    }

    fn draw_inspector_chunks(&self, ui: &mut egui::Ui) {
        let tree = if let Some(ref dff) = self.loaded_dff {
            Some(&dff.chunk_tree)
        } else if let Some(ref txd) = self.loaded_txd {
            Some(&txd.chunk_tree)
        } else {
            None
        };
        let Some(nodes) = tree else {
            ui.label(RichText::new("Chunk ağacı yüklenmedi.").color(TEXT_MUTED));
            return;
        };
        for node in nodes {
            draw_chunk_node(ui, node);
        }
    }

    fn draw_inspector_warnings(&self, ui: &mut egui::Ui) {
        if let Some(ref err) = self.load_error {
            ui.horizontal(|ui| {
                ui.label(RichText::new(ic::X_CIRCLE).color(DANGER));
                ui.colored_label(DANGER, format!("Hata: {}", err));
            });
            return;
        }
        let warnings: &[String] = if let Some(ref dff) = self.loaded_dff {
            &dff.model.warnings
        } else if let Some(ref txd) = self.loaded_txd {
            &txd.archive.warnings
        } else {
            &[]
        };

        if warnings.is_empty() {
            ui.horizontal(|ui| {
                ui.label(RichText::new(ic::CHECK_CIRCLE).color(SUCCESS));
                ui.colored_label(SUCCESS, "Uyarı veya bozuk chunk bulunamadı.");
            });
        } else {
            for w in warnings {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(ic::WARNING).color(WARNING));
                    ui.colored_label(WARNING, w);
                });
                ui.add_space(4.0);
            }
        }
    }

    fn draw_center_viewport(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(BG_APP))
            .show(ctx, |ui| {
                // Single, sleek top context bar inside viewport
                if let Some(sel_id) = self.selected_id {
                    let entry = self.entries[sel_id].clone();
                    let is_fav = self.config.is_favorite(&entry.name);

                    egui::Frame::NONE
                        .fill(Color32::from_rgb(17, 20, 26))
                        .stroke(Stroke::new(1.0_f32, BORDER))
                        .inner_margin(egui::Margin::symmetric(14, 7))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let (icon, col) = match entry.kind {
                                    FileKind::Dff => (ic::CUBE, DFF_FG),
                                    FileKind::Txd => (ic::IMAGE, TXD_FG),
                                    FileKind::Other => (ic::FILE, TEXT_MUTED),
                                };
                                ui.label(RichText::new(icon).size(16.0).color(col));
                                ui.label(
                                    RichText::new(&entry.name)
                                        .strong()
                                        .size(13.5)
                                        .color(TEXT_PRIMARY),
                                );

                                let star = ic::STAR;
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(star)
                                                .size(15.0)
                                                .color(if is_fav { WARNING } else { TEXT_DIM }),
                                        )
                                        .frame(false),
                                    )
                                    .on_hover_text("Favori (S)")
                                    .clicked()
                                {
                                    self.config.toggle_favorite(&entry.name);
                                    if self.filter_mode == FilterMode::Favorites {
                                        self.refresh_filter();
                                    }
                                }

                                // Subtle match pill for DFF
                                if let Some(ref dff) = self.loaded_dff {
                                    if dff.entry_id == entry.id {
                                        let req = dff.model.texture_names.len();
                                        let matched = dff
                                            .model
                                            .texture_names
                                            .iter()
                                            .filter(|n| {
                                                dff.textures.contains_key(&n.to_ascii_lowercase())
                                            })
                                            .count();
                                        let (bg, fg) = if req == 0 || matched == req {
                                            (Color32::from_rgb(24, 58, 40), SUCCESS)
                                        } else {
                                            (Color32::from_rgb(68, 52, 24), WARNING)
                                        };
                                        egui::Frame::NONE
                                            .fill(bg)
                                            .corner_radius(CornerRadius::same(10))
                                            .inner_margin(egui::Margin::symmetric(8, 2))
                                            .show(ui, |ui| {
                                                ui.label(
                                                    RichText::new(format!(
                                                        "{} Doku {}/{}",
                                                        ic::CHECK_CIRCLE,
                                                        matched,
                                                        req
                                                    ))
                                                    .size(11.0)
                                                    .color(fg),
                                                );
                                            });
                                    }
                                } else if entry.kind == FileKind::Txd && !self.cached_dff_users.is_empty() {
                                    egui::Frame::NONE
                                        .fill(DFF_BG)
                                        .corner_radius(CornerRadius::same(10))
                                        .inner_margin(egui::Margin::symmetric(8, 2))
                                        .show(ui, |ui| {
                                            ui.label(
                                                RichText::new(format!(
                                                    "{} {} DFF eşleşti",
                                                    ic::CUBE,
                                                    self.cached_dff_users.len()
                                                ))
                                                .size(11.0)
                                                .color(DFF_FG),
                                            );
                                        });
                                }

                                // Right-aligned export actions
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if entry.kind == FileKind::Dff {
                                        let editing = self.editing_model();
                                        let edit_button = egui::Button::new(format!(
                                            "{}  Düzenle",
                                            ic::PENCIL_SIMPLE
                                        ))
                                        .fill(if editing { ACCENT } else { ACCENT_SOFT })
                                        .stroke(Stroke::new(1.0_f32, ACCENT))
                                        .corner_radius(CornerRadius::same(6));
                                        if ui
                                            .add(edit_button)
                                            .on_hover_text("Parçaları ve malzemeleri düzenle")
                                            .clicked()
                                        {
                                            self.inspector_open = true;
                                            self.inspector_tab = if editing {
                                                InspectorTab::General
                                            } else {
                                                InspectorTab::Edit
                                            };
                                        }

                                        if ui
                                            .add(
                                                egui::Button::new(format!(
                                                    "{}  OBJ Aktar",
                                                    ic::EXPORT
                                                ))
                                                .fill(BG_ELEVATED)
                                                .stroke(Stroke::new(1.0_f32, BORDER))
                                                .corner_radius(CornerRadius::same(6)),
                                            )
                                            .on_hover_text(
                                                "Modeli .obj + .mtl + .png olarak dışa aktar",
                                            )
                                            .clicked()
                                        {
                                            if let Some(ref dff) = self.loaded_dff {
                                                if let Some(path) = rfd::FileDialog::new()
                                                    .set_title("OBJ Olarak Dışa Aktar")
                                                    .set_file_name(format!("{}.obj", entry.stem))
                                                    .add_filter("Wavefront OBJ", &["obj"])
                                                    .save_file()
                                                {
                                                    match export_dff_obj(
                                                        &dff.model,
                                                        &dff.textures,
                                                        &path,
                                                        &entry.name,
                                                        self.model_rot_deg,
                                                    ) {
                                                        Ok(tex_cnt) => self.set_status(
                                                            format!(
                                                                "OBJ kaydedildi ({} PNG): {}",
                                                                tex_cnt,
                                                                path.display()
                                                            ),
                                                            false,
                                                        ),
                                                        Err(e) => self.set_status(
                                                            format!("OBJ export hatası: {}", e),
                                                            true,
                                                        ),
                                                    }
                                                }
                                            }
                                        }

                                        if ui
                                            .add(
                                                egui::Button::new(format!(
                                                    "{}  PNG",
                                                    ic::CAMERA
                                                ))
                                                .fill(BG_ELEVATED)
                                                .stroke(Stroke::new(1.0_f32, BORDER))
                                                .corner_radius(CornerRadius::same(6)),
                                            )
                                            .on_hover_text("3D görünümü PNG olarak kaydet")
                                            .clicked()
                                        {
                                            if let Some(path) = rfd::FileDialog::new()
                                                .set_title("Ekran Görüntüsü Kaydet")
                                                .set_file_name(format!("{}.png", entry.stem))
                                                .add_filter("PNG", &["png"])
                                                .save_file()
                                            {
                                                self.pending_screenshot = Some(path);
                                            }
                                        }
                                    } else if entry.kind == FileKind::Txd && ui
                                        .add(
                                            egui::Button::new(format!(
                                                "{}  Tümünü PNG Aktar",
                                                ic::DOWNLOAD_SIMPLE
                                            ))
                                            .fill(ACCENT_SOFT)
                                            .stroke(Stroke::new(1.0_f32, ACCENT))
                                            .corner_radius(CornerRadius::same(6)),
                                        )
                                        .clicked()
                                    {
                                        if let Some(ref txd) = self.loaded_txd {
                                            if let Some(dir) = rfd::FileDialog::new()
                                                .set_title("PNG Dokuların Kaydedileceği Klasör")
                                                .pick_folder()
                                            {
                                                match export_txd_textures_png(
                                                    &txd.archive.textures,
                                                    &dir,
                                                ) {
                                                    Ok(cnt) => self.set_status(
                                                        format!(
                                                            "{} doku PNG kaydedildi: {}",
                                                            cnt,
                                                            dir.display()
                                                        ),
                                                        false,
                                                    ),
                                                    Err(e) => self.set_status(
                                                        format!("PNG export hatası: {}", e),
                                                        true,
                                                    ),
                                                }
                                            }
                                        }
                                    }
                                });
                            });
                        });
                }

                // Main canvas
                let avail = ui.available_size();
                if self.loading_entry_id.is_some() {
                    let top_pad = ((avail.y - 68.0) * 0.5).max(0.0);
                    ui.vertical_centered(|ui| {
                        ui.add_space(top_pad);
                        ui.add(egui::Spinner::new().size(32.0).color(ACCENT));
                        ui.add_space(10.0);
                        ui.label(RichText::new("Yükleniyor...").size(13.5).color(TEXT_MUTED));
                    });
                } else if let Some(ref err) = self.load_error {
                    let top_pad = ((avail.y - 104.0) * 0.5).max(0.0);
                    ui.vertical_centered(|ui| {
                        ui.add_space(top_pad);
                        ui.label(RichText::new(ic::WARNING_CIRCLE).size(38.0).color(DANGER));
                        ui.add_space(10.0);
                        ui.label(
                            RichText::new("Önizleme Oluşturulamadı")
                                .size(16.0)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.add_space(4.0);
                        ui.label(RichText::new(err).color(TEXT_MUTED));
                    });
                } else if self.loaded_dff.is_some() {
                    self.draw_3d_viewport(ui, ctx, avail);
                } else if self.loaded_txd.is_some() {
                    self.draw_txd_gallery(ui);
                } else if self.selected_id.is_some() {
                    let top_pad = ((avail.y - 104.0) * 0.5).max(0.0);
                    ui.vertical_centered(|ui| {
                        ui.add_space(top_pad);
                        ui.label(RichText::new(ic::FILE).size(38.0).color(TEXT_DIM));
                        ui.add_space(10.0);
                        ui.label(RichText::new("Bu dosya türünün önizlemesi yok").size(15.0).strong());
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new("Yine de çıkarabilir, değiştirebilir ya da silebilirsin.")
                                .color(TEXT_MUTED),
                        );
                    });
                } else {
                    let top_pad = ((avail.y - 120.0) * 0.5).max(0.0);
                    ui.vertical_centered(|ui| {
                        ui.add_space(top_pad);
                        ui.label(RichText::new(ic::CUBE).size(44.0).color(ACCENT));
                        ui.add_space(12.0);
                        ui.label(
                            RichText::new("SA-MP Cache Viewer")
                                .size(20.0)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(if self.archive.is_some() {
                                "Arşiv boş. Dosyaları buraya sürükleyip bırakabilirsin."
                            } else {
                                "Üstten bir cache klasörü ya da IMG arşivi aç; buraya sürükleyip bırakmak da olur."
                            })
                            .color(TEXT_MUTED),
                        );
                    });
                }
            });
    }

    fn draw_3d_viewport(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, size: Vec2) {
        let now = ctx.input(|i| i.time);
        let dt = (now - self.last_frame_time).clamp(0.0, 0.1) as f32;
        self.last_frame_time = now;

        if self.config.auto_rotate {
            self.camera.yaw += dt * 0.55;
            ctx.request_repaint();
        }

        let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());

        // Camera controls, unless the button is used for editing
        let edited = self.edit_pointer(ctx, &resp, rect);
        let region = self.edit_tools_active();
        let turns = resp.dragged_by(egui::PointerButton::Primary) && !edited;
        if turns || (region && resp.dragged_by(egui::PointerButton::Secondary)) {
            let delta = resp.drag_delta();
            if ctx.input(|i| i.modifiers.shift) {
                self.camera.pan(delta.x, delta.y);
            } else {
                self.camera.orbit(-delta.x, delta.y);
            }
        }
        if (resp.dragged_by(egui::PointerButton::Secondary) && !region)
            || resp.dragged_by(egui::PointerButton::Middle)
        {
            let delta = resp.drag_delta();
            self.camera.pan(delta.x, delta.y);
        }
        if resp.hovered() {
            let scroll = ctx.input(|i| i.raw_scroll_delta.y);
            if scroll.abs() > 0.1 {
                let factor = (1.0 - scroll * 0.0018).clamp(0.7, 1.4);
                self.camera.zoom(factor);
            }
        }

        let aspect = rect.width().max(1.0) / rect.height().max(1.0);
        if resp.clicked() && self.editing_model() && !edited && !region {
            if let Some(p) = resp.interact_pointer_pos() {
                let ndc = [
                    (p.x - rect.center().x) / (rect.width() * 0.5),
                    (rect.center().y - p.y) / (rect.height() * 0.5),
                ];
                self.pick_part(ndc, aspect);
            }
        }
        let (highlight, needs_damaged) = self.edit_highlight();
        let (overlay, highlight_strength) = self.edit_overlay();

        let scene_arc = Arc::clone(&self.gl_scene);
        let camera_clone = self.camera.clone();
        let settings = RenderSettings {
            mode: self.render_mode,
            show_grid: self.config.show_grid,
            show_axes: self.config.show_axes,
            show_bbox: self.config.show_bbox,
            show_textures: self.config.show_textures,
            backface_culling: self.config.backface_culling,
            bg_preset: self.config.bg_preset,
            model_rot_deg: self.model_rot_deg,
            paint: self.config.paint,
            show_damaged: self.config.show_damaged || needs_damaged,
            highlight,
            highlight_strength,
            overlay,
            pending_screenshot: self.pending_screenshot.take(),
        };

        let callback = egui::PaintCallback {
            rect,
            callback: Arc::new(eframe::egui_glow::CallbackFn::new(move |info, painter| {
                let vp = info.viewport_in_pixels();
                if let Ok(mut scene) = scene_arc.lock() {
                    scene.paint(
                        painter.gl(),
                        vp.width_px,
                        vp.height_px,
                        vp.left_px,
                        vp.from_bottom_px,
                        &camera_clone,
                        &settings,
                    );
                }
            })),
        };
        ui.painter().add(callback);
        if let Some([x, y]) = self.dummy_marker(aspect) {
            let at = rect.center() + Vec2::new(x * rect.width() * 0.5, -y * rect.height() * 0.5);
            let painter = ui.painter_at(rect);
            painter.circle_stroke(at, 8.0, Stroke::new(2.0_f32, ACCENT));
            painter.circle_filled(at, 2.5, Color32::WHITE);
        }

        self.draw_edit_tools(ui, rect, resp.hovered());

        // Floating top-left subtle stats pill
        if let Some(ref dff) = self.loaded_dff {
            let hud_rect = egui::Rect::from_min_size(rect.min + Vec2::new(14.0, 14.0), Vec2::new(280.0, 28.0));
            let mut hud_ui = ui.new_child(egui::UiBuilder::new().max_rect(hud_rect));
            egui::Frame::NONE
                .fill(Color32::from_rgba_unmultiplied(15, 18, 24, 195))
                .stroke(Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 22)))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(egui::Margin::symmetric(10, 4))
                .show(&mut hud_ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        ui.label(
                            RichText::new(format!("{} üçgen", dff.model.total_triangles))
                                .size(11.0)
                                .color(TEXT_PRIMARY),
                        );
                        ui.label(RichText::new("·").color(TEXT_DIM));
                        ui.label(
                            RichText::new(format!("{} vertex", dff.model.total_vertices))
                                .size(11.0)
                                .color(TEXT_MUTED),
                        );
                        ui.label(RichText::new("·").color(TEXT_DIM));
                        ui.label(
                            RichText::new(format!("{} mesh", dff.model.render_meshes.len()))
                                .size(11.0)
                                .color(TEXT_MUTED),
                        );
                    });
                });
        }

        // Floating bottom-center sleek toolbar (Blender / Sketchfab style)
        let bar_w = 640.0_f32.min(rect.width() - 28.0);
        let bar_rect = egui::Rect::from_center_size(
            egui::pos2(rect.center().x, rect.max.y - 30.0),
            Vec2::new(bar_w, 36.0),
        );
        let mut bar_ui = ui.new_child(egui::UiBuilder::new().max_rect(bar_rect));
        bar_ui.centered_and_justified(|ui| {
            egui::Frame::NONE
                .fill(Color32::from_rgba_unmultiplied(18, 21, 28, 225))
                .stroke(Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 28)))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(egui::Margin::symmetric(10, 4))
                .show(ui, |ui| {
                    ui.horizontal_centered(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        for (mode, label) in [
                            (RenderMode::Textured, "Dokulu"),
                            (RenderMode::Solid, "Katı"),
                            (RenderMode::Wireframe, "Tel"),
                            (RenderMode::Normals, "Normal"),
                        ] {
                            let active = self.render_mode == mode;
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(label).size(11.5).color(if active {
                                            Color32::WHITE
                                        } else {
                                            TEXT_MUTED
                                        }),
                                    )
                                    .fill(if active {
                                        ACCENT_SOFT
                                    } else {
                                        Color32::TRANSPARENT
                                    })
                                    .corner_radius(CornerRadius::same(6)),
                                )
                                .clicked()
                            {
                                self.render_mode = mode;
                            }
                        }

                        ui.separator();

                        if icon_button(ui, ic::GRID_FOUR, "Zemin ızgarası (G)", self.config.show_grid)
                        {
                            self.config.show_grid = !self.config.show_grid;
                            self.config.save();
                        }
                        if icon_button(
                            ui,
                            ic::BOUNDING_BOX,
                            "Sınır kutusu (B)",
                            self.config.show_bbox,
                        ) {
                            self.config.show_bbox = !self.config.show_bbox;
                            self.config.save();
                        }
                        if icon_button(
                            ui,
                            ic::ARROWS_COUNTER_CLOCKWISE,
                            "Otomatik döndür (R)",
                            self.config.auto_rotate,
                        ) {
                            self.config.auto_rotate = !self.config.auto_rotate;
                            self.config.save();
                        }

                        ui.separator();

                        // Quick 90-degree upright/rotate buttons for sideways GTA skin models
                        let skin_default = self
                            .selected_id
                            .and_then(|id| self.entries.get(id))
                            .map(|e| default_rot_for_category(e.category))
                            .unwrap_or([0.0, 0.0, 0.0]);
                        for (axis, label, default_val, tip) in [
                            (0usize, "X", skin_default[0], "X ekseninde +90° döndür (X)"),
                            (1usize, "Y", skin_default[1], "Y ekseninde +90° döndür (Y)"),
                            (2usize, "Z", skin_default[2], "Z ekseninde +90° döndür (Z)"),
                        ] {
                            let rotated = (self.model_rot_deg[axis] - default_val).abs() > 0.1;
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(format!("{}°", label))
                                            .size(11.0)
                                            .color(if rotated { Color32::WHITE } else { TEXT_MUTED }),
                                    )
                                    .fill(if rotated { ACCENT_SOFT } else { Color32::TRANSPARENT })
                                    .corner_radius(CornerRadius::same(6))
                                    .min_size(Vec2::new(26.0, 26.0)),
                                )
                                .on_hover_text(tip)
                                .clicked()
                            {
                                self.model_rot_deg[axis] = (self.model_rot_deg[axis] + 90.0) % 360.0;
                            }
                        }

                        ui.separator();

                        if self.loaded_dff.as_ref().is_some_and(|d| vehicle::is_vehicle(&d.model)) {
                            let mut changed = false;
                            for (color, tip) in self
                                .config
                                .paint
                                .iter_mut()
                                .zip(["Aracın 1. rengi", "Aracın 2. rengi"])
                            {
                                changed |= ui
                                    .color_edit_button_srgb(color)
                                    .on_hover_text(tip)
                                    .changed();
                            }
                            let damaged = self.config.show_damaged;
                            if icon_button(ui, ic::WRENCH, "Hasarlı parçaları göster", damaged) {
                                self.config.show_damaged = !damaged;
                                changed = true;
                            }
                            if changed {
                                self.config.save();
                            }
                            ui.separator();
                        }

                        if icon_button(ui, ic::MAGNIFYING_GLASS_MINUS, "Uzaklaştır", false) {
                            self.camera.zoom(1.22);
                        }
                        if icon_button(ui, ic::MAGNIFYING_GLASS_PLUS, "Yakınlaştır", false) {
                            self.camera.zoom(0.82);
                        }
                        if icon_button(ui, ic::FRAME_CORNERS, "Kamerayı sığdır (F)", false) {
                            if let Some(ref dff) = self.loaded_dff {
                                self.camera
                                    .frame_bounds(dff.model.bbox_min, dff.model.bbox_max);
                            }
                        }
                    });
                });
        });

        if self.pending_screenshot.is_some() {
            ctx.request_repaint();
        }
    }

    fn draw_txd_gallery(&mut self, ui: &mut egui::Ui) {
        let Some(ref mut txd) = self.loaded_txd else {
            return;
        };

        let avail = ui.available_size();
        let top_h = (avail.y * 0.56).clamp(220.0, 560.0);

        if let Some(sel_idx) = txd.selected_tex_idx {
            if let Some(tex) = txd.archive.textures.get(sel_idx) {
                let viewer_rect =
                    egui::Rect::from_min_size(ui.cursor().min, Vec2::new(avail.x, top_h));
                ui.allocate_rect(viewer_rect, Sense::hover());

                let header_rect = egui::Rect::from_min_size(
                    viewer_rect.min,
                    Vec2::new(viewer_rect.width(), 38.0),
                );
                ui.painter()
                    .rect_filled(header_rect, CornerRadius::ZERO, Color32::from_rgb(19, 22, 28));

                let mut pending_status: Option<(String, bool)> = None;
                let mut child_ui = ui.new_child(
                    egui::UiBuilder::new().max_rect(header_rect.shrink2(Vec2::new(12.0, 4.0))),
                );
                child_ui.horizontal_centered(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "{}   {}×{} · {} · {} mipmap",
                            tex.name, tex.width, tex.height, tex.format_name, tex.mipmap_count
                        ))
                        .strong()
                        .size(12.5)
                        .color(TEXT_PRIMARY),
                    );
                    if tex.has_alpha {
                        ui.label(RichText::new("ALPHA").size(10.0).strong().color(DFF_FG));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(format!("{}  PNG Kaydet", ic::FLOPPY_DISK))
                                    .fill(BG_ELEVATED)
                                    .stroke(Stroke::new(1.0_f32, BORDER))
                                    .corner_radius(CornerRadius::same(6)),
                            )
                            .clicked()
                        {
                            if let Some(path) = rfd::FileDialog::new()
                                .set_title("Dokuyu PNG Kaydet")
                                .set_file_name(format!("{}.png", tex.name))
                                .add_filter("PNG", &["png"])
                                .save_file()
                            {
                                match save_rgba_png(&tex.rgba, tex.width, tex.height, &path) {
                                    Ok(()) => {
                                        pending_status = Some((
                                            format!("Doku kaydedildi: {}", path.display()),
                                            false,
                                        ));
                                    }
                                    Err(e) => {
                                        pending_status =
                                            Some((format!("Kaydetme hatası: {}", e), true));
                                    }
                                }
                            }
                        }
                        if ui.button("100%").clicked() {
                            txd.tex_zoom = 1.0;
                            txd.tex_pan = Vec2::ZERO;
                        }
                        if icon_button(ui, ic::MAGNIFYING_GLASS_PLUS, "Yakınlaştır", false) {
                            txd.tex_zoom = (txd.tex_zoom * 1.25).clamp(0.1, 10.0);
                        }
                        ui.label(RichText::new(format!("{:.0}%", txd.tex_zoom * 100.0)).small());
                        if icon_button(ui, ic::MAGNIFYING_GLASS_MINUS, "Uzaklaştır", false) {
                            txd.tex_zoom = (txd.tex_zoom * 0.8).clamp(0.1, 10.0);
                        }
                    });
                });
                if let Some((msg, is_err)) = pending_status {
                    self.status_message = msg;
                    self.status_is_error = is_err;
                }

                let canvas_rect = egui::Rect::from_min_max(
                    egui::pos2(viewer_rect.min.x, header_rect.max.y),
                    viewer_rect.max,
                );
                let resp = ui.interact(canvas_rect, Id::new("txd_canvas"), Sense::click_and_drag());
                if resp.dragged() {
                    txd.tex_pan += resp.drag_delta();
                }
                if resp.hovered() {
                    let s = ui.ctx().input(|i| i.raw_scroll_delta.y);
                    if s.abs() > 0.1 {
                        txd.tex_zoom = (txd.tex_zoom * (1.0 + s * 0.002)).clamp(0.1, 10.0);
                    }
                }

                let painter = ui.painter().with_clip_rect(canvas_rect);
                painter.rect_filled(canvas_rect, CornerRadius::ZERO, Color32::from_rgb(20, 23, 29));

                if let Some(Some(handle)) = txd.tex_handles.get(sel_idx) {
                    let nat = Vec2::new(tex.width as f32, tex.height as f32);
                    let fit = ((canvas_rect.width() - 36.0) / nat.x.max(1.0))
                        .min((canvas_rect.height() - 36.0) / nat.y.max(1.0))
                        .min(4.0);
                    let draw_size = nat * fit * txd.tex_zoom;
                    let draw_rect =
                        egui::Rect::from_center_size(canvas_rect.center() + txd.tex_pan, draw_size);

                    draw_checkerboard(&painter, draw_rect.intersect(canvas_rect), 12.0);
                    painter.image(
                        handle.id(),
                        draw_rect,
                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );
                    painter.rect_stroke(
                        draw_rect,
                        CornerRadius::ZERO,
                        Stroke::new(1.0_f32, BORDER),
                        egui::StrokeKind::Outside,
                    );
                }
            }
        }

        ui.separator();

        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_space(6.0);
                let card_w = 150.0;
                let cols = ((ui.available_width() / (card_w + 10.0)).floor() as usize).max(1);
                let count = txd.archive.textures.len();
                let mut new_sel = None;

                egui::Grid::new("txd_thumb_grid")
                    .spacing([10.0, 10.0])
                    .show(ui, |ui| {
                        for idx in 0..count {
                            let tex = &txd.archive.textures[idx];
                            let selected = txd.selected_tex_idx == Some(idx);

                            let frame_resp = egui::Frame::NONE
                                .fill(if selected { BG_SELECTED } else { BG_PANEL })
                                .stroke(Stroke::new(
                                    if selected { 1.5_f32 } else { 1.0_f32 },
                                    if selected { ACCENT } else { BORDER },
                                ))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(egui::Margin::same(6))
                                .show(ui, |ui| {
                                    ui.set_width(card_w - 12.0);
                                    ui.vertical_centered(|ui| {
                                        let thumb_rect = ui.allocate_exact_size(
                                            Vec2::new(card_w - 20.0, 88.0),
                                            Sense::click(),
                                        );
                                        draw_checkerboard(ui.painter(), thumb_rect.0, 8.0);
                                        if let Some(Some(handle)) = txd.tex_handles.get(idx) {
                                            ui.painter().image(
                                                handle.id(),
                                                thumb_rect.0,
                                                egui::Rect::from_min_max(
                                                    egui::pos2(0.0, 0.0),
                                                    egui::pos2(1.0, 1.0),
                                                ),
                                                Color32::WHITE,
                                            );
                                        }
                                        if thumb_rect.1.clicked() {
                                            new_sel = Some(idx);
                                        }
                                        ui.add_space(4.0);
                                        ui.label(
                                            RichText::new(&tex.name)
                                                .size(11.5)
                                                .strong()
                                                .color(TEXT_PRIMARY),
                                        );
                                        ui.label(
                                            RichText::new(format!(
                                                "{}×{} · {}",
                                                tex.width, tex.height, tex.format_name
                                            ))
                                            .size(10.0)
                                            .color(TEXT_MUTED),
                                        );
                                    });
                                });

                            if frame_resp.response.interact(Sense::click()).clicked() {
                                new_sel = Some(idx);
                            }

                            if (idx + 1) % cols == 0 {
                                ui.end_row();
                            }
                        }
                    });

                if let Some(idx) = new_sel {
                    txd.selected_tex_idx = Some(idx);
                    txd.tex_zoom = 1.0;
                    txd.tex_pan = Vec2::ZERO;
                }
            });
    }

    fn draw_status_bar(&self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("status_bar")
            .exact_height(26.0)
            .frame(
                egui::Frame::NONE
                    .fill(Color32::from_rgb(16, 18, 24))
                    .stroke(Stroke::new(1.0_f32, BORDER))
                    .inner_margin(egui::Margin::symmetric(14, 4)),
            )
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    let color = if self.status_is_error {
                        DANGER
                    } else {
                        TEXT_MUTED
                    };
                    ui.label(RichText::new(&self.status_message).size(11.0).color(color));
                    let hint = if self.collision_active() {
                        "Sol: Seç / Döndür  ·  Ctrl+Sol: Ekle  ·  Sağ: Döndür  ·  Orta: Kaydır  ·  Tekerlek: Zoom"
                    } else if self.region_active() {
                        "Sol: Seç  ·  Ctrl+Sol: Çıkar  ·  Sağ: Döndür  ·  Orta: Kaydır  ·  Tekerlek: Zoom"
                    } else if self.loaded_dff.is_some() {
                        "Sol: Döndür  ·  Sağ/Shift+Sol: Kaydır  ·  Tekerlek: Zoom  ·  F: Sığdır"
                    } else if self.loaded_txd.is_some() {
                        "Sürükle: Kaydır  ·  Tekerlek: Zoom"
                    } else {
                        ""
                    };
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(hint).size(10.5).color(TEXT_DIM));
                    });
                });
            });
    }

    fn draw_ai_modal(&mut self, ctx: &egui::Context) {
        if !self.ai_modal_open {
            return;
        }
        let mut open = self.ai_modal_open;
        egui::Window::new(format!("{}  Yerel AI Arama & Etiketleme", ic::SPARKLE))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(390.0)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;

                ui.label(
                    RichText::new(
                        "Dosya adları rastgele hash olduğundan, modellerin 3D önizlemesi ve yapısından otomatik kategori/renk/AI etiketi üretilir.",
                    )
                    .size(11.5)
                    .color(TEXT_MUTED),
                );

                ui.separator();

                ui.checkbox(
                    &mut self.ai_use_ollama,
                    RichText::new("Gerçek Vision AI kullan (Ollama — offline, ücretsiz)")
                        .size(12.0),
                );

                if self.ai_use_ollama {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Adres:").small().color(TEXT_MUTED));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.ai_endpoint)
                                .desired_width(190.0)
                                .font(FontId::proportional(11.5)),
                        );
                        if ui.button("Kontrol Et").clicked() {
                            match probe_ollama_models(&self.ai_endpoint) {
                                Ok(models) => {
                                    if models.is_empty() {
                                        self.ai_ollama_status =
                                            "Ollama açık ama model kurulu değil.".to_string();
                                    } else {
                                        self.ai_ollama_status =
                                            format!("{} model bulundu.", models.len());
                                        // Prefer a vision model if present
                                        let preferred = models
                                            .iter()
                                            .find(|m| {
                                                let l = m.to_ascii_lowercase();
                                                l.contains("llava")
                                                    || l.contains("moondream")
                                                    || l.contains("vision")
                                                    || l.contains("vl")
                                                    || l.contains("minicpm")
                                            })
                                            .cloned()
                                            .unwrap_or_else(|| models[0].clone());
                                        self.ai_selected_model = preferred;
                                    }
                                    self.ai_ollama_models = models;
                                }
                                Err(e) => {
                                    self.ai_ollama_models.clear();
                                    self.ai_ollama_status = e;
                                }
                            }
                        }
                    });
                    if !self.ai_ollama_models.is_empty() {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Model:").small().color(TEXT_MUTED));
                            egui::ComboBox::from_id_salt("ollama_model_pick")
                                .selected_text(&self.ai_selected_model)
                                .width(200.0)
                                .show_ui(ui, |ui| {
                                    for m in self.ai_ollama_models.clone() {
                                        if ui
                                            .selectable_label(self.ai_selected_model == m, &m)
                                            .clicked()
                                        {
                                            self.ai_selected_model = m;
                                        }
                                    }
                                });
                        });
                    }
                    ui.label(
                        RichText::new(&self.ai_ollama_status)
                            .small()
                            .color(TEXT_DIM),
                    );
                } else {
                    ui.label(
                        RichText::new(
                            "• Hızlı mod (kurulum gerektirmez): Her DFF modelinin 3D thumbnail'ini analiz eder; baskın renk + kategori + semantik eş anlamlı sözlükle arama yapar.\n• Örnek: \"fbi\", \"polis\", \"siyah skin\", \"yeşil çete\", \"kırmızı araç\", \"silah\"",
                        )
                        .size(11.0)
                        .color(TEXT_DIM),
                    );
                }

                ui.separator();

                let indexed_ai = self.ai_store.records.len();
                let total_dff = self.entries.iter().filter(|e| e.kind == FileKind::Dff).count();
                ui.label(
                    RichText::new(format!("Önbellekteki AI/Renk kaydı: {} / {} DFF", indexed_ai, total_dff))
                        .small()
                        .color(TEXT_MUTED),
                );

                if self.ai_running {
                    let frac = if self.ai_total > 0 {
                        self.ai_done as f32 / self.ai_total as f32
                    } else {
                        0.0
                    };
                    ui.add(
                        egui::ProgressBar::new(frac)
                            .animate(true)
                            .text(format!("{} / {}", self.ai_done, self.ai_total)),
                    );
                    if ui.button("Durdur").clicked() {
                        self.ai_cancel
                            .store(true, std::sync::atomic::Ordering::Relaxed);
                        self.ai_running = false;
                        self.ai_rx = None;
                        if let Some(ref folder) = self.location {
                            self.ai_store.save(folder);
                        }
                    }
                } else {
                    ui.horizontal(|ui| {
                        let can_start = !self.entries.is_empty()
                            && (!self.ai_use_ollama || !self.ai_selected_model.is_empty());
                        if ui
                            .add_enabled(
                                can_start,
                                egui::Button::new(format!("{}  İndekslemeyi Başlat", ic::PLAY))
                                    .fill(ACCENT_SOFT)
                                    .stroke(Stroke::new(1.0_f32, ACCENT)),
                            )
                            .clicked()
                        {
                            self.start_ai_indexing();
                        }
                    });
                }
            });
        self.ai_modal_open = open;
    }

    fn draw_help_modal(&mut self, ctx: &egui::Context) {
        if !self.show_help_modal {
            return;
        }
        let mut open = self.show_help_modal;
        egui::Window::new("Klavye Kısayolları")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                egui::Grid::new("help_grid")
                    .num_columns(2)
                    .spacing([20.0, 7.0])
                    .striped(true)
                    .show(ui, |ui| {
                        kv_row(ui, "Ctrl + O", "Klasör aç");
                        kv_row(ui, "Ctrl + Shift + O", "IMG arşivi aç");
                        kv_row(ui, "Ctrl + S / Ctrl + Shift + S", "Arşivi kaydet / farklı kaydet");
                        kv_row(ui, "Ctrl + A", "Arşivde listelenenlerin hepsini seç");
                        kv_row(ui, "Ctrl / Shift + Tık", "Arşivde birden çok kayıt seç");
                        kv_row(ui, "F2 / Delete", "Kaydı yeniden adlandır / sil");
                        kv_row(ui, "Ctrl + F", "Arama kutusuna odaklan");
                        kv_row(ui, "↑ / ↓ (J / K)", "Listede önceki / sonraki dosya");
                        kv_row(ui, "Sol Tık Sürükle", "Kamerayı döndür (Orbit)");
                        kv_row(ui, "Sağ / Orta / Shift+Sol", "Kamerayı kaydır (Pan)");
                        kv_row(ui, "Sağ Tık Sürükle (Bölge)", "Bölge düzenlerken kamerayı döndür");
                        kv_row(ui, "Fare Tekerleği", "Yakınlaştır / Uzaklaştır");
                        kv_row(ui, "F / Home", "Kamerayı modele sığdır");
                        kv_row(ui, "W", "Tel kafes modunu değiştir");
                        kv_row(ui, "T", "Dokuları aç / kapat");
                        kv_row(ui, "G", "Zemin ızgarasını aç / kapat");
                        kv_row(ui, "B", "Sınır kutusunu aç / kapat");
                        kv_row(ui, "X / Y / Z", "Modeli 90° döndür (dikleştir)");
                        kv_row(ui, "0", "Model dönüşünü sıfırla");
                        kv_row(ui, "R", "Otomatik döndürme");
                        kv_row(ui, "S", "Favorilere ekle / çıkar");
                    });
            });
        self.show_help_modal = open;
    }

    fn frame(&mut self, ctx: &egui::Context) {
        self.poll_background_tasks(ctx);
        self.guard_close(ctx);
        self.handle_dropped_files(ctx);
        self.handle_shortcuts(ctx);
        self.draw_top_bar(ctx);
        self.draw_archive_bar(ctx);
        self.draw_status_bar(ctx);
        self.draw_sidebar(ctx);
        self.draw_inspector(ctx);
        self.draw_center_viewport(ctx);
        self.finish_edit(ctx);
        self.draw_ai_modal(ctx);
        self.draw_help_modal(ctx);
        self.draw_dialog(ctx);
    }
}

impl eframe::App for SampCacheApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.frame(ctx);
    }
}

/// The standard bordered button of the top bars and dialogs.
fn bar_button(ui: &mut egui::Ui, text: &str, primary: bool) -> egui::Response {
    let (fill, border) = if primary {
        (ACCENT_SOFT, ACCENT)
    } else {
        (BG_ELEVATED, BORDER)
    };
    ui.add(
        egui::Button::new(RichText::new(text).size(12.5))
            .fill(fill)
            .stroke(Stroke::new(1.0_f32, border))
            .corner_radius(CornerRadius::same(6))
            .min_size(Vec2::new(30.0, 30.0)),
    )
}

fn section_header(ui: &mut egui::Ui, title: &str) {
    ui.label(
        RichText::new(title)
            .size(10.0)
            .strong()
            .color(TEXT_DIM),
    );
    ui.add_space(4.0);
}

fn kv_row(ui: &mut egui::Ui, k: &str, v: &str) {
    ui.label(RichText::new(k).size(11.5).color(TEXT_MUTED));
    ui.label(RichText::new(v).size(11.5).color(TEXT_PRIMARY));
    ui.end_row();
}

fn icon_button(ui: &mut egui::Ui, icon: &str, tooltip: &str, active: bool) -> bool {
    let fg = if active { Color32::WHITE } else { TEXT_MUTED };
    let bg = if active {
        ACCENT_SOFT
    } else {
        Color32::TRANSPARENT
    };
    let border = if active {
        Stroke::new(1.0_f32, ACCENT)
    } else {
        Stroke::NONE
    };
    ui.add(
        egui::Button::new(RichText::new(icon).size(15.5).color(fg))
            .fill(bg)
            .stroke(border)
            .corner_radius(CornerRadius::same(6))
            .min_size(Vec2::new(28.0, 28.0)),
    )
    .on_hover_text(tooltip)
    .clicked()
}

fn draw_chunk_node(ui: &mut egui::Ui, node: &ChunkNode) {
    let title = format!(
        "{} (0x{:X}) · {} B",
        node.name, node.chunk_type, node.size
    );
    if node.children.is_empty() {
        ui.label(RichText::new(title).size(11.0).color(TEXT_MUTED));
    } else {
        egui::CollapsingHeader::new(RichText::new(title).size(11.0).color(TEXT_PRIMARY))
            .id_salt(("chunk", node.offset, node.chunk_type))
            .default_open(node.chunk_type == 0x0010 || node.chunk_type == 0x0016)
            .show(ui, |ui| {
                for child in &node.children {
                    draw_chunk_node(ui, child);
                }
            });
    }
}

fn draw_checkerboard(painter: &egui::Painter, rect: egui::Rect, tile: f32) {
    if rect.width() <= 0.0 || rect.height() <= 0.0 {
        return;
    }
    let c1 = Color32::from_rgb(52, 56, 65);
    let c2 = Color32::from_rgb(38, 41, 48);
    let p = painter.with_clip_rect(rect);
    p.rect_filled(rect, CornerRadius::ZERO, c2);
    let cols = (rect.width() / tile).ceil() as i32;
    let rows = (rect.height() / tile).ceil() as i32;
    for r in 0..rows {
        for c in 0..cols {
            if (r + c) % 2 == 0 {
                let x = rect.min.x + c as f32 * tile;
                let y = rect.min.y + r as f32 * tile;
                p.rect_filled(
                    egui::Rect::from_min_size(egui::pos2(x, y), Vec2::splat(tile)),
                    CornerRadius::ZERO,
                    c1,
                );
            }
        }
    }
}

fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    // Load crisp Windows Segoe UI font if available for clean Turkish typography
    let segoe_path = r"C:\Windows\Fonts\segoeui.ttf";
    if let Ok(bytes) = std::fs::read(segoe_path) {
        fonts
            .font_data
            .insert("segoe_ui".to_owned(), FontData::from_owned(bytes).into());
        if let Some(fam) = fonts.families.get_mut(&FontFamily::Proportional) {
            fam.insert(0, "segoe_ui".to_owned());
        }
    }

    // Add Phosphor vector icon font
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);

    ctx.set_fonts(fonts);
}

fn apply_studio_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.override_text_color = Some(TEXT_PRIMARY);
    visuals.panel_fill = BG_PANEL;
    visuals.window_fill = BG_PANEL;
    visuals.extreme_bg_color = BG_APP;
    visuals.widgets.noninteractive.bg_fill = BG_PANEL;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    visuals.widgets.inactive.bg_fill = BG_ELEVATED;
    visuals.widgets.inactive.weak_bg_fill = BG_ELEVATED;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(52, 59, 72));
    visuals.widgets.inactive.corner_radius = CornerRadius::same(6);
    visuals.widgets.hovered.bg_fill = BG_HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(72, 82, 100));
    visuals.widgets.hovered.corner_radius = CornerRadius::same(6);
    visuals.widgets.active.bg_fill = ACCENT_SOFT;
    visuals.widgets.active.corner_radius = CornerRadius::same(6);
    visuals.selection.bg_fill = ACCENT_SOFT;
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT);
    visuals.window_corner_radius = CornerRadius::same(10);
    visuals.window_stroke = Stroke::new(1.0_f32, BORDER);
    visuals.menu_corner_radius = CornerRadius::same(10);
    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.button_padding = Vec2::new(8.0, 5.0);
    style.spacing.item_spacing = Vec2::new(6.0, 6.0);
    style.spacing.menu_margin = egui::Margin::same(6);
    ctx.set_style(style);
}
