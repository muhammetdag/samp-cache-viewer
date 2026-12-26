//! The "Düzenle" tab: parts and materials of the model that is open from an archive.
//!
//! Every edit goes into the open archive in memory right away, like the other archive edits, and
//! reaches the disk with "Kaydet".

use super::*;
use crate::renderer::model_matrix;
use crate::rw::dff::RenderMesh;
use crate::rw::edit::{validate_texture_name, Collision, DffDoc, Material, Opening, Transform};
use crate::rw::{RwError, RwResult};
use crate::vehicle::{Paint, Visibility};
use glam::Vec3;

mod collision;
mod region;
use collision::CollisionView;
use region::{draw_region_actions, draw_region_tools, Region, Stroke3d};

const MAX_UNDO: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Target {
    Part(usize),
    /// A frame without a mesh
    Dummy(usize),
    /// The invisible shape the game bumps into
    Collision,
}

pub(super) struct EditSession {
    archive_id: u64,
    /// What `transform` is applied to
    base: DffDoc,
    pub(super) doc: DffDoc,
    /// The bytes now in the archive
    committed: Arc<Vec<u8>>,
    pub(super) target: Option<Target>,
    transform: Transform,
    with_counterpart: bool,
    /// Name being typed, with the material it belongs to
    texture_input: Option<(usize, String)>,
    error: Option<String>,
    /// An edit that is shown but not in the archive yet, named after its control
    pending: Option<String>,
    scroll_to_target: bool,
    region: Region,
    collision: CollisionView,
    /// Triangles that were selected before the edit in `pending`
    selected_before: Vec<bool>,
    stroke: Option<Stroke3d>,
    /// Counts mouse drags in the 3D view, so that each is its own undo step
    drags: usize,
    #[cfg(test)]
    view_rect: egui::Rect,
    /// Where each part was drawn in the list
    #[cfg(test)]
    row_at: Vec<egui::Pos2>,
}

struct Step {
    bytes: Arc<Vec<u8>>,
    target: Option<Target>,
    selected: Vec<bool>,
}

#[derive(Default)]
pub(super) struct History {
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// Repeated changes of one control are a single step
    last: Option<String>,
}

type Change = Box<dyn FnOnce(&mut DffDoc) -> RwResult<()>>;

enum Op {
    Select(Option<Target>),
    /// `EditSession::transform` was changed by the named control
    Transform(String),
    Change(String, Change),
    /// A setting of the region was changed by the named control
    Reshape(String),
    RegionMode(bool),
    Selection(Vec<bool>),
    Subdivide,
    /// Makes room in the collision model
    Open(Opening),
    /// The selected triangles or collision pieces while those are edited, otherwise the part
    Remove,
    Undo,
    Redo,
}

impl EditSession {
    fn new(archive_id: u64, bytes: Vec<u8>) -> RwResult<Self> {
        let doc = DffDoc::parse(&bytes)?;
        Ok(Self {
            archive_id,
            base: doc.clone(),
            doc,
            committed: Arc::new(bytes),
            target: None,
            transform: Transform::default(),
            with_counterpart: true,
            texture_input: None,
            error: None,
            pending: None,
            scroll_to_target: false,
            region: Region::default(),
            collision: CollisionView::default(),
            selected_before: Vec::new(),
            stroke: None,
            drags: 0,
            #[cfg(test)]
            view_rect: egui::Rect::NOTHING,
            #[cfg(test)]
            row_at: Vec::new(),
        })
    }

    fn select(&mut self, target: Option<Target>) {
        self.target = target;
        self.texture_input = None;
        self.error = None;
        self.scroll_to_target = true;
        self.region.selected.clear();
        self.collision = CollisionView::default();
        self.rebase();
    }

    /// Selected triangles or collision pieces.
    fn selection(&self) -> &Vec<bool> {
        if self.editing_collision() {
            &self.collision.selected
        } else {
            &self.region.selected
        }
    }

    fn rebase(&mut self) {
        self.base = self.doc.clone();
        self.transform = Transform::default();
        self.reload_region();
        self.reload_collision();
    }

    /// The selected part, and its damaged or intact version if both are edited together.
    fn edited_parts(&self) -> Vec<usize> {
        let Some(Target::Part(part)) = self.target else {
            return Vec::new();
        };
        // The other version has different triangles
        let both = self.with_counterpart && !self.region.on;
        let other = self.doc.counterpart(part).filter(|_| both);
        std::iter::once(part).chain(other).collect()
    }

    fn apply_transform(&mut self) -> RwResult<()> {
        let mut doc = self.base.clone();
        if let Some(part) = self.region_part() {
            let r = &mut self.region;
            if let Some(i) = &r.influence {
                doc.reshape(part, &r.mesh, i, &self.transform, r.inflate)?;
                r.shown = doc.part_mesh(part)?;
                r.draw_overlay();
            }
        } else if self.editing_collision() {
            self.transform_collision(&mut doc)?;
        } else if self.transform != Transform::default() {
            match self.target {
                Some(Target::Part(part)) => {
                    let pivot = doc.part_center(part)?;
                    for p in self.edited_parts() {
                        doc.transform_part(p, &self.transform, pivot)?;
                    }
                }
                Some(Target::Dummy(frame)) => doc.move_frame(frame, self.transform.move_by)?,
                Some(Target::Collision) | None => {}
            }
        }
        self.doc = doc;
        Ok(())
    }

    fn change(&mut self, change: Change) -> RwResult<()> {
        let mut doc = self.doc.clone();
        change(&mut doc)?;
        self.doc = doc;
        self.rebase();
        Ok(())
    }

    fn open(&mut self, o: Opening) -> RwResult<()> {
        let Some(c) = self.doc.collision()? else {
            return Ok(());
        };
        self.replace_collision(c.open(&o)?)?;
        self.collision.opening = None;
        self.collision.draw_overlay();
        Ok(())
    }

    /// Puts in a collision model with other pieces, so nothing stays selected.
    fn replace_collision(&mut self, new: Collision) -> RwResult<()> {
        self.change(Box::new(move |doc| doc.set_collision(&new)))?;
        self.collision.selected = vec![false; self.collision.items.len()];
        self.collision.draw_overlay();
        Ok(())
    }

    fn remove(&mut self) -> RwResult<()> {
        if self.editing_collision() {
            let view = &self.collision;
            let Some(c) = &view.shown else {
                return Err(RwError::new("Bu modelin içinde çarpışma yok."));
            };
            let less = c.without(&view.items, &view.selected)?;
            return self.replace_collision(less);
        }
        if let Some(part) = self.region_part() {
            let selected = self.region.effective.clone();
            if !selected.contains(&true) {
                return Err(RwError::new("Önce silinecek yeri seç."));
            }
            return self.change(Box::new(move |doc| doc.delete_faces(part, &selected)));
        }
        let mut parts = self.edited_parts();
        parts.sort_unstable();
        self.change(Box::new(move |doc| {
            parts.iter().rev().try_for_each(|&p| doc.remove_part(p))
        }))?;
        self.select(None);
        Ok(())
    }
}

impl SampCacheApp {
    pub(super) fn editing_model(&self) -> bool {
        self.inspector_open && self.inspector_tab == InspectorTab::Edit
    }

    pub(super) fn part_selected(&self) -> bool {
        self.editing_model()
            && self
                .edit
                .as_ref()
                .is_some_and(|s| matches!(s.target, Some(Target::Part(_) | Target::Collision)))
    }

    /// Geometry to highlight, and whether the damaged parts must be shown for it.
    pub(super) fn edit_highlight(&self) -> (Option<usize>, bool) {
        let Some(s) = self.edit.as_ref().filter(|_| self.editing_model()) else {
            return (None, false);
        };
        let Some(Target::Part(p)) = s.target else {
            return (None, false);
        };
        match s.doc.parts().get(p) {
            Some(p) => (Some(p.geometry), p.name.to_ascii_lowercase().ends_with("_dam")),
            None => (None, false),
        }
    }

    /// Opens an edit session for the loaded model, or drops one that belongs to another model.
    fn sync_edit_session(&mut self) {
        let current = self
            .loaded_dff
            .as_ref()
            .filter(|d| self.loading_entry_id.is_none() && self.selected_id == Some(d.entry_id))
            .and_then(|d| self.entries[d.entry_id].archive_id);
        if self.edit.as_ref().is_some_and(|s| current != Some(s.archive_id)) {
            self.commit_edit();
            self.edit = None;
        }
        let Some(id) = current else {
            return;
        };
        if self.edit.is_some() || self.edit_refused == Some(id) {
            return;
        }
        let bytes = match self.archive.as_ref().and_then(|a| a.get(id)) {
            Some(e) => e.source.read(),
            None => return,
        };
        match bytes.and_then(|b| EditSession::new(id, b).map_err(|e| e.message)) {
            Ok(s) => {
                self.edit = Some(s);
                self.edit_refused = None;
            }
            Err(_) => self.edit_refused = Some(id),
        }
    }

    pub(super) fn remove_selected_part(&mut self) {
        self.run_op(Op::Remove);
    }

    pub(super) fn undo_edit(&mut self) {
        self.run_op(Op::Undo);
    }

    pub(super) fn redo_edit(&mut self) {
        self.run_op(Op::Redo);
    }

    /// Leaves one level: the selected triangles or pieces, region editing, the part.
    pub(super) fn escape_edit(&mut self) {
        let Some(s) = self.edit.as_ref() else {
            return;
        };
        let any = s.selection().contains(&true);
        let op = if (s.region_part().is_some() || s.editing_collision()) && any {
            Op::Selection(vec![false; s.selection().len()])
        } else if s.region_part().is_none() {
            Op::Select(None)
        } else {
            Op::RegionMode(false)
        };
        self.run_op(op);
    }

    fn run_op(&mut self, op: Op) {
        // A drag in progress is finished first, so it keeps its own undo step
        match op {
            Op::Undo | Op::Redo | Op::Select(_) | Op::Remove => self.commit_edit(),
            Op::Selection(_) | Op::RegionMode(_) | Op::Subdivide | Op::Open(_) => self.settle_transform(),
            _ => {}
        }
        let Some(s) = self.edit.as_mut() else {
            return;
        };
        if s.pending.is_none() {
            s.selected_before = s.selection().clone();
        }
        let (key, result) = match op {
            Op::Select(target) => {
                s.select(target);
                if let Some(h) = self.edit_history.get_mut(&s.archive_id) {
                    h.last = None;
                }
                return;
            }
            Op::Undo | Op::Redo => {
                self.step_history(matches!(op, Op::Undo));
                return;
            }
            Op::Selection(faces) => {
                s.error = None;
                s.set_selection(faces);
                return;
            }
            Op::RegionMode(on) => {
                s.error = None;
                s.region.on = on;
                s.region.selected.clear();
                s.rebase();
                return;
            }
            Op::Reshape(key) => {
                s.region.refresh(true);
                if !s.is_transformed() {
                    return;
                }
                (key, s.apply_transform())
            }
            Op::Open(o) => ("open".to_string(), s.open(o)),
            Op::Subdivide => ("subdivide".to_string(), s.subdivide()),
            Op::Transform(key) => (key, s.apply_transform()),
            Op::Change(key, change) => (key, s.change(change)),
            Op::Remove => ("remove".to_string(), s.remove()),
        };
        match result {
            Ok(()) => {
                s.error = None;
                s.pending = Some(key);
                self.show_edit();
            }
            Err(e) => s.error = Some(e.message),
        }
    }

    /// Puts the edited model on screen, keeping the camera where it is.
    fn show_edit(&mut self) {
        let (Some(s), Some(loaded)) = (self.edit.as_mut(), self.loaded_dff.as_mut()) else {
            return;
        };
        let model = match parse_dff(&s.doc.to_bytes()) {
            Ok(m) => m,
            Err(e) => {
                s.error = Some(e.message);
                return;
            }
        };
        let missing: Vec<String> = model
            .texture_names
            .iter()
            .filter(|n| !loaded.model.texture_names.contains(n))
            .map(|n| n.to_ascii_lowercase())
            .filter(|n| !loaded.textures.contains_key(n))
            .collect();
        loaded.model = model;
        let found: Vec<(String, TxdTexture)> = missing
            .into_iter()
            .filter_map(|n| self.find_texture(&n).map(|t| (n, t)))
            .collect();
        let Some(loaded) = self.loaded_dff.as_mut() else {
            return;
        };
        if let Ok(mut scene) = self.gl_scene.lock() {
            if found.is_empty() {
                scene.queue_meshes(loaded.model.clone());
            } else {
                loaded.textures.extend(found);
                scene.queue_edited(loaded.model.clone(), loaded.textures.clone());
            }
        }
    }

    /// Looks where the game would: the model's own TXD, the shared textures, then any other TXD.
    fn find_texture(&self, name: &str) -> Option<TxdTexture> {
        let in_entry = |id: usize| {
            let txd = parse_txd(&self.entries.get(id)?.source.read().ok()?).ok()?;
            txd.textures
                .into_iter()
                .find(|t| t.name.eq_ignore_ascii_case(name))
        };
        let shared = || {
            let dir = self.game_dir.as_ref()?;
            game::shared_textures(dir).get(name).cloned()
        };
        self.own_txd()
            .and_then(in_entry)
            .or_else(shared)
            .or_else(|| self.cache_index.find_txd_for_texture(name).and_then(in_entry))
    }

    /// The TXD with the same name as the open model.
    fn own_txd(&self) -> Option<usize> {
        let stem = &self.entries.get(self.selected_id?)?.stem;
        self.entries
            .iter()
            .find(|e| e.kind == FileKind::Txd && e.stem.eq_ignore_ascii_case(stem))
            .map(|e| e.id)
    }

    /// Hands a shown edit to the archive once the mouse button is up.
    pub(super) fn finish_edit(&mut self, ctx: &egui::Context) {
        let waiting = self.edit.as_ref().is_some_and(|s| s.pending.is_some());
        if waiting && !ctx.input(|i| i.pointer.any_down()) {
            self.commit_edit();
        }
    }

    fn commit_edit(&mut self) {
        let Some(s) = self.edit.as_mut() else {
            return;
        };
        let Some(key) = s.pending.take() else {
            return;
        };
        let bytes = Arc::new(s.doc.to_bytes());
        if bytes == s.committed {
            return;
        }
        let before = std::mem::replace(&mut s.committed, bytes);
        let history = self.edit_history.entry(s.archive_id).or_default();
        history.redo.clear();
        if history.last.as_ref() != Some(&key) {
            history.undo.push(Step {
                bytes: before,
                target: s.target,
                selected: std::mem::take(&mut s.selected_before),
            });
            if history.undo.len() > MAX_UNDO {
                history.undo.remove(0);
            }
            history.last = Some(key);
        }
        self.store_edit();
    }

    fn step_history(&mut self, undo: bool) {
        let Some(s) = self.edit.as_mut() else {
            return;
        };
        let Some(history) = self.edit_history.get_mut(&s.archive_id) else {
            return;
        };
        let (from, to) = if undo {
            (&mut history.undo, &mut history.redo)
        } else {
            (&mut history.redo, &mut history.undo)
        };
        let Some(step) = from.pop() else {
            return;
        };
        let Ok(doc) = DffDoc::parse(&step.bytes) else {
            return;
        };
        to.push(Step {
            bytes: std::mem::replace(&mut s.committed, step.bytes),
            target: s.target,
            selected: s.selection().clone(),
        });
        history.last = None;
        let parts_changed = doc.parts().len() != s.doc.parts().len();
        s.doc = doc;
        // Part numbers shift when a removed part comes back
        let target = s.target.filter(|_| !parts_changed);
        s.select(target);
        if step.target == target {
            s.set_selection(step.selected);
        }
        self.show_edit();
        self.store_edit();
    }

    /// Writes the session's bytes into the archive entry and refreshes what the list knows of it.
    fn store_edit(&mut self) {
        let (Some(s), Some(archive)) = (self.edit.as_mut(), self.archive.as_mut()) else {
            return;
        };
        let stored = archive.set_content(s.archive_id, Arc::clone(&s.committed));
        let Some(row) = archive.entries.iter().position(|e| e.id == s.archive_id) else {
            return;
        };
        if let Err(e) = stored {
            s.error = Some(e);
            return;
        }
        let bytes = Arc::clone(&s.committed);
        let entry = &mut self.entries[row];
        entry.source = archive.entries[row].source.clone();
        entry.size_bytes = archive.entries[row].size();
        let info = index_entry(row, &entry.source, entry.kind);
        entry.set_index(info);
        let name = entry.name.clone();
        self.cache_index.clear();
        for e in self.entries.iter().filter(|e| e.indexed) {
            self.cache_index.insert_entry(e);
        }
        if let Some(loaded) = self.loaded_dff.as_mut() {
            loaded.chunk_tree = parse_chunk_tree(&bytes, 6, 300);
        }
        self.forget_colors(&name.to_lowercase());
        self.refresh_relations(row);
        self.archive_note = format!("{name} düzenlendi. Kaydedene kadar dosya değişmez.");
    }

    /// Everything that is on screen now, including the copies of the wheel.
    fn each_visible_mesh(&self, mut f: impl FnMut(&RenderMesh)) {
        let Some(model) = self.loaded_dff.as_ref().map(|d| &d.model) else {
            return;
        };
        let is_vehicle = vehicle::is_vehicle(model);
        let wheels = if is_vehicle { vehicle::wheel_copies(model) } else { Vec::new() };
        let (highlight, needs_damaged) = self.edit_highlight();
        let show_damaged = self.config.show_damaged || needs_damaged;
        for mesh in model.render_meshes.iter().chain(&wheels) {
            let visible = !is_vehicle
                || highlight == Some(mesh.geometry_index)
                || match vehicle::visibility(model, &mesh.frame_name) {
                    Visibility::Always => true,
                    Visibility::WhenIntact => !show_damaged,
                    Visibility::WhenDamaged => show_damaged,
                    Visibility::Never => false,
                };
            if visible {
                f(mesh);
            }
        }
    }

    /// Selects the part under a click in the 3D view. `ndc` is -1..1 with Y up.
    pub(super) fn pick_part(&mut self, ndc: [f32; 2], aspect: f32) {
        // There a click is about the collision model instead
        let Some(s) = self.edit.as_ref().filter(|s| !s.editing_collision()) else {
            return;
        };
        let Ok(center) = self.gl_scene.lock().map(|s| s.center) else {
            return;
        };
        let to_screen = self.camera.proj_matrix(aspect)
            * self.camera.view_matrix()
            * model_matrix(center, self.model_rot_deg);
        let to_model = to_screen.inverse();
        let start = to_model.project_point3(Vec3::new(ndc[0], ndc[1], -1.0));
        let dir = (to_model.project_point3(Vec3::new(ndc[0], ndc[1], 0.9)) - start).normalize_or_zero();

        let mut hit: Option<(f32, usize)> = None;
        self.each_visible_mesh(|mesh| {
            for t in mesh.indices.chunks_exact(3) {
                let [a, b, c] = [t[0], t[1], t[2]].map(|i| Vec3::from(mesh.vertices[i as usize].pos));
                if let Some(d) = ray_triangle(start, dir, a, b, c) {
                    if hit.is_none_or(|(best, _)| d < best) {
                        hit = Some((d, mesh.geometry_index));
                    }
                }
            }
        });
        let target = hit.and_then(|(_, g)| s.doc.parts().iter().position(|p| p.geometry == g));
        self.run_op(Op::Select(target.map(Target::Part)));
    }

    /// Where the selected dummy is on screen, in -1..1 with Y up.
    pub(super) fn dummy_marker(&self, aspect: f32) -> Option<[f32; 2]> {
        let s = self.edit.as_ref().filter(|_| self.editing_model())?;
        let Some(Target::Dummy(frame)) = s.target else {
            return None;
        };
        let p = s.doc.frame_position(frame)?;
        let center = self.gl_scene.lock().ok()?.center;
        let clip = self.camera.proj_matrix(aspect)
            * self.camera.view_matrix()
            * model_matrix(center, self.model_rot_deg)
            * Vec3::new(p.x, p.z, -p.y).extend(1.0);
        (clip.w > 0.0).then(|| [clip.x / clip.w, clip.y / clip.w])
    }

    pub(super) fn draw_model_editor(&mut self, ui: &mut egui::Ui, entry: &CacheEntry) {
        let note = |ui: &mut egui::Ui, text: &str| {
            ui.label(RichText::new(text).size(11.5).color(TEXT_MUTED));
        };
        if entry.kind != FileKind::Dff {
            note(ui, "Düzenlemek için soldan bir DFF modeli seç.");
            return;
        }
        if self.archive.is_none() {
            note(
                ui,
                "Modeller IMG arşivi içinde düzenlenir. \"IMG Aç\" ile bir arşiv aç ya da \
                 + ile yeni arşiv oluşturup modeli içine ekle.",
            );
            return;
        }
        self.sync_edit_session();
        let Some(mut s) = self.edit.take() else {
            if self.loading_entry_id.is_some() {
                ui.spinner();
            } else {
                note(ui, "Bu model düzenlenemiyor: kilitli, bozuk ya da yapısı desteklenmiyor.");
            }
            return;
        };

        let mut op = None;
        let (can_undo, can_redo) = self
            .edit_history
            .get(&s.archive_id)
            .map_or((false, false), |h| (!h.undo.is_empty(), !h.redo.is_empty()));
        ui.horizontal(|ui| {
            for (on, icon, label, tip, undo) in [
                (can_undo, ic::ARROW_U_UP_LEFT, "Geri Al", "Ctrl+Z", true),
                (can_redo, ic::ARROW_U_UP_RIGHT, "Yinele", "Ctrl+Y", false),
            ] {
                let button = ui.add_enabled(on, egui::Button::new(format!("{icon}  {label}")));
                if button.on_hover_text(tip).clicked() {
                    op = Some(if undo { Op::Undo } else { Op::Redo });
                }
            }
        });
        if let Some(e) = &s.error {
            ui.colored_label(DANGER, RichText::new(e).size(11.5));
        }
        ui.add_space(8.0);

        ui.horizontal(|ui| {
            for (collision, icon, label) in [(false, ic::CAR, "Görünen model"), (true, ic::SHIELD, "Çarpışma")] {
                let text = RichText::new(format!("{icon}  {label}")).size(12.0);
                let active = s.editing_collision() == collision;
                if ui.selectable_label(active, text).clicked() && !active {
                    op = Some(Op::Select(collision.then_some(Target::Collision)));
                }
            }
        });
        ui.add_space(8.0);
        if s.editing_collision() {
            let find = self.draw_collision_panel(ui, &mut s, &mut op);
            self.edit = Some(s);
            if find {
                self.find_opening();
            }
            if let Some(op) = op {
                self.run_op(op);
            }
            return;
        }

        let parts = s.doc.parts();
        section_header(ui, &format!("PARÇALAR ({})", parts.len()));
        note(ui, "Listeden seç ya da 3D görünümde parçaya tıkla.");
        let rows = parts
            .iter()
            .enumerate()
            .map(|(i, p)| (Target::Part(i), p.name.clone(), format!("{} üçgen", p.triangles)))
            .collect();
        draw_targets(ui, "edit_parts", rows, &mut s, &mut op);
        ui.add_space(4.0);
        egui::CollapsingHeader::new(RichText::new("Konum noktaları (tekerlek, ışık...)").size(11.5))
            .id_salt("edit_dummies")
            .show(ui, |ui| {
                let rows = s
                    .doc
                    .dummies()
                    .into_iter()
                    .map(|(f, name)| (Target::Dummy(f), name, String::new()))
                    .collect();
                draw_targets(ui, "edit_dummy_list", rows, &mut s, &mut op);
            });
        ui.add_space(8.0);
        ui.separator();
        ui.add_space(6.0);

        match s.target {
            Some(Target::Collision) | None => note(ui, "Henüz bir şey seçili değil."),
            Some(Target::Dummy(frame)) => {
                section_header(ui, &s.doc.dummy_name(frame).to_uppercase());
                note(ui, "Bağlı parçalar da birlikte taşınır.");
                ui.add_space(4.0);
                draw_transform(ui, &mut s.transform, false, None, &mut op);
            }
            Some(Target::Part(i)) => {
                if let Some(part) = parts.get(i) {
                    section_header(ui, &part.name.to_uppercase());
                    ui.horizontal(|ui| {
                        for (on, label) in [(false, "Tüm parça"), (true, "Bölge seç")] {
                            let text = RichText::new(label).size(12.0);
                            if ui.selectable_label(s.region.on == on, text).clicked() && s.region.on != on {
                                op = Some(Op::RegionMode(on));
                            }
                        }
                    });
                    ui.add_space(4.0);
                    if s.region.on {
                        draw_region_tools(ui, &mut s, &mut op);
                        if s.doc.counterpart(i).is_some() {
                            note(ui, "Yalnızca bu parça değişir; hasarlı ya da sağlam hâlini listeden ayrıca seç.");
                        }
                        if s.region.count() > 0 {
                            ui.add_space(6.0);
                            draw_region_actions(ui, &mut s, part.skinned, &mut op);
                            ui.add_space(8.0);
                            ui.separator();
                            ui.add_space(6.0);
                            self.draw_materials(ui, &mut s, i, &mut op);
                        }
                    }
                    if !s.region.on && s.doc.counterpart(i).is_some() {
                        let label = RichText::new("Sağlam ve hasarlı hâline birlikte uygula").size(11.5);
                        if ui.checkbox(&mut s.with_counterpart, label).changed() {
                            s.rebase();
                        }
                    }
                    if s.region.on {
                        // Everything below is about the whole part
                    } else if part.skinned {
                        note(ui, "Kemiklere bağlı olduğu için taşınamaz; malzemeleri düzenlenebilir.");
                    } else {
                        draw_transform(ui, &mut s.transform, true, None, &mut op);
                    }
                    if !s.region.on {
                        if part.name.eq_ignore_ascii_case("wheel") {
                            note(ui, "Tekerleğin yerini değiştirmek için konum noktalarından wheel_... seç.");
                        }
                        ui.add_space(6.0);
                        let remove = egui::Button::new(
                            RichText::new(format!("{}  Parçayı Sil", ic::TRASH)).color(DANGER),
                        );
                        if ui.add(remove).on_hover_text("Delete").clicked() {
                            op = Some(Op::Remove);
                        }
                        if ["wheel", "chassis"].iter().any(|n| part.name.eq_ignore_ascii_case(n)) {
                            ui.label(
                                RichText::new("Oyun araçlarda bu parçayı arar; silmek oyunu çökertebilir.")
                                    .size(11.0)
                                    .color(WARNING),
                            );
                        }
                        ui.add_space(8.0);
                        ui.separator();
                        ui.add_space(6.0);
                        self.draw_materials(ui, &mut s, i, &mut op);
                    }
                }
            }
        }
        self.edit = Some(s);
        if let Some(op) = op {
            self.run_op(op);
        }
    }

    fn draw_materials(&self, ui: &mut egui::Ui, s: &mut EditSession, part: usize, op: &mut Option<Op>) {
        let materials = match s.doc.materials(part) {
            Ok(m) => m,
            Err(e) => {
                ui.colored_label(DANGER, e.message);
                return;
            }
        };
        let only = s.region_part().map(|_| {
            let r = &s.region;
            s.doc.region_materials(part, &r.shown, &r.effective).unwrap_or_default()
        });
        match &only {
            Some(used) => section_header(ui, &format!("SEÇİLİ YERİN MALZEMELERİ ({})", used.len())),
            None => section_header(ui, &format!("MALZEMELER ({})", materials.len())),
        }
        let is_vehicle = self
            .loaded_dff
            .as_ref()
            .is_some_and(|d| vehicle::is_vehicle(&d.model));
        for (i, m) in materials.iter().enumerate() {
            if only.as_ref().is_some_and(|used| !used.contains(&i)) {
                continue;
            }
            ui.push_id(("material", i), |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("{}", i + 1)).size(11.5).color(TEXT_DIM));
                    let paint = if is_vehicle {
                        vehicle::paint_of(m.color)
                    } else {
                        Paint::Fixed(m.color)
                    };
                    let is_light = matches!(paint, Paint::Fixed(c) if c != m.color);
                    if paint == Paint::Fixed(m.color) {
                        let mut color = m.color;
                        if ui
                            .color_edit_button_srgba_unmultiplied(&mut color)
                            .on_hover_text("Renk ve saydamlık")
                            .changed()
                        {
                            *op = Some(self.recolor(s, part, i, m, color));
                        }
                    }
                    if is_vehicle {
                        let label = match paint {
                            Paint::Primary => "Aracın 1. rengi",
                            Paint::Secondary => "Aracın 2. rengi",
                            Paint::Fixed(_) if is_light => "Far / stop",
                            Paint::Fixed(_) => "Sabit renk",
                        };
                        egui::ComboBox::from_id_salt("paint")
                            .selected_text(RichText::new(label).size(11.5))
                            .show_ui(ui, |ui| {
                                // Leaving a marker colour keeps what is on screen now
                                let shown = match paint {
                                    Paint::Primary => self.config.paint[0],
                                    Paint::Secondary => self.config.paint[1],
                                    Paint::Fixed(c) => [c[0], c[1], c[2]],
                                };
                                for (text, rgb) in [
                                    ("Sabit renk", shown),
                                    ("Aracın 1. rengi", vehicle::PRIMARY_MARKER),
                                    ("Aracın 2. rengi", vehicle::SECONDARY_MARKER),
                                ] {
                                    if ui.selectable_label(text == label, text).clicked() && text != label {
                                        let color = [rgb[0], rgb[1], rgb[2], m.color[3]];
                                        *op = Some(self.recolor(s, part, i, m, color));
                                    }
                                }
                            });
                    }
                });
                self.draw_texture_field(ui, s, part, i, m, op);
            });
            ui.add_space(6.0);
        }
    }

    fn recolor(&self, s: &EditSession, part: usize, index: usize, old: &Material, color: [u8; 4]) -> Op {
        let targets = same_materials(s, part, index, old);
        let isolate = isolate_region(s, index);
        Op::Change(
            format!("color {part} {index}"),
            Box::new(move |doc| {
                isolate(doc)?;
                targets.iter().try_for_each(|&(p, m)| doc.set_color(p, m, color))
            }),
        )
    }

    fn draw_texture_field(
        &self,
        ui: &mut egui::Ui,
        s: &mut EditSession,
        part: usize,
        index: usize,
        m: &Material,
        op: &mut Option<Op>,
    ) {
        let current = m.texture.clone().unwrap_or_default();
        let mut chosen: Option<String> = None;
        ui.horizontal(|ui| {
            ui.label(RichText::new(ic::IMAGE).size(13.0).color(TEXT_DIM));
            let mut text = match &s.texture_input {
                Some((i, t)) if *i == index => t.clone(),
                _ => current.clone(),
            };
            let field = ui.add(
                egui::TextEdit::singleline(&mut text)
                    .desired_width((ui.available_width() - 48.0).max(60.0))
                    .font(FontId::proportional(11.5))
                    .hint_text("Dokusuz"),
            );
            if field.changed() {
                s.texture_input = Some((index, text.clone()));
            }
            if field.lost_focus() && s.texture_input.as_ref().is_some_and(|(i, _)| *i == index) {
                s.texture_input = None;
                if !ui.input(|i| i.key_pressed(Key::Escape)) {
                    chosen = Some(text.trim().to_string());
                }
            }
            ui.menu_button(ic::CARET_DOWN, |ui| {
                ui.set_min_width(200.0);
                ScrollArea::vertical().max_height(280.0).show(ui, |ui| {
                    if ui.button("Dokusuz").clicked() {
                        chosen = Some(String::new());
                        ui.close_menu();
                    }
                    for (title, names) in self.texture_choices() {
                        ui.add_space(4.0);
                        section_header(ui, title);
                        for name in names {
                            if ui.selectable_label(name.eq_ignore_ascii_case(&current), &name).clicked() {
                                chosen = Some(name);
                                ui.close_menu();
                            }
                        }
                    }
                });
            })
            .response
            .on_hover_text("Kullanılabilir dokulardan seç");
        });
        let known = |d: &LoadedDffState| d.textures.contains_key(&current.to_ascii_lowercase());
        if !current.is_empty() && !self.loaded_dff.as_ref().is_some_and(known) {
            ui.label(
                RichText::new("Bu doku bulunamadı; oyunda beyaz görünebilir.")
                    .size(10.5)
                    .color(WARNING),
            );
        }

        let Some(name) = chosen.filter(|n| *n != current) else {
            return;
        };
        if !name.is_empty() {
            if let Err(e) = validate_texture_name(&name) {
                s.error = Some(e.message);
                return;
            }
        }
        let targets = same_materials(s, part, index, m);
        let isolate = isolate_region(s, index);
        *op = Some(Op::Change(
            format!("texture {part} {index} {name}"),
            Box::new(move |doc| {
                isolate(doc)?;
                let name = Some(name.as_str()).filter(|n| !n.is_empty());
                targets.iter().try_for_each(|&(p, m)| doc.set_texture(p, m, name))
            }),
        ));
    }

    /// Textures the game would find for this model.
    fn texture_choices(&self) -> Vec<(&'static str, Vec<String>)> {
        let mut out = Vec::new();
        if let Some(id) = self.own_txd() {
            out.push(("MODELİN TXD DOSYASI", self.entries[id].texture_names.clone()));
        }
        if let Some(dir) = &self.game_dir {
            let shared = game::shared_textures(dir);
            let mut names: Vec<String> = shared.values().map(|t| t.name.clone()).collect();
            names.sort_by_key(|n| n.to_ascii_lowercase());
            out.push(("OYUNUN ORTAK ARAÇ DOKULARI", names));
        }
        out
    }
}

/// While a region is edited, its material is first separated from the rest of the part.
fn isolate_region(s: &EditSession, material: usize) -> Change {
    let region = s.region_part().map(|p| (p, s.region.effective.clone()));
    Box::new(move |doc| match &region {
        Some((part, faces)) => doc.isolate_material(*part, faces, material),
        None => Ok(()),
    })
}

/// The material itself, and those that look the same on the counterpart.
fn same_materials(s: &EditSession, part: usize, index: usize, old: &Material) -> Vec<(usize, usize)> {
    let mut out = vec![(part, index)];
    for other in s.edited_parts().into_iter().filter(|&p| p != part) {
        for (i, m) in s.doc.materials(other).unwrap_or_default().iter().enumerate() {
            if m == old {
                out.push((other, i));
            }
        }
    }
    out
}

fn list_row(ui: &mut egui::Ui, name: &str, info: &str, active: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 22.0), Sense::click());
    let fill = if active {
        BG_SELECTED
    } else if resp.hovered() {
        BG_HOVER
    } else {
        Color32::TRANSPARENT
    };
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(4), fill);
    painter.text(
        rect.left_center() + Vec2::new(8.0, 0.0),
        egui::Align2::LEFT_CENTER,
        name,
        FontId::proportional(11.5),
        TEXT_PRIMARY,
    );
    painter.text(
        rect.right_center() - Vec2::new(8.0, 0.0),
        egui::Align2::RIGHT_CENTER,
        info,
        FontId::proportional(10.5),
        TEXT_DIM,
    );
    resp
}

fn draw_targets(
    ui: &mut egui::Ui,
    id: &str,
    rows: Vec<(Target, String, String)>,
    s: &mut EditSession,
    op: &mut Option<Op>,
) {
    egui::Frame::NONE
        .fill(BG_APP)
        .corner_radius(CornerRadius::same(6))
        .inner_margin(egui::Margin::same(4))
        .show(ui, |ui| {
            ScrollArea::vertical()
                .id_salt(id)
                .max_height(190.0)
                // Otherwise a press while the mouse still moves drags the rows away from under it
                .drag_to_scroll(false)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for (target, name, info) in rows {
                        let active = s.target == Some(target);
                        let resp = list_row(ui, &name, &info, active);
                        #[cfg(test)]
                        if let Target::Part(i) = target {
                            s.row_at.resize(s.row_at.len().max(i + 1), resp.rect.center());
                            s.row_at[i] = resp.rect.center();
                        }
                        if active && s.scroll_to_target {
                            s.scroll_to_target = false;
                            resp.scroll_to_me(None);
                        }
                        if resp.clicked() {
                            *op = Some(Op::Select(Some(target)));
                        }
                    }
                });
        });
}

fn draw_transform(
    ui: &mut egui::Ui,
    t: &mut Transform,
    full: bool,
    mut inflate: Option<&mut f32>,
    op: &mut Option<Op>,
) {
    let mut changed = None;
    egui::Grid::new("edit_transform")
        .num_columns(2)
        .spacing([10.0, 5.0])
        .show(ui, |ui| {
            let mut row = |ui: &mut egui::Ui, label: &str, value: egui::DragValue| {
                ui.label(RichText::new(label).size(11.5).color(TEXT_MUTED));
                if ui.add_sized([90.0, 20.0], value).changed() {
                    changed = Some(label.to_string());
                }
                ui.end_row();
            };
            for (label, v) in ["Sağa / sola (X)", "İleri / geri (Y)", "Yukarı / aşağı (Z)"]
                .into_iter()
                .zip(&mut t.move_by)
            {
                row(ui, label, egui::DragValue::new(v).speed(0.005).range(-100.0..=100.0).fixed_decimals(3).suffix(" m"));
            }
            if full {
                for (label, v) in ["Döndür X", "Döndür Y", "Döndür Z"].into_iter().zip(&mut t.rotate_deg) {
                    row(ui, label, egui::DragValue::new(v).speed(0.5).range(-360.0..=360.0).fixed_decimals(1).suffix("°"));
                }
                let mut percent = t.scale * 100.0;
                row(ui, "Boyut", egui::DragValue::new(&mut percent).speed(0.5).range(1.0..=1000.0).fixed_decimals(1).suffix(" %"));
                t.scale = percent / 100.0;
            }
            if let Some(v) = inflate.as_deref_mut() {
                row(ui, "Şişir / çökert", egui::DragValue::new(v).speed(0.002).range(-5.0..=5.0).fixed_decimals(3).suffix(" m"));
            }
        });
    if ui
        .add_enabled(*t != Transform::default() || inflate.as_deref().is_some_and(|v| *v != 0.0), egui::Button::new("Sıfırla"))
        .on_hover_text("Seçtiğin andaki hâline döndür")
        .clicked()
    {
        *t = Transform::default();
        if let Some(v) = inflate {
            *v = 0.0;
        }
        changed = Some("reset".to_string());
    }
    if let Some(label) = changed {
        *op = Some(Op::Transform(label));
    }
}

/// Distance along the ray, for both sides of the triangle.
fn ray_triangle(start: Vec3, dir: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Option<f32> {
    let (ab, ac) = (b - a, c - a);
    let p = dir.cross(ac);
    let det = ab.dot(p);
    if det.abs() < 1e-12 {
        return None;
    }
    let s = (start - a) / det;
    let u = s.dot(p);
    let q = s.cross(ab);
    let v = dir.dot(q);
    let t = ac.dot(q);
    (u >= 0.0 && v >= 0.0 && u + v <= 1.0 && t > 0.0).then_some(t)
}

#[cfg(test)]
mod tests {
    use super::super::editor::tests::Fixture;
    use super::*;
    use crate::rw::edit::tests::{sample_dff, sample_dff_with};

    fn with_model(tag: &str) -> Fixture {
        with_bytes(tag, &sample_dff())
    }

    pub(super) fn with_bytes(tag: &str, dff: &[u8]) -> Fixture {
        let mut f = Fixture::new(tag);
        let path = f.file("door.dff", dff);
        f.app.import_files(&[path]);
        f.settle();
        f.app.run_edit(EditAction::Save);
        f.settle();
        f.app.inspector_tab = InspectorTab::Edit;
        f.frame(vec![]);
        assert!(f.app.edit.is_some());
        f
    }

    pub(super) fn stored(f: &Fixture) -> DffDoc {
        let e = f.app.entries.iter().find(|e| e.name == "door.dff").unwrap();
        DffDoc::parse(&e.source.read().unwrap()).unwrap()
    }

    pub(super) fn select(f: &mut Fixture, part: usize) {
        f.app.run_op(Op::Select(Some(Target::Part(part))));
    }

    pub(super) fn ctrl(f: &mut Fixture, key: Key) {
        f.key(key, egui::Modifiers::COMMAND | egui::Modifiers::CTRL);
    }

    #[test]
    fn edit_reaches_the_file_only_on_save_and_can_be_undone() {
        let mut f = with_model("edit_save");
        let original = stored(&f).to_bytes();
        select(&mut f, 1);
        // One drag of one control: several changes, one undo step
        for x in [0.1, 0.2, 0.5] {
            f.app.edit.as_mut().unwrap().transform.move_by[0] = x;
            f.app.run_op(Op::Transform("x".into()));
            f.frame(vec![]);
        }
        let moved = |d: &DffDoc, part| d.part_center(part).unwrap().x;
        assert!((moved(&stored(&f), 1) - 0.5).abs() < 1e-4);
        assert!((moved(&stored(&f), 2) - 0.5).abs() < 1e-4, "damaged version follows");
        let on_disk = || Archive::open(&f.dir.join("t.img")).unwrap().entries[3].source.read().unwrap();
        assert!(on_disk() == original);
        assert!(f.app.archive.as_ref().unwrap().dirty);

        ctrl(&mut f, Key::Z);
        assert!(stored(&f).to_bytes() == original);
        ctrl(&mut f, Key::Y);
        assert!((moved(&stored(&f), 1) - 0.5).abs() < 1e-4);
        ctrl(&mut f, Key::S);
        f.settle();
        let saved = Archive::open(&f.dir.join("t.img")).unwrap().entries[3].source.read().unwrap();
        assert!((moved(&DffDoc::parse(&saved).unwrap(), 1) - 0.5).abs() < 1e-4);
        // The session goes on after saving
        f.frame(vec![]);
        ctrl(&mut f, Key::Z);
        assert!((moved(&stored(&f), 1)).abs() < 1e-4);
        assert!(f.app.archive.as_ref().unwrap().dirty);
    }

    /// A real mouse click, spread over frames as the window delivers it.
    fn mouse_click(f: &mut Fixture, pos: egui::Pos2) {
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        f.frame(vec![egui::Event::PointerMoved(pos)]);
        f.frame(vec![button(true)]);
        f.frame(vec![button(false)]);
        f.frame(vec![]);
    }

    #[test]
    fn clicking_a_row_selects_that_part() {
        // Long enough for the list to scroll inside the scrolling panel
        let mut f = with_bytes("edit_rows", &sample_dff_with(14));
        // The last one is clicked again while it is selected
        for part in [1, 2, 5, 0, 0] {
            let pos = f.app.edit.as_ref().unwrap().row_at[part];
            mouse_click(&mut f, pos);
            let target = f.app.edit.as_ref().unwrap().target;
            assert_eq!(target, Some(Target::Part(part)), "clicked {pos:?}");
        }
    }

    #[test]
    fn delete_key_removes_the_part_never_the_file() {
        let mut f = with_model("edit_delete");
        select(&mut f, 1);
        f.key(Key::Delete, Default::default());
        f.frame(vec![]);
        let names: Vec<_> = stored(&f).parts().into_iter().map(|p| p.name).collect();
        assert_eq!(names, ["chassis"], "both versions of the door are gone");
        f.key(Key::Delete, Default::default());
        assert_eq!(f.app.entries.len(), 4);
        // The last part stays, with a message instead
        select(&mut f, 0);
        f.key(Key::Delete, Default::default());
        assert_eq!(stored(&f).parts().len(), 1);
        assert!(f.app.edit.as_ref().unwrap().error.is_some());
        ctrl(&mut f, Key::Z);
        assert_eq!(stored(&f).parts().len(), 3);

        // Two removals are two steps
        for part in [2, 1] {
            f.app.run_op(Op::Select(Some(Target::Part(part))));
            f.app.edit.as_mut().unwrap().with_counterpart = false;
            f.key(Key::Delete, Default::default());
        }
        assert_eq!(stored(&f).parts().len(), 1);
        ctrl(&mut f, Key::Z);
        assert_eq!(stored(&f).parts().len(), 2);
    }

    #[test]
    fn material_change_applies_to_both_versions() {
        let mut f = with_model("edit_material");
        select(&mut f, 1);
        let s = f.app.edit.as_ref().unwrap();
        let old = s.doc.materials(1).unwrap()[0].clone();
        let op = f.app.recolor(s, 1, 0, &old, [5, 6, 7, 255]);
        f.app.run_op(op);
        f.frame(vec![]);
        let doc = stored(&f);
        assert_eq!(doc.materials(1).unwrap()[0].color, [5, 6, 7, 255]);
        assert_eq!(doc.materials(2).unwrap()[0].color, [5, 6, 7, 255]);
        assert_eq!(doc.materials(0).unwrap()[0].color, old.color);
    }

    #[test]
    fn clicking_the_view_selects_the_part_in_front() {
        let mut f = with_model("edit_pick");
        // Look straight at the door from above
        f.app.model_rot_deg = [0.0; 3];
        f.app.camera.target = Vec3::new(0.5, 3.0, -2.5);
        f.app.camera.distance = 5.0;
        f.app.camera.pitch = 1.5;
        f.app.pick_part([0.0, 0.0], 1.0);
        assert_eq!(f.app.edit.as_ref().unwrap().target, Some(Target::Part(1)));
        f.app.pick_part([0.95, 0.95], 1.0);
        assert_eq!(f.app.edit.as_ref().unwrap().target, None);
    }

    #[test]
    fn switching_models_closes_the_session_but_keeps_the_edit() {
        let mut f = with_model("edit_switch");
        select(&mut f, 0);
        f.app.remove_selected_part();
        f.frame(vec![]);
        f.click("b.txd", Default::default());
        f.settle();
        assert!(f.app.edit.is_none() || !f.app.editing_model() || f.app.loaded_dff.is_none());
        f.click("door.dff", Default::default());
        f.settle();
        f.frame(vec![]);
        assert_eq!(f.app.edit.as_ref().unwrap().doc.parts().len(), 2);
        ctrl(&mut f, Key::Z);
        assert_eq!(stored(&f).parts().len(), 3);
    }
}
