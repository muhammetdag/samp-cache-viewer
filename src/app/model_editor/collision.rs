//! Showing and editing the invisible collision model.

use super::region::{y_up, View};
use super::*;
use crate::renderer::Overlay;
use crate::rw::edit::Item;
use egui::Pos2;

const PLATE: [f32; 3] = [0.30, 0.62, 1.0];
const BLOCK: [f32; 3] = [0.98, 0.84, 0.30];
const SPHERE: [f32; 3] = [0.36, 0.88, 0.50];
const SELECTED: [f32; 3] = [1.0, 0.55, 0.12];
const OPENING: [f32; 3] = [0.85, 0.40, 1.0];

/// The collision model and what is selected on it, while `Target::Collision` is chosen.
#[derive(Default)]
pub(super) struct CollisionView {
    /// As it is in `EditSession::base`
    pub base: Option<Collision>,
    /// As it is on screen
    pub shown: Option<Collision>,
    pub items: Vec<Item>,
    pub selected: Vec<bool>,
    pub opening: Option<Opening>,
    pub overlay: Option<Arc<Overlay>>,
}

/// One edge of the opening, dragged in the 3D view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Edge {
    axis: usize,
    high: bool,
}

const EDGES: [Edge; 4] = [
    Edge { axis: 0, high: false },
    Edge { axis: 0, high: true },
    Edge { axis: 1, high: false },
    Edge { axis: 1, high: true },
];

impl Edge {
    fn value(self, o: &mut Opening) -> &mut f32 {
        if self.high {
            &mut o.max[self.axis]
        } else {
            &mut o.min[self.axis]
        }
    }

    pub fn moved(self, start: &Opening, by: Vec3) -> Opening {
        let mut o = *start;
        *self.value(&mut o) += by[self.axis];
        // The edges never pass each other
        let (min, max) = (o.min[self.axis], o.max[self.axis]);
        if self.high {
            o.max[self.axis] = max.max(min + 0.3);
        } else {
            o.min[self.axis] = min.min(max - 0.3);
        }
        o
    }

    /// Metres along the axis for each point to the right and down.
    pub fn per_point(self, view: &View, p: Vec3) -> Option<Vec2> {
        let d = view.on_screen(p + Vec3::AXES[self.axis])? - view.on_screen(p)?;
        // Seen from the end there is no direction to drag it in
        (d.length() > 4.0).then(|| d / d.length_sq())
    }

    fn position(self, o: &Opening, z: f32) -> Vec3 {
        let mut p = Vec3::new((o.min[0] + o.max[0]) * 0.5, (o.min[1] + o.max[1]) * 0.5, z);
        p[self.axis] = if self.high { o.max[self.axis] } else { o.min[self.axis] };
        p
    }
}

impl CollisionView {
    pub fn chosen(&self) -> usize {
        self.selected.iter().filter(|s| **s).count()
    }

    pub fn draw_overlay(&mut self) {
        let Some(c) = &self.shown else {
            self.overlay = None;
            return;
        };
        let mut out = Overlay { on_top: true, ..Default::default() };
        let push = |list: &mut Vec<f32>, p: Vec3, color: [f32; 3], alpha: f32| {
            list.extend(y_up(p).to_array());
            list.extend(color);
            list.push(alpha);
        };
        for (item, selected) in self.items.iter().zip(&self.selected) {
            let own = match item {
                Item::Plate(_) => PLATE,
                Item::Block(_) => BLOCK,
                Item::Sphere(_) => SPHERE,
            };
            let color = if *selected { SELECTED } else { own };
            let strength = if *selected { 2.2 } else { 1.0 };
            match item {
                Item::Plate(list) => {
                    for v in list.iter().filter_map(|&i| c.triangles.get(i)).map(|t| t.v) {
                        for i in 0..3 {
                            push(&mut out.triangles, v[i], color, 0.17 * strength);
                            push(&mut out.lines, v[i], color, 0.45 * strength);
                            push(&mut out.lines, v[(i + 1) % 3], color, 0.45 * strength);
                        }
                    }
                }
                Item::Block(i) => {
                    let b = &c.blocks[*i];
                    draw_box(&mut out, b.min, b.max, color, 0.10 * strength, 0.5 * strength);
                }
                Item::Sphere(i) => {
                    let s = &c.spheres[*i];
                    let point = |ring: usize, step: usize| {
                        let up = std::f32::consts::PI * ring as f32 / 8.0;
                        let around = std::f32::consts::TAU * step as f32 / 16.0;
                        Vec3::new(up.sin() * around.cos(), up.sin() * around.sin(), up.cos())
                    };
                    for ring in 0..8 {
                        for step in 0..16 {
                            let q = [
                                point(ring, step),
                                point(ring + 1, step),
                                point(ring + 1, step + 1),
                                point(ring, step + 1),
                            ];
                            for n in [q[0], q[1], q[2], q[0], q[2], q[3]] {
                                let shade = color.map(|v| v * (0.65 + 0.35 * n.z));
                                push(&mut out.triangles, s.center + n * s.radius, shade, 0.045 * strength);
                            }
                        }
                    }
                    for axis in 0..3 {
                        let on = |i: usize| {
                            let (sin, cos) = (std::f32::consts::TAU * i as f32 / 28.0).sin_cos();
                            let mut p = Vec3::ZERO;
                            p[(axis + 1) % 3] = cos * s.radius;
                            p[(axis + 2) % 3] = sin * s.radius;
                            s.center + p
                        };
                        for i in 0..28 {
                            push(&mut out.lines, on(i), color, 0.22 * strength);
                            push(&mut out.lines, on(i + 1), color, 0.22 * strength);
                        }
                    }
                }
            }
        }
        if let Some(o) = &self.opening {
            let low = Vec3::new(o.min[0], o.min[1], o.floor);
            let high = Vec3::new(o.max[0], o.max[1], c.height_over(o));
            draw_box(&mut out, low, high, OPENING, 0.10, 0.9);
        }
        self.overlay = Some(Arc::new(out));
    }

    /// Items under a ray, the nearest first.
    fn hits(&self, start: Vec3, dir: Vec3) -> Vec<usize> {
        let Some(c) = &self.shown else {
            return Vec::new();
        };
        let mut found: Vec<(f32, usize)> = Vec::new();
        for (n, item) in self.items.iter().enumerate() {
            let distance = match item {
                Item::Plate(list) => list
                    .iter()
                    .filter_map(|&i| c.triangles.get(i))
                    .filter_map(|t| ray_triangle(start, dir, t.v[0], t.v[1], t.v[2]))
                    .reduce(f32::min),
                Item::Block(i) => {
                    let b = &c.blocks[*i];
                    let (a, z) = ((b.min - start) / dir, (b.max - start) / dir);
                    let near = a.min(z).max_element();
                    (near > 0.0 && near <= a.max(z).min_element()).then_some(near)
                }
                Item::Sphere(i) => {
                    let s = &c.spheres[*i];
                    let to = s.center - start;
                    let along = to.dot(dir);
                    let half = s.radius * s.radius - (to.length_squared() - along * along);
                    (half >= 0.0 && along > 0.0).then(|| along - half.sqrt())
                }
            };
            found.extend(distance.map(|d| (d, n)));
        }
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        found.into_iter().map(|(_, n)| n).collect()
    }

    /// The selection after a click. Clicking the same place again goes on to what is behind.
    fn after_click(&self, hits: &[usize], toggle: bool) -> Vec<bool> {
        let mut out = self.selected.clone();
        if toggle {
            if let Some(&n) = hits.first() {
                out[n] = !out[n];
            }
            return out;
        }
        out.fill(false);
        let current = match self.chosen() {
            1 => hits.iter().position(|&n| self.selected[n]),
            _ => None,
        };
        let next = current.map_or(0, |i| (i + 1) % hits.len());
        if let Some(&n) = hits.get(next) {
            out[n] = true;
        }
        out
    }

    /// Height at which the edges of the opening are shown.
    fn edge_height(&self, o: &Opening) -> f32 {
        self.shown.as_ref().map_or(o.floor, |c| c.height_over(o))
    }

    pub fn edge_points(&self, view: &View) -> Vec<(Edge, Vec3, Pos2)> {
        let Some(o) = &self.opening else {
            return Vec::new();
        };
        let z = self.edge_height(o);
        EDGES
            .into_iter()
            .filter_map(|e| {
                let p = e.position(o, z);
                Some((e, p, view.on_screen(p)?))
            })
            .collect()
    }
}

fn draw_box(out: &mut Overlay, min: Vec3, max: Vec3, color: [f32; 3], fill: f32, line: f32) {
    let corner = |i: usize| {
        let pick = |bit: usize, a: f32, b: f32| if i & bit == 0 { a } else { b };
        Vec3::new(pick(1, min.x, max.x), pick(2, min.y, max.y), pick(4, min.z, max.z))
    };
    let push = |list: &mut Vec<f32>, i: usize, alpha: f32| {
        list.extend(y_up(corner(i)).to_array());
        list.extend(color);
        list.push(alpha);
    };
    for [a, b, c, d] in [[0, 1, 3, 2], [4, 5, 7, 6], [0, 1, 5, 4], [2, 3, 7, 6], [0, 2, 6, 4], [1, 3, 7, 5]] {
        [a, b, c, a, c, d].into_iter().for_each(|i| push(&mut out.triangles, i, fill));
    }
    for i in 0..8 {
        for bit in [1, 2, 4] {
            if i & bit == 0 {
                push(&mut out.lines, i, line);
                push(&mut out.lines, i | bit, line);
            }
        }
    }
}

fn item_name(c: &Collision, item: &Item) -> (String, String) {
    let (min, max) = c.item_bounds(item);
    let size = max - min;
    match item {
        Item::Plate(_) => {
            let place = if size.z < 0.35 && size.x.min(size.y) > size.z {
                if (min.z + max.z) * 0.5 > (c.min.z + c.max.z) * 0.5 {
                    "üst"
                } else {
                    "alt"
                }
            } else if size.x < 0.1 || size.y < 0.1 {
                "duvar"
            } else {
                "eğimli"
            };
            let info = format!("{:.2} × {:.2} m", size.x, size.y.max(if size.y < 0.1 { size.z } else { 0.0 }));
            (format!("Levha ({place})"), info)
        }
        Item::Block(_) => ("Kutu".into(), format!("{:.2} × {:.2} × {:.2} m", size.x, size.y, size.z)),
        Item::Sphere(_) => {
            let y = (min.y + max.y) * 0.5;
            let third = (c.max.y - c.min.y) / 6.0;
            let middle = (min.x + max.x) * 0.5;
            let along = if y > third { "ön" } else if y < -third { "arka" } else { "orta" };
            let across = if middle > 0.1 { " sağ" } else if middle < -0.1 { " sol" } else { "" };
            (format!("Küre ({along}{across})"), format!("yarıçap {:.2} m", size.x * 0.5))
        }
    }
}

impl EditSession {
    pub(super) fn editing_collision(&self) -> bool {
        self.target == Some(Target::Collision)
    }

    pub(super) fn reload_collision(&mut self) {
        if !self.editing_collision() {
            self.collision = CollisionView::default();
            return;
        }
        match self.doc.collision() {
            Ok(c) => {
                let view = &mut self.collision;
                view.items = c.as_ref().map(Collision::items).unwrap_or_default();
                if view.selected.len() != view.items.len() {
                    view.selected = vec![false; view.items.len()];
                }
                view.shown = c.clone();
                view.base = c;
                view.draw_overlay();
            }
            Err(e) => {
                self.collision = CollisionView::default();
                self.error = Some(e.message);
            }
        }
    }

    pub(super) fn transform_collision(&mut self, doc: &mut DffDoc) -> RwResult<()> {
        let view = &mut self.collision;
        let Some(base) = &view.base else {
            return Ok(());
        };
        let new = if self.transform == Transform::default() {
            base.clone()
        } else {
            let new = base.transformed(&view.items, &view.selected, &self.transform)?;
            doc.set_collision(&new)?;
            new
        };
        view.shown = Some(new);
        view.draw_overlay();
        Ok(())
    }

    pub(super) fn collision_center(&self) -> Option<Vec3> {
        let view = &self.collision;
        view.base.as_ref()?.center_of(&view.items, &view.selected)
    }
}

impl SampCacheApp {
    pub(super) fn click_collision(&self, view: &View, at: Pos2, toggle: bool) -> Option<Vec<bool>> {
        let s = self.edit.as_ref().filter(|s| s.editing_collision())?;
        let (start, dir) = view.ray(at)?;
        let hits = s.collision.hits(start, dir);
        Some(s.collision.after_click(&hits, toggle))
    }

    /// Marks the hole in the visible roof, or the rear half if there is none.
    pub(super) fn find_opening(&mut self) {
        let mut visible = Vec::new();
        self.each_visible_mesh(|mesh| {
            for t in mesh.indices.chunks_exact(3) {
                visible.push([t[0], t[1], t[2]].map(|i| region::z_up(Vec3::from(mesh.vertices[i as usize].pos))));
            }
        });
        let Some(s) = self.edit.as_mut() else {
            return;
        };
        if let Some(c) = &s.collision.base {
            s.collision.opening = Some(c.find_opening(&visible).unwrap_or_else(|| c.default_opening()));
            s.collision.draw_overlay();
        }
    }

    pub(super) fn draw_collision_panel(&mut self, ui: &mut egui::Ui, s: &mut EditSession, op: &mut Option<Op>) -> bool {
        let small = |text: &str| RichText::new(text).size(11.5);
        let muted = |ui: &mut egui::Ui, text: &str| {
            ui.label(RichText::new(text).size(11.5).color(TEXT_MUTED));
        };
        let Some(shown) = s.collision.shown.clone() else {
            muted(ui, "Bu modelin içinde çarpışma yok. Araçlarda modelin içindedir, eşyalarda ayrı bir COL dosyasında olur.");
            return false;
        };
        muted(ui, "Oyunda çarptığın ve üstünde durduğun görünmez şekil. Görünen modeli silmek bunu değiştirmez.");
        ui.add_space(6.0);

        section_header(ui, "BURAYI AÇ");
        let mut find = false;
        let mut changed = false;
        if let Some(o) = &mut s.collision.opening {
            muted(ui, "Mor kutunun içi boşaltılır. Kenarlarındaki noktalardan çek ya da değer gir.");
            egui::Grid::new("opening").num_columns(4).spacing([6.0, 5.0]).show(ui, |ui| {
                let mut field = |ui: &mut egui::Ui, label: &str, v: &mut f32| {
                    ui.label(small(label).color(TEXT_MUTED));
                    let drag = egui::DragValue::new(v).speed(0.01).range(-100.0..=100.0).fixed_decimals(2).suffix(" m");
                    changed |= ui.add_sized([72.0, 20.0], drag).changed();
                };
                field(ui, "Sol", &mut o.min[0]);
                field(ui, "Sağ", &mut o.max[0]);
                ui.end_row();
                field(ui, "Arka", &mut o.min[1]);
                field(ui, "Ön", &mut o.max[1]);
                ui.end_row();
                field(ui, "Zemin", &mut o.floor);
                ui.end_row();
            });
            let tip = "Ayakların basacağı yükseklik. Yükseltirsen üstü daha çok dışarıda kalırsın ve çıkmak kolaylaşır.";
            ui.label(RichText::new(tip).size(11.0).color(TEXT_DIM));
            let o = *o;
            ui.horizontal(|ui| {
                let open = egui::Button::new(RichText::new(format!("{}  Burayı aç", ic::SCISSORS)).color(Color32::WHITE))
                    .fill(ACCENT_SOFT);
                let tip = "Üstteki levhayı keser, içini boşaltır; çevresine duvar ve küçük küreler koyar";
                if ui.add(open).on_hover_text(tip).clicked() {
                    *op = Some(Op::Open(o));
                }
                find = ui.button(small("Boş yeri bul")).on_hover_text("Görünen tavanda sildiğin yeri arar").clicked();
                if ui.button(small("Vazgeç")).clicked() {
                    s.collision.opening = None;
                    changed = true;
                }
            });
        } else {
            muted(ui, "Tavanda sildiğin yerin çarpışmasını da açar; içine girip durabilirsin.");
            find = ui.button(format!("{}  Açılacak yeri göster", ic::SCISSORS)).clicked();
        }
        if changed {
            s.collision.draw_overlay();
        }
        ui.add_space(8.0);
        ui.separator();
        ui.add_space(6.0);

        section_header(ui, &format!("ÇARPIŞMA PARÇALARI ({})", s.collision.items.len()));
        let hint = "Tıkla: seç. Ctrl+tık: ekle ya da çıkar. Aynı yere yine tıkla: arkasındakini seç.";
        ui.label(RichText::new(hint).size(11.0).color(TEXT_DIM));
        self.draw_collision_list(ui, s, &shown, op);
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let all = |f: fn(&Item) -> bool| s.collision.items.iter().map(f).collect::<Vec<_>>();
            if ui.button(small("Bütün küreler")).clicked() {
                *op = Some(Op::Selection(all(|i| matches!(i, Item::Sphere(_)))));
            }
            if ui.add_enabled(s.collision.chosen() > 0, egui::Button::new(small("Temizle"))).on_hover_text("Esc").clicked() {
                *op = Some(Op::Selection(all(|_| false)));
            }
        });
        if shown.spheres.is_empty() && shown.blocks.is_empty() {
            let text = "Hiç küre kalmadı: araç duvarların ve diğer araçların içinden geçebilir.";
            ui.label(RichText::new(text).size(11.0).color(WARNING));
        }
        if s.collision.chosen() > 0 {
            ui.add_space(6.0);
            ui.label(small(&format!("{} parça seçili", s.collision.chosen())).color(TEXT_PRIMARY));
            draw_transform(ui, &mut s.transform, true, None, op);
            let remove = egui::Button::new(RichText::new(format!("{}  Seçilenleri Sil", ic::TRASH)).color(DANGER));
            if ui.add(remove).on_hover_text("Delete").clicked() {
                *op = Some(Op::Remove);
            }
        }
        find
    }

    fn draw_collision_list(&self, ui: &mut egui::Ui, s: &mut EditSession, shown: &Collision, op: &mut Option<Op>) {
        let toggle = ui.input(|i| i.modifiers.command);
        let scroll = std::mem::take(&mut s.scroll_to_target);
        let first = s.collision.selected.iter().position(|s| *s);
        egui::Frame::NONE
            .fill(BG_APP)
            .corner_radius(CornerRadius::same(6))
            .inner_margin(egui::Margin::same(4))
            .show(ui, |ui| {
                ScrollArea::vertical()
                    .id_salt("collision_items")
                    .max_height(170.0)
                    .drag_to_scroll(false)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for (n, item) in s.collision.items.iter().enumerate() {
                            let (name, info) = item_name(shown, item);
                            let resp = list_row(ui, &name, &info, s.collision.selected[n]);
                            if scroll && first == Some(n) {
                                resp.scroll_to_me(None);
                            }
                            if resp.clicked() {
                                let mut new = s.collision.selected.clone();
                                if !toggle {
                                    new.fill(false);
                                }
                                new[n] = !toggle || !s.collision.selected[n];
                                *op = Some(Op::Selection(new));
                            }
                        }
                    });
            });
    }
}

#[cfg(test)]
mod tests {
    use super::super::region::tests::{at, drag};
    use super::super::tests::{ctrl, select, stored, with_bytes};
    use super::*;
    use crate::app::editor::tests::Fixture;
    use crate::rw::edit::collision_tests::{car, dff_with, has_room};

    fn open(tag: &str) -> Fixture {
        let mut f = with_bytes(tag, &dff_with(&car()));
        f.app.model_rot_deg = [0.0; 3];
        f.app.config.auto_rotate = false;
        f.app.camera.target = Vec3::ZERO;
        f.app.camera.distance = 12.0;
        f.app.camera.yaw = std::f32::consts::FRAC_PI_2;
        f.app.camera.pitch = 1.5;
        f.app.run_op(Op::Select(Some(Target::Collision)));
        f.frame(vec![]);
        f
    }

    fn view(f: &mut Fixture) -> &mut CollisionView {
        &mut f.app.edit.as_mut().unwrap().collision
    }

    fn click(f: &mut Fixture, p: Pos2, modifiers: egui::Modifiers) {
        drag(f, egui::PointerButton::Primary, &[p], modifiers);
    }

    fn collision(f: &Fixture) -> Collision {
        stored(f).collision().unwrap().unwrap()
    }

    const NONE: egui::Modifiers = egui::Modifiers::NONE;

    #[test]
    fn clicking_goes_deeper_and_ctrl_adds() {
        let mut f = open("col_click");
        assert_eq!(view(&mut f).items.len(), 16);
        let before = collision(&f);
        let p = at(&f, [0.55, -0.9, 1.0]);
        let mut seen = Vec::new();
        for _ in 0..3 {
            click(&mut f, p, NONE);
            let v = view(&mut f);
            assert_eq!(v.chosen(), 1);
            seen.push(v.items[v.selected.iter().position(|s| *s).unwrap()].clone());
        }
        assert!(seen.contains(&Item::Plate(vec![0, 1])), "{seen:?}");
        assert!(seen.iter().any(|i| matches!(i, Item::Sphere(_))), "{seen:?}");
        assert!(seen[0] != seen[1] && seen[1] != seen[2] && seen[0] != seen[2]);
        assert!(collision(&f) == before, "clicking on the arrows moves nothing");
        let q = at(&f, [0.7, 2.8, 0.6]);
        click(&mut f, q, egui::Modifiers::COMMAND | egui::Modifiers::CTRL);
        assert_eq!(view(&mut f).chosen(), 2);
        // Nothing there
        let empty = at(&f, [2.5, 0.0, 0.0]);
        click(&mut f, empty, NONE);
        assert_eq!(view(&mut f).chosen(), 0);
        assert!(f.app.edit.as_ref().unwrap().editing_collision(), "stays in this mode");
    }

    #[test]
    fn moving_deleting_and_undoing() {
        let mut f = open("col_edit");
        let before = collision(&f);
        let picture = parse_dff(&stored(&f).to_bytes()).unwrap().total_triangles;
        let roof: Vec<bool> = (0..16).map(|i| i == 0).collect();
        f.app.run_op(Op::Selection(roof.clone()));
        f.frame(vec![]);
        // Pull the red arrow
        let start = at(&f, [0.0, -1.0, 1.0]) + Vec2::new(55.0, 0.0);
        drag(&mut f, egui::PointerButton::Primary, &[start, start + Vec2::new(40.0, 0.0)], NONE);
        let moved = collision(&f);
        let by = moved.triangles[0].v[0] - before.triangles[0].v[0];
        assert!(by.x > 0.2 && by.y.abs() < 1e-3 && by.z.abs() < 1e-3, "{by}");
        assert_eq!(moved.spheres, before.spheres);
        ctrl(&mut f, Key::Z);
        assert!(collision(&f) == before);
        assert_eq!(view(&mut f).selected, roof);

        f.key(Key::Delete, Default::default());
        assert_eq!(collision(&f).triangles.len(), 4);
        // Nothing is selected now, and the model itself must stay
        f.key(Key::Delete, Default::default());
        assert!(f.app.edit.as_ref().unwrap().error.is_some());
        assert_eq!(parse_dff(&stored(&f).to_bytes()).unwrap().total_triangles, picture);
        ctrl(&mut f, Key::Z);
        assert!(collision(&f) == before);
        f.key(Key::Escape, Default::default());
        assert!(f.app.edit.as_ref().unwrap().editing_collision());
        f.key(Key::Escape, Default::default());
        assert!(f.app.edit.as_ref().unwrap().target.is_none());
    }

    #[test]
    fn opening_is_shown_dragged_and_applied() {
        let mut f = open("col_open");
        let before = collision(&f);
        f.app.find_opening();
        f.frame(vec![]);
        let o = view(&mut f).opening.unwrap();
        let z = view(&mut f).edge_height(&o);
        let edge = at(&f, [o.max[0], (o.min[1] + o.max[1]) * 0.5, z]);
        drag(&mut f, egui::PointerButton::Primary, &[edge, edge + Vec2::new(-10.0, 25.0)], NONE);
        let new = view(&mut f).opening.unwrap();
        assert!(new.max[0] < o.max[0] - 0.05, "{o:?} -> {new:?}");
        assert_eq!((new.min, new.max[1], new.floor), (o.min, o.max[1], o.floor));
        assert!(collision(&f) == before, "only shown so far");

        f.app.run_op(Op::Open(o));
        f.frame(vec![]);
        let p = Vec3::new((o.min[0] + o.max[0]) * 0.5, (o.min[1] + o.max[1]) * 0.5, o.floor);
        assert!(!has_room(&before, p) && has_room(&collision(&f), p));
        assert!(view(&mut f).opening.is_none());
        f.app.run_op(Op::Open(o));
        assert!(f.app.edit.as_ref().unwrap().error.is_some());
        ctrl(&mut f, Key::Z);
        assert!(collision(&f) == before);
    }

    #[test]
    fn models_without_collision_say_so() {
        let mut f = with_bytes("col_none", &crate::rw::edit::tests::panel_dff());
        let before = stored(&f).to_bytes();
        f.app.run_op(Op::Select(Some(Target::Collision)));
        f.frame(vec![]);
        f.app.find_opening();
        f.key(Key::Delete, Default::default());
        assert!(stored(&f).to_bytes() == before);
        select(&mut f, 0);
        assert!(f.app.part_selected());
    }
}
