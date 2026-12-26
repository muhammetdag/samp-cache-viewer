//! IMG archive editing: toolbar, dialogs, drag & drop and the unsaved-changes guard.
//!
//! Edits happen in memory (`archive::Archive`) and reach the disk only through "Kaydet".

use super::*;
use crate::archive::Imported;

/// What to do once unsaved changes are dealt with.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Pending {
    Open(PathBuf),
    NewArchive,
    Quit,
}

pub(super) enum Dialog {
    Error(String),
    Unsaved(Pending),
    Rename {
        id: u64,
        name: String,
        error: Option<String>,
    },
    Overwrite {
        plan: Vec<(u64, PathBuf)>,
        existing: usize,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EditAction {
    Save,
    SaveAs,
    Add,
    Replace,
    Extract,
    Rename,
    Delete,
}

#[derive(PartialEq)]
enum Choice {
    Accept,
    Discard,
    Cancel,
}

impl SampCacheApp {
    fn is_dirty(&self) -> bool {
        self.archive.as_ref().is_some_and(|a| a.dirty)
    }

    /// Opens or closes something, asking first when that would lose edits.
    pub(super) fn request(&mut self, pending: Pending, ctx: &egui::Context) {
        if self.is_dirty() {
            self.dialog = Some(Dialog::Unsaved(pending));
        } else {
            self.proceed(pending, ctx);
        }
    }

    fn proceed(&mut self, pending: Pending, ctx: &egui::Context) {
        match pending {
            Pending::Open(path) => self.open_location(path),
            Pending::NewArchive => {
                self.install(None, Some(Archive::default()), Vec::new());
                self.set_status(
                    "Yeni arşiv hazır. Dosyaları \"Ekle\" ile ya da sürükleyip bırakarak ekle.",
                    false,
                );
            }
            Pending::Quit => {
                self.allow_close = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    pub(super) fn open_archive_dialog(&mut self, ctx: &egui::Context) {
        let mut dialog = rfd::FileDialog::new()
            .set_title("IMG Arşivi Seç")
            .add_filter("GTA SA IMG arşivi", &["img"]);
        if let Some(dir) = self.location_dir() {
            dialog = dialog.set_directory(dir);
        }
        if let Some(path) = dialog.pick_file() {
            self.request(Pending::Open(path), ctx);
        }
    }

    /// Marked entries that are visible in the list. Whatever the search hides is never edited.
    pub(super) fn targets(&self) -> Vec<u64> {
        if self.marked.is_empty() {
            return Vec::new();
        }
        self.filtered_ids
            .iter()
            .filter_map(|&i| self.entries[i].archive_id)
            .filter(|id| self.marked.contains(id))
            .collect()
    }

    /// Selects a single entry for both preview and editing.
    pub(super) fn focus_entry(&mut self, id: usize) {
        self.mark_only(id);
        self.select_entry(id);
    }

    pub(super) fn mark_only(&mut self, id: usize) {
        let archive_id = self.entries.get(id).and_then(|e| e.archive_id);
        self.marked = archive_id.into_iter().collect();
        self.mark_anchor = archive_id;
    }

    pub(super) fn click_entry(&mut self, id: usize, modifiers: egui::Modifiers) {
        let Some(archive_id) = self.entries[id].archive_id else {
            self.select_entry(id);
            return;
        };
        if modifiers.shift {
            let row_of = |aid: Option<u64>| {
                self.filtered_ids
                    .iter()
                    .position(|&i| aid.is_some() && self.entries[i].archive_id == aid)
            };
            let to = row_of(Some(archive_id)).unwrap_or(0);
            let from = row_of(self.mark_anchor).unwrap_or(to);
            self.marked = self.filtered_ids[from.min(to)..=from.max(to)]
                .iter()
                .filter_map(|&i| self.entries[i].archive_id)
                .collect();
            self.select_entry(id);
        } else if modifiers.command {
            self.mark_anchor = Some(archive_id);
            if !self.marked.remove(&archive_id) {
                self.marked.insert(archive_id);
                self.select_entry(id);
            }
        } else {
            self.focus_entry(id);
        }
    }

    pub(super) fn mark_all_visible(&mut self) {
        self.marked = self
            .filtered_ids
            .iter()
            .filter_map(|&i| self.entries[i].archive_id)
            .collect();
    }

    pub(super) fn run_edit(&mut self, action: EditAction) {
        if self.archive.is_none() {
            return;
        }
        let targets = self.targets();
        match action {
            EditAction::Save => {
                self.save_archive();
            }
            EditAction::SaveAs => {
                self.save_archive_as();
            }
            EditAction::Add => {
                let picked = rfd::FileDialog::new()
                    .set_title("Arşive Eklenecek Dosyalar")
                    .add_filter("Oyun dosyaları", &["dff", "txd", "col", "ifp", "ipl", "dat"])
                    .add_filter("Tüm dosyalar", &["*"])
                    .pick_files();
                if let Some(paths) = picked {
                    self.import_files(&paths);
                }
            }
            EditAction::Replace => {
                if let [id] = targets[..] {
                    let picked = rfd::FileDialog::new()
                        .set_title("Yerine Konacak Dosya (kaydın adı değişmez)")
                        .pick_file();
                    if let Some(path) = picked {
                        self.replace_entry(id, &path);
                    }
                }
            }
            EditAction::Extract => {
                if !targets.is_empty() {
                    let picked = rfd::FileDialog::new()
                        .set_title("Çıkarılacağı Klasör")
                        .pick_folder();
                    if let Some(dir) = picked {
                        self.extract_entries(&targets, &dir);
                    }
                }
            }
            EditAction::Rename => {
                if let [id] = targets[..] {
                    if let Some(e) = self.archive.as_ref().and_then(|a| a.get(id)) {
                        self.dialog = Some(Dialog::Rename {
                            id,
                            name: e.name.clone(),
                            error: None,
                        });
                    }
                }
            }
            EditAction::Delete => self.delete_entries(&targets),
        }
    }

    /// Returns whether everything is on disk afterwards.
    fn save_archive(&mut self) -> bool {
        match self.archive.as_ref().and_then(|a| a.path.clone()) {
            Some(path) => self.save_archive_to(&path),
            None => self.save_archive_as(),
        }
    }

    fn save_archive_as(&mut self) -> bool {
        let mut dialog = rfd::FileDialog::new()
            .set_title("Arşivi Farklı Kaydet")
            .add_filter("GTA SA IMG arşivi", &["img"]);
        let current = self.archive.as_ref().and_then(|a| a.path.clone());
        let name = current
            .as_deref()
            .and_then(Path::file_name)
            .map_or("yeni.img".into(), |n| n.to_string_lossy());
        dialog = dialog.set_file_name(name);
        if let Some(dir) = current.as_deref().and_then(Path::parent) {
            dialog = dialog.set_directory(dir);
        }
        match dialog.save_file() {
            Some(path) => self.save_archive_to(&path),
            None => false,
        }
    }

    fn save_archive_to(&mut self, path: &Path) -> bool {
        let Some(archive) = self.archive.as_mut() else {
            return false;
        };
        match archive.save(path) {
            Ok(backup) => {
                self.archive_note = match backup {
                    Some(b) => format!("Kaydedildi. Orijinalin yedeği: {}", b.display()),
                    None => "Kaydedildi.".to_string(),
                };
                if self.location.as_deref() != Some(path) {
                    self.location = Some(path.to_path_buf());
                    self.config.push_recent(&path.to_string_lossy());
                    self.ai_store.save(path);
                }
                self.sync_entries();
                true
            }
            Err(e) => {
                self.dialog = Some(Dialog::Error(e));
                false
            }
        }
    }

    pub(super) fn import_files(&mut self, paths: &[PathBuf]) {
        let Some(archive) = self.archive.as_mut() else {
            return;
        };
        let (mut added, mut replaced, mut errors) = (0, 0, Vec::new());
        let mut touched = Vec::new();
        for path in paths {
            match archive.import(path) {
                Ok(kind) => {
                    match kind {
                        Imported::Added => added += 1,
                        Imported::Replaced => replaced += 1,
                    }
                    if let Some(name) = path.file_name() {
                        touched.push(name.to_string_lossy().to_lowercase());
                    }
                }
                Err(e) => errors.push(e),
            }
        }
        if !touched.is_empty() {
            for name in &touched {
                self.forget_colors(name);
            }
            self.archive_note = format!("{added} dosya eklendi, {replaced} dosya değiştirildi.");
            self.sync_entries();
            let first = self.entries.iter().find(|e| e.name_lower == touched[0]);
            if let Some(id) = first.map(|e| e.id) {
                self.focus_entry(id);
                self.marked = self
                    .entries
                    .iter()
                    .filter(|e| touched.contains(&e.name_lower))
                    .filter_map(|e| e.archive_id)
                    .collect();
                self.scroll_to_selected = Some(1);
            }
        }
        if !errors.is_empty() {
            let more = errors.len().saturating_sub(8);
            errors.truncate(8);
            if more > 0 {
                errors.push(format!("... ve {more} dosya daha"));
            }
            self.dialog = Some(Dialog::Error(format!(
                "Eklenemeyen dosyalar:\n{}",
                errors.join("\n")
            )));
        }
    }

    fn replace_entry(&mut self, id: u64, path: &Path) {
        let Some(archive) = self.archive.as_mut() else {
            return;
        };
        let row = archive.entries.iter().position(|e| e.id == id);
        match (archive.replace(id, path), row) {
            (Ok(()), Some(row)) => {
                let name = archive.entries[row].name.clone();
                self.forget_colors(&name.to_lowercase());
                self.archive_note = format!("{name} değiştirildi.");
                self.sync_entries();
                self.focus_entry(row);
            }
            (Err(e), _) => self.dialog = Some(Dialog::Error(e)),
            _ => {}
        }
    }

    /// Colors were computed from the old content; hand-written tags stay.
    pub(super) fn forget_colors(&mut self, name_lower: &str) {
        for (name, record) in &mut self.ai_store.records {
            if name.to_lowercase() == name_lower {
                record.colors.clear();
            }
        }
    }

    fn extract_entries(&mut self, ids: &[u64], dir: &Path) {
        let Some(archive) = self.archive.as_ref() else {
            return;
        };
        let plan = archive.extract_plan(&ids.iter().copied().collect(), dir);
        let existing = plan.iter().filter(|(_, p)| p.exists()).count();
        if existing > 0 {
            self.dialog = Some(Dialog::Overwrite { plan, existing });
        } else {
            self.run_extract(&plan);
        }
    }

    fn run_extract(&mut self, plan: &[(u64, PathBuf)]) {
        let Some(archive) = self.archive.as_ref() else {
            return;
        };
        match archive.extract(plan) {
            Ok(n) => {
                let dir = plan.first().and_then(|(_, p)| p.parent());
                self.archive_note = format!(
                    "{n} dosya çıkarıldı: {}",
                    dir.unwrap_or(Path::new("")).display()
                );
            }
            Err(e) => self.dialog = Some(Dialog::Error(e)),
        }
    }

    fn delete_entries(&mut self, ids: &[u64]) {
        let Some(archive) = self.archive.as_mut() else {
            return;
        };
        let removed = archive.remove(&ids.iter().copied().collect());
        if removed > 0 {
            self.archive_note =
                format!("{removed} kayıt listeden silindi. Kaydedene kadar dosya değişmez.");
            self.sync_entries();
        }
    }

    /// Rebuilds the list after an edit. Entries whose content is unchanged keep their index data,
    /// and the current preview stays open when possible.
    pub(super) fn sync_entries(&mut self) {
        let Some(archive) = self.archive.as_ref() else {
            return;
        };
        let mut entries = archive_entries(archive);
        let new_pos: HashMap<u64, usize> = archive
            .entries
            .iter()
            .enumerate()
            .map(|(i, e)| (e.id, i))
            .collect();
        let old = std::mem::take(&mut self.entries);
        let remap = |i: usize| {
            let id = old.get(i)?.archive_id?;
            new_pos.get(&id).copied()
        };
        let old_row = self
            .selected_id
            .and_then(|id| self.filtered_ids.iter().position(|&i| i == id));

        for (i, o) in old.iter().enumerate() {
            let Some(e) = remap(i).map(|n| &mut entries[n]) else {
                continue;
            };
            if o.indexed && o.parse_error.is_none() && o.kind == e.kind {
                *e = CacheEntry {
                    id: e.id,
                    name: e.name.clone(),
                    name_lower: e.name_lower.clone(),
                    stem: e.stem.clone(),
                    path: e.path.clone(),
                    source: e.source.clone(),
                    archive_id: e.archive_id,
                    size_bytes: e.size_bytes,
                    best_txd_id: None,
                    ..o.clone()
                };
            }
        }
        self.cache_index.clear();
        for e in entries.iter().filter(|e| e.indexed) {
            self.cache_index.insert_entry(e);
        }

        // Loaded previews refer to entries by position. One that lost a TXD is loaded again.
        let mut loaded = None;
        if let Some(d) = self.loaded_dff.as_mut() {
            let txds: Vec<usize> = d.loaded_txd_ids.iter().filter_map(|&i| remap(i)).collect();
            if let Some(n) = remap(d.entry_id).filter(|_| txds.len() == d.loaded_txd_ids.len()) {
                d.entry_id = n;
                d.loaded_txd_ids = txds;
                loaded = Some((n, FileKind::Dff));
            }
        } else if let Some(t) = self.loaded_txd.as_mut() {
            if let Some(n) = remap(t.entry_id) {
                t.entry_id = n;
                loaded = Some((n, FileKind::Txd));
            }
        }
        let selected = self.selected_id.and_then(remap);

        self.marked.retain(|id| new_pos.contains_key(id));
        self.entries = entries;
        self.selected_id = selected;
        self.pending_load = None;
        self.refresh_filter();

        match selected {
            Some(n) if self.loading_entry_id.is_none() && loaded == Some((n, self.entries[n].kind)) => {
                self.refresh_relations(n);
            }
            Some(n) => self.select_entry(n),
            None => {
                self.clear_preview();
                let last = self.filtered_ids.len().saturating_sub(1);
                let next = old_row.and_then(|r| self.filtered_ids.get(r.min(last)).copied());
                if let Some(n) = next {
                    self.focus_entry(n);
                }
            }
        }
        self.start_indexing(true);
    }

    pub(super) fn draw_archive_bar(&mut self, ctx: &egui::Context) {
        let Some(archive) = self.archive.as_ref() else {
            return;
        };
        let title = archive
            .path
            .as_deref()
            .and_then(Path::file_name)
            .map_or("Yeni arşiv".into(), |n| n.to_string_lossy())
            .to_string();
        let stats = format!(
            "{} kayıt · {}",
            archive.entries.len(),
            format_bytes(archive.total_size())
        );
        let (dirty, empty) = (archive.dirty, archive.entries.is_empty());
        let count = self.targets().len();
        let mut action = None;

        egui::TopBottomPanel::top("archive_bar")
            .exact_height(42.0)
            .frame(
                egui::Frame::NONE
                    .fill(BG_APP)
                    .stroke(Stroke::new(1.0_f32, BORDER))
                    .inner_margin(egui::Margin::symmetric(14, 5)),
            )
            .show(ctx, |ui| {
                let compact = ui.available_width() < 1250.0;
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.label(RichText::new(ic::FILE_ARCHIVE).size(16.0).color(TXD_FG));
                    ui.label(RichText::new(title).size(12.5).strong());
                    ui.label(RichText::new(stats).size(11.0).color(TEXT_MUTED));
                    if dirty {
                        ui.label(RichText::new("● Kaydedilmedi").size(11.0).color(WARNING));
                    }
                    ui.separator();

                    let mut button = |ui: &mut egui::Ui, a, icon: &str, label: &str, tip: &str, on| {
                        let text = if compact {
                            icon.to_string()
                        } else {
                            format!("{icon}  {label}")
                        };
                        let tip = if compact {
                            format!("{label} — {tip}")
                        } else {
                            tip.to_string()
                        };
                        let resp = ui.add_enabled_ui(on, |ui| bar_button(ui, &text, a == EditAction::Save && on));
                        if resp.inner.on_hover_text(&tip).on_disabled_hover_text(&tip).clicked() {
                            action = Some(a);
                        }
                    };
                    button(ui, EditAction::Save, ic::FLOPPY_DISK, "Kaydet", "Değişiklikleri arşive yaz (Ctrl+S)", dirty);
                    button(ui, EditAction::SaveAs, ic::COPY, "Farklı Kaydet", "Yeni bir .img dosyasına yaz (Ctrl+Shift+S)", !empty);
                    ui.separator();
                    button(ui, EditAction::Add, ic::FILE_PLUS, "Ekle", "Dosya ekle; aynı adlı kayıt değiştirilir", true);
                    button(ui, EditAction::Replace, ic::SWAP, "Değiştir", "Seçili kaydın içeriğini başka dosyayla değiştir", count == 1);
                    button(ui, EditAction::Extract, ic::DOWNLOAD_SIMPLE, "Çıkar", "Seçilenleri bir klasöre çıkar", count > 0);
                    button(ui, EditAction::Rename, ic::PENCIL_SIMPLE, "Ad Değiştir", "Seçili kaydı yeniden adlandır (F2)", count == 1);
                    button(ui, EditAction::Delete, ic::TRASH, "Sil", "Seçilenleri arşivden sil (Delete)", count > 0);

                    if count > 1 {
                        ui.label(RichText::new(format!("{count} seçili")).size(11.0).color(ACCENT));
                    }
                    if !self.archive_note.is_empty() {
                        ui.add(
                            egui::Label::new(RichText::new(&self.archive_note).size(11.0).color(TEXT_MUTED))
                                .truncate(),
                        )
                        .on_hover_text(&self.archive_note);
                    }
                });
            });
        if let Some(a) = action {
            self.run_edit(a);
        }
    }

    pub(super) fn draw_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.dialog.take() else {
            return;
        };
        let mut choice = None;
        let modal = egui::Modal::new(Id::new("archive_dialog")).show(ctx, |ui| {
            ui.set_width(400.0);
            ui.spacing_mut().item_spacing.y = 10.0;
            let (accept, discard) = match &mut dialog {
                Dialog::Error(text) => {
                    ui.label(RichText::new("İşlem tamamlanamadı").size(15.0).strong());
                    ui.label(text.as_str());
                    ("Tamam", None)
                }
                Dialog::Unsaved(_) => {
                    ui.label(RichText::new("Kaydedilmemiş değişiklikler var").size(15.0).strong());
                    ui.label("Devam etmeden önce arşiv kaydedilsin mi?");
                    ("Kaydet", Some("Kaydetme"))
                }
                Dialog::Rename { name, error, .. } => {
                    ui.label(RichText::new("Yeniden adlandır").size(15.0).strong());
                    let field = ui.add(
                        egui::TextEdit::singleline(name)
                            .desired_width(f32::INFINITY)
                            .margin(egui::Margin::symmetric(8, 6)),
                    );
                    if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        choice = Some(Choice::Accept);
                    } else if ui.memory(|m| m.focused().is_none()) {
                        field.request_focus();
                    }
                    if let Some(e) = error {
                        ui.colored_label(DANGER, e.as_str());
                    }
                    ("Değiştir", None)
                }
                Dialog::Overwrite { existing, .. } => {
                    ui.label(RichText::new("Dosyaların üzerine yazılsın mı?").size(15.0).strong());
                    ui.label(format!("Klasörde aynı adlı {existing} dosya zaten var."));
                    ("Üzerine Yaz", None)
                }
            };
            let only_ok = matches!(dialog, Dialog::Error(_));
            ui.horizontal(|ui| {
                if bar_button(ui, accept, true).clicked() {
                    choice = Some(Choice::Accept);
                }
                if let Some(label) = discard {
                    if bar_button(ui, label, false).clicked() {
                        choice = Some(Choice::Discard);
                    }
                }
                if !only_ok && bar_button(ui, "Vazgeç", false).clicked() {
                    choice = Some(Choice::Cancel);
                }
            });
        });
        if choice.is_none() && modal.should_close() {
            choice = Some(Choice::Cancel);
        }

        match (choice, dialog) {
            (None, open) => self.dialog = Some(open),
            (Some(Choice::Cancel), _) | (_, Dialog::Error(_)) => {}
            (Some(choice), Dialog::Unsaved(pending)) => {
                // A failed or cancelled save must not lose the edits.
                if choice == Choice::Discard || self.save_archive() {
                    self.proceed(pending, ctx);
                }
            }
            (Some(_), Dialog::Rename { id, name, .. }) => self.rename_entry(id, name),
            (Some(_), Dialog::Overwrite { plan, .. }) => self.run_extract(&plan),
        }
    }

    fn rename_entry(&mut self, id: u64, name: String) {
        let Some(archive) = self.archive.as_mut() else {
            return;
        };
        match archive.rename(id, name.trim()) {
            Ok(()) => {
                self.archive_note = format!("Yeni ad: {}", name.trim());
                self.sync_entries();
                self.scroll_to_selected = Some(1);
            }
            Err(e) => {
                self.dialog = Some(Dialog::Rename {
                    id,
                    name,
                    error: Some(e),
                });
            }
        }
    }

    /// Dropped files are added to the open archive; a folder or `.img` is opened.
    pub(super) fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let paths: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if paths.is_empty() || self.dialog.is_some() {
            return;
        }
        match &paths[..] {
            [one] if one.is_dir() || is_archive_path(one) => {
                self.request(Pending::Open(one.clone()), ctx);
            }
            _ if self.archive.is_some() => self.import_files(&paths),
            _ => self.set_status(
                "Dosya eklemek için önce bir IMG arşivi aç ya da yeni arşiv oluştur.",
                true,
            ),
        }
    }

    pub(super) fn guard_close(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().close_requested()) && self.is_dirty() && !self.allow_close {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.dialog = Some(Dialog::Unsaved(Pending::Quit));
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use std::sync::Once;

    pub(in crate::app) struct Fixture {
        pub(in crate::app) app: SampCacheApp,
        ctx: egui::Context,
        pub(in crate::app) dir: PathBuf,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    impl Fixture {
        /// An app with `a.dff`, `b.txd`, `c.col` in a saved archive.
        pub(in crate::app) fn new(tag: &str) -> Self {
            static CONFIG: Once = Once::new();
            let base = std::env::temp_dir().join(format!("scv_editor_{}", std::process::id()));
            CONFIG.call_once(|| {
                std::env::set_var("SAMP_CACHE_VIEWER_CONFIG_DIR", base.join("config"));
            });
            let dir = base.join(tag);
            std::fs::create_dir_all(&dir).unwrap();
            let mut a = Archive::default();
            a.import_bytes("a.dff", vec![1; 10]).unwrap();
            a.import_bytes("b.txd", txd_bytes()).unwrap();
            a.import_bytes("c.col", vec![3; 10]).unwrap();
            a.save(&dir.join("t.img")).unwrap();

            let ctx = egui::Context::default();
            let app = SampCacheApp::build(&ctx, AppConfig::default());
            let mut f = Fixture { app, ctx, dir };
            f.app.open_location(f.dir.join("t.img"));
            f.settle();
            f
        }

        pub(in crate::app) fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
            let p = self.dir.join(name);
            std::fs::write(&p, bytes).unwrap();
            p
        }

        pub(in crate::app) fn frame(&mut self, events: Vec<egui::Event>) {
            let modifiers = events
                .iter()
                .find_map(|e| match e {
                    egui::Event::Key { modifiers, .. }
                    | egui::Event::PointerButton { modifiers, .. } => Some(*modifiers),
                    _ => None,
                })
                .unwrap_or_default();
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(1480.0, 900.0),
                )),
                events,
                modifiers,
                ..Default::default()
            };
            let ctx = self.ctx.clone();
            let _ = ctx.run(input, |ctx| self.app.frame(ctx));
        }

        pub(in crate::app) fn key(&mut self, key: Key, modifiers: egui::Modifiers) {
            self.frame(vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }]);
        }

        /// Runs frames until background loading and indexing are done.
        pub(in crate::app) fn settle(&mut self) {
            for _ in 0..500 {
                self.frame(vec![]);
                if !self.app.indexing_active && self.app.loading_entry_id.is_none() {
                    self.frame(vec![]);
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            panic!("background work did not finish");
        }

        fn names(&self) -> Vec<&str> {
            self.app.entries.iter().map(|e| e.name.as_str()).collect()
        }

        pub(in crate::app) fn click(&mut self, name: &str, modifiers: egui::Modifiers) {
            let id = self.app.entries.iter().find(|e| e.name == name).unwrap().id;
            self.app.click_entry(id, modifiers);
        }

        fn selected(&self) -> Option<&str> {
            self.app.selected_id.map(|i| self.app.entries[i].name.as_str())
        }
    }

    /// An empty but valid texture dictionary.
    fn txd_bytes() -> Vec<u8> {
        let ver = 0x1803_FFFFu32;
        [0x16, 16, ver, 1, 4, ver, 0]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect()
    }

    #[test]
    fn opens_archive_and_previews_txd() {
        let mut f = Fixture::new("open");
        assert_eq!(f.names(), ["a.dff", "b.txd", "c.col"]);
        assert!(f.app.entries[0].parse_error.is_some());
        assert!(f.app.entries[1].parse_error.is_none());
        f.click("b.txd", Default::default());
        f.settle();
        assert_eq!(f.app.loaded_txd.as_ref().unwrap().entry_id, 1);
        f.click("c.col", Default::default());
        f.settle();
        assert!(f.app.loaded_txd.is_none() && f.app.load_error.is_none());
    }

    #[test]
    fn delete_remaps_open_preview_and_save_writes_it() {
        let mut f = Fixture::new("delete");
        f.click("b.txd", Default::default());
        f.settle();
        let a_id = f.app.entries[0].archive_id.unwrap();
        f.app.delete_entries(&[a_id]);
        assert_eq!(f.app.loaded_txd.as_ref().unwrap().entry_id, 0);
        assert_eq!(f.selected(), Some("b.txd"));
        f.settle();

        f.key(Key::S, egui::Modifiers::COMMAND | egui::Modifiers::CTRL);
        assert!(!f.app.is_dirty());
        assert!(!f.app.config.is_favorite("b.txd"), "Ctrl+S is not the S shortcut");
        let saved = Archive::open(&f.dir.join("t.img")).unwrap();
        assert_eq!(saved.entries.len(), 2);
        assert!(f.dir.join("t.img.bak").is_file());
        assert_eq!(f.selected(), Some("b.txd"));
        f.settle();
    }

    #[test]
    fn delete_key_never_touches_entries_hidden_by_search() {
        let mut f = Fixture::new("hidden");
        f.click("c.col", Default::default());
        f.key(Key::A, egui::Modifiers::COMMAND | egui::Modifiers::CTRL);
        assert_eq!(f.app.targets().len(), 3);
        f.app.search_query = "c.col".into();
        f.app.refresh_filter();
        f.app.search_query.clear();
        f.app.refresh_filter();
        f.key(Key::Delete, Default::default());
        assert_eq!(f.names(), ["a.dff", "b.txd"]);
        f.settle();
        // The neighbour is selected, so repeated deletes keep working.
        assert_eq!(f.selected(), Some("b.txd"));
    }

    #[test]
    fn ctrl_and_shift_click_mark_ranges() {
        let mut f = Fixture::new("marks");
        f.click("a.dff", Default::default());
        f.click("c.col", egui::Modifiers::SHIFT);
        assert_eq!(f.app.targets().len(), 3);
        f.click("b.txd", egui::Modifiers::COMMAND);
        assert_eq!(f.app.targets().len(), 2);
    }

    #[test]
    fn import_replaces_and_reports_bad_names() {
        let mut f = Fixture::new("import");
        let good = f.file("a.dff", &[9; 5000]);
        let new = f.file("new.txd", &txd_bytes());
        let bad = f.file("çok kötü.dff", &[1]);
        f.app.import_files(&[good, new, bad]);
        assert!(matches!(&f.app.dialog, Some(Dialog::Error(e)) if e.contains("çok kötü")));
        f.frame(vec![]); // egui routes Escape to a modal only once it has been shown
        f.key(Key::Escape, Default::default());
        assert!(f.app.dialog.is_none());
        f.settle();
        assert_eq!(f.names(), ["a.dff", "b.txd", "c.col", "new.txd"]);
        assert_eq!(f.app.entries[0].source.read().unwrap(), [9; 5000]);
        assert!(f.app.entries[3].indexed);
        assert_eq!(f.app.targets().len(), 2);
    }

    #[test]
    fn rename_dialog_validates_and_accepts_enter() {
        let mut f = Fixture::new("rename");
        f.click("a.dff", Default::default());
        f.key(Key::F2, Default::default());
        let Some(Dialog::Rename { name, .. }) = &mut f.app.dialog else {
            panic!("no rename dialog");
        };
        *name = "B.TXD".into();
        f.frame(vec![]);
        f.key(Key::Enter, Default::default());
        assert!(matches!(&f.app.dialog, Some(Dialog::Rename { error: Some(_), .. })));
        if let Some(Dialog::Rename { name, .. }) = &mut f.app.dialog {
            *name = "z.dff".into();
        }
        f.frame(vec![]);
        f.frame(vec![]);
        f.key(Key::Enter, Default::default());
        assert!(f.app.dialog.is_none());
        assert_eq!(f.selected(), Some("z.dff"));
        f.settle();
    }

    #[test]
    fn unsaved_changes_are_guarded() {
        let mut f = Fixture::new("guard");
        let ids = [f.app.entries[2].archive_id.unwrap()];
        f.app.delete_entries(&ids);
        let ctx = f.ctx.clone();
        let other = Pending::Open(f.dir.clone());
        f.app.request(other.clone(), &ctx);
        assert!(matches!(&f.app.dialog, Some(Dialog::Unsaved(p)) if *p == other));
        f.frame(vec![]);
        f.key(Key::Escape, Default::default());
        assert!(f.app.dialog.is_none() && f.app.is_dirty());

        // Opening something broken must not throw the edits away either.
        let broken = f.file("broken.img", b"nope");
        f.app.proceed(Pending::Open(broken), &ctx);
        assert!(f.app.is_dirty());
        assert_eq!(f.names(), ["a.dff", "b.txd"]);
    }

    #[test]
    fn extract_asks_before_overwriting() {
        let mut f = Fixture::new("extract");
        let out = f.dir.join("out");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("c.col"), b"mine").unwrap();
        let ids: Vec<u64> = f.app.entries.iter().filter_map(|e| e.archive_id).collect();
        f.app.extract_entries(&ids, &out);
        assert!(matches!(f.app.dialog, Some(Dialog::Overwrite { existing: 1, .. })));
        assert_eq!(std::fs::read(out.join("c.col")).unwrap(), b"mine");
        assert!(!out.join("a.dff").exists());
        f.app.dialog = None;
        f.app.extract_entries(&ids[..2], &out);
        assert_eq!(std::fs::read(out.join("b.txd")).unwrap()[..28], txd_bytes()[..]);
    }
}
