//! Selecting and editing some triangles of a part, and the arrows that move a selection.

use super::*;
use crate::renderer::Overlay;
use super::collision::Edge;
use crate::rw::edit::{Influence, Opening, PartMesh};
use egui::{Pos2, Rect};
use glam::Mat4;

/// Length of the arrows on screen, in points
const ARROW: f32 = 78.0;
const AXES: [(Vec3, Color32); 3] = [
    (Vec3::X, Color32::from_rgb(240, 84, 84)),
    (Vec3::Y, Color32::from_rgb(92, 214, 110)),
    (Vec3::Z, Color32::from_rgb(88, 156, 255)),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Tool {
    Brush,
    Box,
    Surface,
}

/// Editing of single triangles: the tools, and what they have selected on the chosen part.
pub(super) struct Region {
    pub on: bool,
    pub tool: Tool,
    /// Points
    pub brush: f32,
    /// Degrees
    pub angle: f32,
    /// Metres
    pub falloff: f32,
    pub symmetric: bool,
    /// Select what is hidden behind something else too
    pub through: bool,
    /// Metres outwards
    pub inflate: f32,
    /// The part as it is in `EditSession::base`
    pub mesh: PartMesh,
    /// The part as it is on screen
    pub shown: PartMesh,
    pub selected: Vec<bool>,
    /// `selected` and, when both sides are edited, its mirror image
    pub effective: Vec<bool>,
    pub influence: Option<Influence>,
    pub overlay: Option<Arc<Overlay>>,
}

impl Default for Region {
    fn default() -> Self {
        Self {
            on: false,
            tool: Tool::Brush,
            brush: 28.0,
            angle: 30.0,
            falloff: 0.1,
            symmetric: false,
            through: false,
            inflate: 0.0,
            mesh: PartMesh::default(),
            shown: PartMesh::default(),
            selected: Vec::new(),
            effective: Vec::new(),
            influence: None,
            overlay: None,
        }
    }
}

pub(super) fn y_up(v: Vec3) -> Vec3 {
    Vec3::new(v.x, v.z, -v.y)
}

pub(super) fn z_up(v: Vec3) -> Vec3 {
    Vec3::new(v.x, -v.z, v.y)
}

impl Region {
    pub fn count(&self) -> usize {
        self.effective.iter().filter(|s| **s).count()
    }

    /// Follows a changed selection. While it is still being painted the falloff is left out.
    pub fn refresh(&mut self, finished: bool) {
        self.effective = if self.symmetric {
            self.mesh.with_mirror(&self.selected)
        } else {
            self.selected.clone()
        };
        self.influence = if finished {
            self.mesh.influence(&self.selected, self.falloff, self.symmetric)
        } else {
            None
        };
        self.draw_overlay();
    }

    pub fn draw_overlay(&mut self) {
        let mut out = Overlay::default();
        let push = |list: &mut Vec<f32>, p: Vec3, color: [f32; 4]| {
            list.extend(y_up(p).to_array());
            list.extend(color);
        };
        for (f, face) in self.shown.faces.iter().enumerate() {
            let corners = self.shown.corners(f);
            for (i, j) in [(0, 1), (1, 2), (2, 0)] {
                push(&mut out.lines, corners[i], [0.55, 0.78, 1.0, 0.18]);
                push(&mut out.lines, corners[j], [0.55, 0.78, 1.0, 0.18]);
            }
            let alpha = if self.effective[f] {
                [0.55; 3]
            } else if let Some(i) = &self.influence {
                face.v.map(|v| i.weight(v as usize) * 0.4)
            } else {
                continue;
            };
            if alpha != [0.0; 3] {
                for (p, a) in corners.into_iter().zip(alpha) {
                    push(&mut out.triangles, p, [1.0, 0.55, 0.12, a]);
                }
            }
        }
        self.overlay = Some(Arc::new(out));
    }
}

/// What the left mouse button is doing in the 3D view.
pub(super) enum Stroke3d {
    Camera,
    Paint { remove: bool, depth: Option<Depth>, last: Pos2 },
    Box { from: Pos2, remove: bool },
    /// Distance moved in the game's axes for each point to the right and down
    Move { from: Pos2, start: [f32; 3], per_point: [Vec3; 2] },
    Edge { from: Pos2, start: Opening, edge: Edge, per_point: Vec2 },
}

/// Where model points (Z up) are in the 3D view.
pub(super) struct View {
    to_screen: Mat4,
    rect: Rect,
}

/// A point on screen with 1 / distance, which is linear across a triangle on screen.
#[derive(Clone, Copy)]
struct Spot {
    at: Vec2,
    near: f32,
}

impl View {
    fn project(&self, p: Vec3) -> Option<Spot> {
        let c = self.to_screen * y_up(p).extend(1.0);
        (c.w > 0.01).then(|| {
            let x = (c.x / c.w * 0.5 + 0.5) * self.rect.width();
            let y = (0.5 - c.y / c.w * 0.5) * self.rect.height();
            Spot { at: Vec2::new(x, y), near: 1.0 / c.w }
        })
    }

    fn project_face(&self, corners: [Vec3; 3]) -> Option<[Spot; 3]> {
        let [a, b, c] = corners.map(|p| self.project(p));
        Some([a?, b?, c?])
    }

    pub(super) fn on_screen(&self, p: Vec3) -> Option<Pos2> {
        Some(self.rect.min + self.project(p)?.at)
    }

    /// Start and direction of what lies under a point on screen.
    pub(super) fn ray(&self, at: Pos2) -> Option<(Vec3, Vec3)> {
        let p = at - self.rect.min;
        let x = p.x / self.rect.width() * 2.0 - 1.0;
        let y = 1.0 - p.y / self.rect.height() * 2.0;
        let back = self.to_screen.inverse();
        let start = z_up(back.project_point3(Vec3::new(x, y, -1.0)));
        let dir = (z_up(back.project_point3(Vec3::new(x, y, 0.9))) - start).try_normalize()?;
        start.is_finite().then_some((start, dir))
    }

    /// Movement for one point to the right and one down, at the depth of `p`.
    fn per_point(&self, p: Vec3) -> Option<[Vec3; 2]> {
        let ndc = self.to_screen.project_point3(y_up(p));
        let back = self.to_screen.inverse();
        let step = |d: Vec3| z_up(back.project_point3(ndc + d) - y_up(p));
        let out = [
            step(Vec3::new(2.0 / self.rect.width(), 0.0, 0.0)),
            step(Vec3::new(0.0, -2.0 / self.rect.height(), 0.0)),
        ];
        out.iter().all(|v| v.is_finite()).then_some(out)
    }
}

fn cross2(a: Vec2, b: Vec2) -> f32 {
    a.x * b.y - a.y * b.x
}

/// Slope of `near` across a triangle on screen; `None` if it is seen edge-on.
fn slope(t: &[Spot; 3]) -> Option<Vec2> {
    let (ab, ac) = (t[1].at - t[0].at, t[2].at - t[0].at);
    let area = cross2(ab, ac);
    if area.abs() < 1e-6 {
        return None;
    }
    let (db, dc) = (t[1].near - t[0].near, t[2].near - t[0].near);
    Some(Vec2::new(db * ac.y - dc * ab.y, dc * ab.x - db * ac.x) / area)
}

fn contains(t: &[Spot; 3], p: Vec2) -> bool {
    let side = |a: usize, b: usize| cross2(t[b].at - t[a].at, p - t[a].at);
    let s = [side(0, 1), side(1, 2), side(2, 0)];
    s.iter().all(|v| *v >= 0.0) || s.iter().all(|v| *v <= 0.0)
}

/// The nearest thing at every point of the view.
pub(super) struct Depth {
    width: usize,
    height: usize,
    near: Vec<f32>,
}

impl Depth {
    fn new(size: Vec2) -> Self {
        let (width, height) = (size.x.max(1.0) as usize, size.y.max(1.0) as usize);
        Self { width, height, near: vec![0.0; width * height] }
    }

    fn add(&mut self, t: &[Spot; 3]) {
        let Some(slope) = slope(t) else {
            return;
        };
        let min = t[0].at.min(t[1].at).min(t[2].at);
        let max = t[0].at.max(t[1].at).max(t[2].at);
        let x0 = min.x.max(0.0) as usize;
        let y0 = min.y.max(0.0) as usize;
        let x1 = (max.x.max(-1.0) + 1.0).min(self.width as f32) as usize;
        let y1 = (max.y.max(-1.0) + 1.0).min(self.height as f32) as usize;
        for y in y0..y1 {
            for x in x0..x1 {
                let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
                if contains(t, p) {
                    let near = t[0].near + slope.dot(p - t[0].at);
                    let old = &mut self.near[y * self.width + x];
                    *old = old.max(near);
                }
            }
        }
    }

    /// Whether the point `p` of triangle `t` can be seen.
    fn sees(&self, t: &[Spot; 3], p: Vec2) -> bool {
        if p.x < 0.0 || p.y < 0.0 || p.x >= self.width as f32 || p.y >= self.height as f32 {
            return false;
        }
        let Some(slope) = slope(t) else {
            return false;
        };
        let near = t[0].near + slope.dot(p - t[0].at);
        // The buffer holds the depth at the middle of the pixel, not exactly at `p`
        let slack = near * 0.004 + ((slope.x.abs() + slope.y.abs()) * 0.75).min(near * 0.02);
        near + slack >= self.near[p.y as usize * self.width + p.x as usize]
    }
}

/// The point of a triangle nearest to `p` on screen.
fn nearest(t: &[Spot; 3], p: Vec2) -> Vec2 {
    if contains(t, p) && slope(t).is_some() {
        return p;
    }
    [(0, 1), (1, 2), (2, 0)]
        .map(|(a, b)| {
            let (a, d) = (t[a].at, t[b].at - t[a].at);
            let along = ((p - a).dot(d) / d.length_sq().max(1e-9)).clamp(0.0, 1.0);
            a + d * along
        })
        .into_iter()
        .min_by(|a, b| (*a - p).length_sq().total_cmp(&(*b - p).length_sq()))
        .unwrap_or(p)
}

fn seen(depth: Option<&Depth>, t: &[Spot; 3], p: Vec2) -> bool {
    depth.is_none_or(|d| d.sees(t, p))
}

fn under_brush(mesh: &PartMesh, view: &View, depth: Option<&Depth>, at: Vec2, radius: f32) -> Vec<bool> {
    (0..mesh.faces.len())
        .into_par_iter()
        .map(|f| {
            view.project_face(mesh.corners(f)).is_some_and(|t| {
                let p = nearest(&t, at);
                (p - at).length() <= radius && seen(depth, &t, p)
            })
        })
        .collect()
}

fn in_box(mesh: &PartMesh, view: &View, depth: Option<&Depth>, area: Rect) -> Vec<bool> {
    (0..mesh.faces.len())
        .into_par_iter()
        .map(|f| {
            view.project_face(mesh.corners(f)).is_some_and(|t| {
                let middle = (t[0].at + t[1].at + t[2].at) / 3.0;
                area.contains(middle.to_pos2())
                    && (seen(depth, &t, middle)
                        || t.iter().any(|c| seen(depth, &t, middle + (c.at - middle) * 0.7)))
            })
        })
        .collect()
}

/// The front triangle at a point on screen.
fn face_at(mesh: &PartMesh, view: &View, depth: Option<&Depth>, at: Vec2) -> Option<usize> {
    (0..mesh.faces.len())
        .filter_map(|f| {
            let t = view.project_face(mesh.corners(f))?;
            let near = t[0].near + slope(&t)?.dot(at - t[0].at);
            (contains(&t, at) && seen(depth, &t, at)).then_some((f, near))
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(f, _)| f)
}

struct Arrow {
    from: Pos2,
    to: Pos2,
    color: Color32,
    /// Movement in the game's axes for each point to the right and down
    per_point: [Vec3; 2],
}

impl Arrow {
    fn is_at(&self, p: Pos2) -> bool {
        // The middle belongs to the free handle
        let d = self.to - self.from;
        let along = (p - self.from).dot(d) / d.length_sq().max(1e-9);
        (0.12..=1.12).contains(&along) && (self.from + d * along - p).length() < 9.0
    }
}

impl EditSession {
    /// The part whose triangles are being edited.
    pub(super) fn region_part(&self) -> Option<usize> {
        match self.target {
            Some(Target::Part(p)) if self.region.on => Some(p),
            _ => None,
        }
    }

    /// Reads the part again after `doc` changed for good.
    pub(super) fn reload_region(&mut self) {
        self.region.inflate = 0.0;
        self.region.overlay = None;
        self.region.influence = None;
        let Some(part) = self.region_part() else {
            self.region.selected.clear();
            self.region.effective.clear();
            return;
        };
        match self.doc.part_mesh(part) {
            Ok(mesh) => {
                let r = &mut self.region;
                if r.selected.len() != mesh.faces.len() {
                    r.selected = vec![false; mesh.faces.len()];
                }
                r.shown = mesh.clone();
                r.mesh = mesh;
                r.refresh(true);
            }
            Err(e) => {
                self.region.on = false;
                self.error = Some(e.message);
            }
        }
    }

    pub(super) fn set_selection(&mut self, selected: Vec<bool>) {
        if self.editing_collision() {
            if selected.len() == self.collision.items.len() {
                self.collision.selected = selected;
                self.collision.draw_overlay();
                self.scroll_to_target = true;
            }
        } else if self.region_part().is_some() && selected.len() == self.region.mesh.faces.len() {
            self.region.selected = selected;
            self.region.refresh(true);
        }
    }

    pub(super) fn is_transformed(&self) -> bool {
        self.transform != Transform::default() || self.region.inflate != 0.0
    }

    pub(super) fn subdivide(&mut self) -> RwResult<()> {
        let Some(part) = self.region_part() else {
            return Ok(());
        };
        let mut doc = self.doc.clone();
        let selected = doc.subdivide(part, &self.region.effective)?;
        self.doc = doc;
        self.region.selected = selected;
        self.rebase();
        Ok(())
    }

    /// Where the arrows start, in the game's axes.
    fn handle(&self) -> Option<Vec3> {
        let at = match self.target? {
            Target::Dummy(frame) => self.base.frame_position(frame)?,
            Target::Collision => self.collision_center()?,
            Target::Part(_) if self.region.on => self.region.influence.as_ref()?.pivot,
            Target::Part(part) => {
                if self.base.parts().get(part)?.skinned {
                    return None;
                }
                self.base.part_center(part).ok()?
            }
        };
        Some(at + Vec3::from(self.transform.move_by))
    }

    fn arrows(&self, view: &View) -> Option<(Pos2, [Vec3; 2], Vec<Arrow>)> {
        let at = self.handle()?;
        let origin = view.project(at)?.at;
        let per_point = view.per_point(at)?;
        let length = per_point[0].length() * ARROW;
        let from = view.rect.min + origin;
        let arrows = AXES
            .into_iter()
            .filter_map(|(axis, color)| {
                let d = view.project(at + axis * length)?.at - origin;
                // Pointing at the camera: there is no direction to drag it in
                if d.length() < 14.0 {
                    return None;
                }
                let step = d / d.length_sq() * length;
                Some(Arrow { from, to: from + d, color, per_point: [axis * step.x, axis * step.y] })
            })
            .collect();
        Some((from, per_point, arrows))
    }

    fn handle_at(&self, view: &View, p: Pos2) -> Option<[Vec3; 2]> {
        let (origin, free, arrows) = self.arrows(view)?;
        if (p - origin).length() < 10.0 {
            return Some(free);
        }
        arrows.iter().find(|a| a.is_at(p)).map(|a| a.per_point)
    }
}

impl SampCacheApp {
    pub(in crate::app) fn region_active(&self) -> bool {
        self.editing_model() && self.edit.as_ref().is_some_and(|s| s.region_part().is_some())
    }

    /// The left button belongs to the tools of the tab, so the right one turns the camera.
    pub(in crate::app) fn edit_tools_active(&self) -> bool {
        self.region_active() || self.collision_active()
    }

    pub(in crate::app) fn collision_active(&self) -> bool {
        self.editing_model() && self.edit.as_ref().is_some_and(|s| s.editing_collision())
    }

    /// What to draw over the edited part, and how strongly to mark the whole of it.
    pub(in crate::app) fn edit_overlay(&self) -> (Option<Arc<Overlay>>, f32) {
        match self.edit.as_ref().filter(|_| self.edit_tools_active()) {
            Some(s) if s.editing_collision() => (s.collision.overlay.clone(), 0.0),
            Some(s) => (s.region.overlay.clone(), 0.0),
            None => (None, 1.0),
        }
    }

    fn view(&self, rect: Rect) -> Option<View> {
        let center = self.gl_scene.lock().ok()?.center;
        let aspect = rect.width().max(1.0) / rect.height().max(1.0);
        let to_screen = self.camera.proj_matrix(aspect)
            * self.camera.view_matrix()
            * model_matrix(center, self.model_rot_deg);
        Some(View { to_screen, rect })
    }

    fn depth(&self, view: &View) -> Depth {
        let mut depth = Depth::new(view.rect.size());
        self.each_visible_mesh(|mesh| {
            for t in mesh.indices.chunks_exact(3) {
                let corners = [t[0], t[1], t[2]].map(|i| z_up(Vec3::from(mesh.vertices[i as usize].pos)));
                if let Some(t) = view.project_face(corners) {
                    depth.add(&t);
                }
            }
        });
        depth
    }

    /// Handles the left mouse button in the 3D view. False if it is free to turn the camera.
    pub(in crate::app) fn edit_pointer(&mut self, ctx: &egui::Context, resp: &egui::Response, rect: Rect) -> bool {
        if !self.editing_model() || self.edit.is_none() {
            return false;
        }
        #[cfg(test)]
        if let Some(s) = self.edit.as_mut() {
            s.view_rect = rect;
        }
        let Some(view) = self.view(rect) else {
            return false;
        };
        let (down, pos, origin, remove, dragging) = ctx.input(|i| {
            let p = &i.pointer;
            let dragging = p.is_decidedly_dragging();
            (p.primary_down(), p.latest_pos(), p.press_origin(), i.modifiers.command, dragging)
        });
        let Some(pos) = pos else {
            return false;
        };
        let starts = down && resp.is_pointer_button_down_on();
        if starts && self.edit.as_ref().is_some_and(|s| s.stroke.is_none()) {
            self.start_stroke(&view, origin.unwrap_or(pos), remove);
        }
        let Some(mut stroke) = self.edit.as_mut().and_then(|s| s.stroke.take()) else {
            return false;
        };
        let local = |p: Pos2| p - view.rect.min;
        let mut selection = None;
        // The handle covers what was just selected, so a click on it is meant for what is there
        if resp.clicked() && !matches!(stroke, Stroke3d::Edge { .. }) {
            if let Some(new) = self.click_collision(&view, pos, remove) {
                self.run_op(Op::Selection(new));
            }
        }
        match &mut stroke {
            // A hand that shakes a little while clicking moves nothing
            Stroke3d::Edge { .. } | Stroke3d::Move { .. } if !dragging => {}
            Stroke3d::Edge { from, start, edge, per_point } => {
                let d = pos - *from;
                if let Some(s) = self.edit.as_mut() {
                    let by = Vec3::splat(per_point.dot(d));
                    s.collision.opening = Some(edge.moved(start, by));
                    s.collision.draw_overlay();
                }
            }
            Stroke3d::Camera => {
                let s = self.edit.as_ref().filter(|s| s.region.tool == Tool::Surface && s.region_part().is_some());
                if let Some(s) = s.filter(|_| resp.clicked()) {
                    let depth = (!s.region.through).then(|| self.depth(&view));
                    if let Some(f) = face_at(&s.region.shown, &view, depth.as_ref(), local(pos)) {
                        selection = Some((s.region.shown.surface(f, s.region.angle), remove));
                    }
                }
            }
            Stroke3d::Paint { remove, depth, last } => {
                if let Some(s) = self.edit.as_mut() {
                    let r = &mut s.region;
                    let steps = ((pos - *last).length() / (r.brush * 0.7)).ceil().clamp(1.0, 40.0);
                    let before = r.selected.clone();
                    for i in 1..=steps as usize {
                        let at = *last + (pos - *last) * (i as f32 / steps);
                        let touched = under_brush(&r.shown, &view, depth.as_ref(), local(at), r.brush);
                        r.merge(touched, *remove);
                    }
                    *last = pos;
                    if !down || before != r.selected {
                        r.refresh(!down);
                    }
                }
            }
            Stroke3d::Box { from, remove } => {
                if let Some(s) = self.edit.as_ref().filter(|_| !down) {
                    let depth = (!s.region.through).then(|| self.depth(&view));
                    let area = Rect::from_two_pos(*from, pos).translate(-view.rect.min.to_vec2());
                    let faces = if area.size().length() < 5.0 {
                        let hit = face_at(&s.region.shown, &view, depth.as_ref(), local(pos));
                        (0..s.region.shown.faces.len()).map(|f| Some(f) == hit).collect()
                    } else {
                        in_box(&s.region.shown, &view, depth.as_ref(), area)
                    };
                    selection = Some((faces, *remove));
                }
            }
            Stroke3d::Move { from, start, per_point } => {
                let d = pos - *from;
                let by = Vec3::from(*start) + per_point[0] * d.x + per_point[1] * d.y;
                let key = match self.edit.as_mut() {
                    Some(s) if s.transform.move_by != by.to_array() => {
                        s.transform.move_by = by.to_array();
                        Some(format!("arrow {}", s.drags))
                    }
                    _ => None,
                };
                if let Some(key) = key {
                    self.run_op(Op::Transform(key));
                }
            }
        }
        if let Some((faces, remove)) = selection {
            self.settle_transform();
            if let Some(s) = self.edit.as_mut() {
                s.region.merge(faces, remove);
                s.region.refresh(true);
            }
        }
        let used = !matches!(stroke, Stroke3d::Camera);
        if let Some(s) = self.edit.as_mut().filter(|_| down) {
            s.stroke = Some(stroke);
        }
        used
    }

    fn start_stroke(&mut self, view: &View, at: Pos2, remove: bool) {
        let Some(s) = self.edit.as_ref() else {
            return;
        };
        let edge = s.collision.edge_points(view).into_iter().find(|(_, _, p)| (*p - at).length() < 10.0);
        let stroke = if let Some((edge, start, per_point)) = edge.and_then(|(e, p, _)| {
            Some((e, s.collision.opening?, e.per_point(view, p)?))
        }) {
            Stroke3d::Edge { from: at, start, edge, per_point }
        } else if let Some(per_point) = s.handle_at(view, at) {
            Stroke3d::Move { from: at, start: s.transform.move_by, per_point }
        } else if s.region_part().is_none() {
            Stroke3d::Camera
        } else {
            match s.region.tool {
                Tool::Surface => Stroke3d::Camera,
                Tool::Box => Stroke3d::Box { from: at, remove },
                Tool::Brush => {
                    let depth = (!s.region.through).then(|| self.depth(view));
                    let local = at - view.rect.min;
                    let touched = under_brush(&s.region.shown, view, depth.as_ref(), local, s.region.brush);
                    if touched.contains(&true) {
                        Stroke3d::Paint { remove, depth, last: at }
                    } else {
                        Stroke3d::Camera
                    }
                }
            }
        };
        if matches!(stroke, Stroke3d::Paint { .. }) {
            self.settle_transform();
        }
        if let Some(s) = self.edit.as_mut() {
            s.drags += 1;
            s.stroke = Some(stroke);
        }
    }

    /// Finishes the current move, so that the next one is about a new selection.
    pub(super) fn settle_transform(&mut self) {
        self.commit_edit();
        let Some(s) = self.edit.as_mut() else {
            return;
        };
        if s.is_transformed() {
            s.rebase();
        }
        if let Some(h) = self.edit_history.get_mut(&s.archive_id) {
            h.last = None;
        }
    }

    /// Arrows, brush and selection box, drawn over the 3D view.
    pub(in crate::app) fn draw_edit_tools(&self, ui: &egui::Ui, rect: Rect, hovered: bool) {
        let Some(s) = self.edit.as_ref().filter(|_| self.editing_model()) else {
            return;
        };
        let Some(view) = self.view(rect) else {
            return;
        };
        let painter = ui.painter_at(rect);
        let pointer = ui.ctx().pointer_latest_pos().filter(|_| hovered || s.stroke.is_some());
        let moving = matches!(s.stroke, Some(Stroke3d::Move { .. }));
        let mut on_handle = moving;
        if let Some((origin, _, arrows)) = s.arrows(&view) {
            let free = pointer.is_some_and(|p| (p - origin).length() < 10.0);
            on_handle |= free;
            for a in &arrows {
                let hot = !moving && !free && pointer.is_some_and(|p| a.is_at(p));
                on_handle |= hot;
                let color = if hot { Color32::WHITE } else { a.color };
                let dir = (a.to - a.from).normalized();
                let side = Vec2::new(-dir.y, dir.x) * 5.5;
                painter.line_segment([a.from, a.to], Stroke::new(3.0_f32, color));
                let tip = vec![a.to + dir * 13.0, a.to + side, a.to - side];
                painter.add(egui::Shape::convex_polygon(tip, color, Stroke::NONE));
            }
            let fill = if free { Color32::WHITE } else { ACCENT };
            painter.circle(origin, 6.0, fill, Stroke::new(1.5_f32, Color32::WHITE));
        }
        for (_, _, p) in s.collision.edge_points(&view) {
            let hot = pointer.is_some_and(|at| (at - p).length() < 10.0);
            on_handle |= hot;
            let fill = if hot { Color32::WHITE } else { Color32::from_rgb(217, 102, 255) };
            painter.circle(p, 6.5, fill, Stroke::new(1.5_f32, Color32::WHITE));
        }
        if on_handle {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Move);
            return;
        }
        if s.region_part().is_none() {
            return;
        }
        match (&s.stroke, pointer) {
            (Some(Stroke3d::Box { from, .. }), Some(p)) => {
                let area = Rect::from_two_pos(*from, p);
                painter.rect(
                    area,
                    CornerRadius::ZERO,
                    Color32::from_rgba_unmultiplied(255, 150, 40, 30),
                    Stroke::new(1.0_f32, Color32::from_rgb(255, 170, 70)),
                    egui::StrokeKind::Inside,
                );
            }
            (Some(Stroke3d::Camera), _) => {}
            (_, Some(p)) if s.region.tool == Tool::Brush => {
                let removing = ui.input(|i| i.modifiers.command);
                let color = if removing { DANGER } else { Color32::from_rgb(255, 170, 70) };
                painter.circle_stroke(p, s.region.brush, Stroke::new(1.5_f32, color));
            }
            _ => {}
        }
    }
}

impl Region {
    fn merge(&mut self, mut faces: Vec<bool>, remove: bool) {
        if remove && self.symmetric {
            faces = self.shown.with_mirror(&faces);
        }
        for (s, f) in self.selected.iter_mut().zip(faces) {
            if f {
                *s = !remove;
            }
        }
    }
}

/// The controls between the part's name and its measurements.
pub(super) fn draw_region_tools(ui: &mut egui::Ui, s: &mut EditSession, op: &mut Option<Op>) {
    let small = |text: &str| RichText::new(text).size(11.5);
    let r = &mut s.region;
    ui.horizontal(|ui| {
        for (tool, icon, label, tip) in [
            (Tool::Brush, ic::PAINT_BRUSH, "Fırça", "Üzerinden geçtiğin yer seçilir"),
            (Tool::Box, ic::SELECTION, "Kutu", "Çizdiğin kutunun içi seçilir"),
            (Tool::Surface, ic::POLYGON, "Yüzey", "Tıkladığın panelin tamamı seçilir"),
        ] {
            let button = ui.selectable_label(r.tool == tool, small(&format!("{icon}  {label}")));
            if button.on_hover_text(tip).clicked() {
                r.tool = tool;
            }
        }
    });
    match r.tool {
        Tool::Brush => {
            ui.add(egui::Slider::new(&mut r.brush, 4.0..=150.0).text(small("Fırça boyu")).fixed_decimals(0));
        }
        Tool::Surface => {
            ui.add(egui::Slider::new(&mut r.angle, 1.0..=90.0).text(small("Açı farkı")).fixed_decimals(0).suffix("°"));
        }
        Tool::Box => {}
    }
    let hint = match r.tool {
        Tool::Brush => "Sol tuşla boya, Ctrl ile çıkar. Boşluktan sürükle ya da sağ tuş: kamera döner.",
        Tool::Box => "Sol tuşla kutu çiz, Ctrl ile çıkar. Sağ tuş: kamera döner.",
        Tool::Surface => "Tıkla: ekle, Ctrl+tık: çıkar. Sürükle: kamera döner.",
    };
    ui.label(RichText::new(hint).size(11.0).color(TEXT_DIM));
    ui.checkbox(&mut r.through, small("Arkada kalanları da seç"));
    if ui.checkbox(&mut r.symmetric, small("Sağ ve sol birlikte")).changed() {
        *op = Some(Op::Reshape("symmetric".into()));
    }
    ui.horizontal_wrapped(|ui| {
        let any = r.selected.contains(&true);
        let mut button = |on: bool, label: &str, tip: &str| {
            ui.add_enabled(on, egui::Button::new(small(label))).on_hover_text(tip).clicked()
        };
        let new = if button(any, "Genişlet", "Çevresindeki üçgenleri ekle") {
            Some(r.mesh.grow(&r.selected))
        } else if button(any, "Daralt", "Kenardaki üçgenleri çıkar") {
            Some(r.mesh.shrink(&r.selected))
        } else if button(any, "Bağlı", "Seçime bağlı her şeyi ekle") {
            Some(r.mesh.connected(&r.selected))
        } else if button(true, "Tersi", "Seçili olmayanları seç") {
            Some(r.effective.iter().map(|s| !s).collect())
        } else if button(true, "Tümü", "Parçanın hepsini seç") {
            Some(vec![true; r.selected.len()])
        } else if button(any, "Temizle", "Esc") {
            Some(vec![false; r.selected.len()])
        } else {
            None
        };
        if let Some(new) = new {
            *op = Some(Op::Selection(new));
        }
    });
    ui.add_space(2.0);
    ui.label(match r.count() {
        0 => small("Henüz bir yer seçmedin.").color(TEXT_MUTED),
        n => small(&format!("{n} üçgen seçili")).color(TEXT_PRIMARY),
    });
}

/// Moving, splitting and deleting the selection.
pub(super) fn draw_region_actions(ui: &mut egui::Ui, s: &mut EditSession, skinned: bool, op: &mut Option<Op>) {
    draw_transform(ui, &mut s.transform, true, Some(&mut s.region.inflate), op);
    let slider = egui::Slider::new(&mut s.region.falloff, 0.0..=1.5)
        .text(RichText::new("Yumuşak geçiş").size(11.5))
        .suffix(" m")
        .fixed_decimals(2);
    let tip = "Seçimin çevresi de bu mesafe boyunca azalarak taşınır. 0: yalnızca seçilen yer.";
    if ui.add(slider).on_hover_text(tip).changed() {
        *op = Some(Op::Reshape("falloff".into()));
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let split = egui::Button::new(format!("{}  Sıklaştır", ic::GRID_NINE));
        let tip = "Her üçgeni dörde böler; daha ince şekil verebilirsin";
        if ui.add_enabled(!skinned, split).on_hover_text(tip).clicked() {
            *op = Some(Op::Subdivide);
        }
        let remove = egui::Button::new(RichText::new(format!("{}  Seçili Yeri Sil", ic::TRASH)).color(DANGER));
        if ui.add(remove).on_hover_text("Delete").clicked() {
            *op = Some(Op::Remove);
        }
    });
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::tests::{ctrl, select, stored, with_bytes};
    use super::*;
    use crate::app::editor::tests::Fixture;
    use crate::rw::edit::tests::panel_dff;

    /// The floor of the test part seen from straight above, right half on the right.
    fn open(tag: &str) -> Fixture {
        let mut f = with_bytes(tag, &panel_dff());
        f.app.model_rot_deg = [0.0; 3];
        f.app.config.auto_rotate = false;
        f.app.camera.target = Vec3::new(0.0, 0.0, -1.0);
        f.app.camera.distance = 5.0;
        f.app.camera.yaw = std::f32::consts::FRAC_PI_2;
        f.app.camera.pitch = 1.5;
        select(&mut f, 0);
        f.app.run_op(Op::RegionMode(true));
        f.app.edit.as_mut().unwrap().region.falloff = 0.0;
        f.frame(vec![]);
        f
    }

    pub(in crate::app::model_editor) fn at(f: &Fixture, p: [f32; 3]) -> Pos2 {
        let view = f.app.view(f.app.edit.as_ref().unwrap().view_rect).unwrap();
        view.rect.min + view.project(Vec3::from(p)).unwrap().at
    }

    pub(in crate::app::model_editor) fn drag(f: &mut Fixture, button: egui::PointerButton, path: &[Pos2], modifiers: egui::Modifiers) {
        let event = |pos, pressed| egui::Event::PointerButton { pos, button, pressed, modifiers };
        f.frame(vec![egui::Event::PointerMoved(path[0])]);
        f.frame(vec![event(path[0], true)]);
        for p in path {
            f.frame(vec![egui::Event::PointerMoved(*p)]);
        }
        f.frame(vec![event(path[path.len() - 1], false)]);
        f.frame(vec![]);
    }

    fn paint(f: &mut Fixture, path: &[Pos2], modifiers: egui::Modifiers) {
        drag(f, egui::PointerButton::Primary, path, modifiers);
    }

    fn region(f: &mut Fixture) -> &mut Region {
        &mut f.app.edit.as_mut().unwrap().region
    }

    const NONE: egui::Modifiers = egui::Modifiers::NONE;

    #[test]
    fn painting_moving_and_undoing_part_of_a_part() {
        let mut f = open("region_paint");
        let before = stored(&f).part_mesh(0).unwrap();
        region(&mut f).brush = 5.0;
        // The two triangles of the first square on the left
        let path = [at(&f, [-0.85, 0.15, 0.0]), at(&f, [-0.65, 0.35, 0.0]), at(&f, [-0.85, 0.35, 0.0])];
        paint(&mut f, &path, NONE);
        assert_eq!(region(&mut f).count(), 2);
        assert_eq!(f.app.edit.as_ref().unwrap().target, Some(Target::Part(0)));

        // Drag the red arrow to the right
        let s = f.app.edit.as_ref().unwrap();
        let view = f.app.view(s.view_rect).unwrap();
        let (_, _, arrows) = s.arrows(&view).unwrap();
        let start = arrows[0].from + (arrows[0].to - arrows[0].from) * 0.7;
        assert!(arrows[0].to.x > arrows[0].from.x + 50.0);
        paint(&mut f, &[start, start + Vec2::new(-30.0, 0.0), start + Vec2::new(-60.0, 0.0)], NONE);
        let after = stored(&f).part_mesh(0).unwrap();
        let mut moved = 0;
        for (a, b) in after.positions.iter().zip(&before.positions) {
            let d = *a - *b;
            if b.x < -0.4 && b.y < 0.6 {
                assert!(d.x < -0.1 && d.y.abs() < 1e-4 && d.z.abs() < 1e-4, "{b} moved {d}");
                moved += 1;
            } else {
                assert!(d.length() < 1e-6, "{b} moved {d}");
            }
        }
        assert_eq!(moved, 4);

        // A second drag is a second step
        let shifted = start + Vec2::new(-60.0, 0.0);
        paint(&mut f, &[shifted, shifted + Vec2::new(20.0, 0.0)], NONE);
        ctrl(&mut f, Key::Z);
        assert_eq!(stored(&f).part_mesh(0).unwrap().positions, after.positions);
        ctrl(&mut f, Key::Z);
        assert_eq!(stored(&f).part_mesh(0).unwrap().positions, before.positions);
        assert_eq!(region(&mut f).count(), 2, "still selected");
    }

    #[test]
    fn brush_ctrl_empty_space_and_right_button() {
        let mut f = open("region_brush");
        region(&mut f).brush = 12.0;
        let line = [at(&f, [-0.9, 1.0, 0.0]), at(&f, [0.4, 1.0, 0.0])];
        let camera = f.app.camera.yaw;
        paint(&mut f, &line, NONE);
        let painted = region(&mut f).count();
        assert!(painted >= 6, "{painted}");
        paint(&mut f, &line, egui::Modifiers::COMMAND | egui::Modifiers::CTRL);
        assert_eq!(region(&mut f).count(), 0);
        assert_eq!(f.app.camera.yaw, camera);

        // Next to the part the camera turns, and so it does with the right button
        let outside = at(&f, [-1.6, 1.0, 0.0]);
        paint(&mut f, &[outside, outside + Vec2::new(60.0, 0.0)], NONE);
        assert_ne!(f.app.camera.yaw, camera);
        let camera = f.app.camera.yaw;
        drag(&mut f, egui::PointerButton::Secondary, &line, NONE);
        assert_ne!(f.app.camera.yaw, camera);
        assert_eq!(region(&mut f).count(), 0);
    }

    #[test]
    fn box_and_surface_skip_what_is_hidden() {
        let mut f = open("region_box");
        // From below the wall, standing behind the floor, is covered by it
        f.app.camera.pitch = -1.2;
        region(&mut f).tool = Tool::Box;
        f.frame(vec![]);
        let rect = f.app.edit.as_ref().unwrap().view_rect;
        let all = [rect.min + Vec2::splat(4.0), rect.max - Vec2::splat(70.0)];
        paint(&mut f, &all, NONE);
        let front = region(&mut f).count();
        let r = region(&mut f);
        let wall = (0..r.mesh.faces.len()).filter(|&i| r.mesh.center(i).z > 0.1);
        let hidden = wall.clone().filter(|&i| !r.selected[i]).count();
        assert_eq!((front, hidden), (32, 2));
        r.through = true;
        paint(&mut f, &all, NONE);
        assert_eq!(region(&mut f).count(), 34);

        f.app.run_op(Op::Selection(vec![false; 34]));
        region(&mut f).tool = Tool::Surface;
        let p = at(&f, [0.2, 0.3, 0.0]);
        paint(&mut f, &[p], NONE);
        assert_eq!(region(&mut f).count(), 32);
    }

    #[test]
    fn delete_split_material_and_escape() {
        let mut f = open("region_ops");
        // Without a selection Delete must not take the whole part
        f.key(Key::Delete, Default::default());
        assert_eq!(stored(&f).part_mesh(0).unwrap().faces.len(), 34);
        assert!(f.app.edit.as_ref().unwrap().error.is_some());

        let corner: Vec<bool> = {
            let m = &region(&mut f).mesh;
            (0..34).map(|i| m.center(i).x < -0.5 && m.center(i).y < 0.5).collect()
        };
        f.app.run_op(Op::Selection(corner.clone()));
        f.app.run_op(Op::Subdivide);
        f.frame(vec![]);
        assert_eq!(region(&mut f).count(), 8);
        ctrl(&mut f, Key::Z);
        assert_eq!(region(&mut f).selected, corner, "undo brings the selection back");

        // Both sides at once
        region(&mut f).symmetric = true;
        f.app.run_op(Op::Reshape("symmetric".into()));
        assert_eq!(region(&mut f).count(), 4);
        let s = f.app.edit.as_ref().unwrap();
        let old = s.doc.materials(0).unwrap()[0].clone();
        let op = f.app.recolor(s, 0, 0, &old, [7, 7, 7, 255]);
        f.app.run_op(op);
        f.frame(vec![]);
        let model = parse_dff(&stored(&f).to_bytes()).unwrap();
        let painted = model.render_meshes.iter().filter(|m| m.material.color == [7, 7, 7, 255]);
        assert_eq!(painted.map(|m| m.indices.len() / 3).sum::<usize>(), 4);

        f.key(Key::Delete, Default::default());
        assert_eq!(stored(&f).part_mesh(0).unwrap().faces.len(), 30);
        ctrl(&mut f, Key::Z);
        assert_eq!(region(&mut f).count(), 4);
        // Step by step: selection, region mode, part
        f.key(Key::Escape, Default::default());
        assert!(region(&mut f).on && region(&mut f).count() == 0);
        f.key(Key::Escape, Default::default());
        assert!(!region(&mut f).on && f.app.part_selected());
        f.key(Key::Escape, Default::default());
        assert!(!f.app.part_selected());
    }
}
