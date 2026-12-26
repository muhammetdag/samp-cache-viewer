//! The invisible collision model that vehicles carry inside their DFF.
//!
//! It is what the game bumps into and stands on: flat plates made of triangles, spheres and boxes.
//! Coordinates are the game's own, relative to the model: X right, Y forward, Z up.

use super::*;
use std::collections::HashMap;

/// Name, model number and bounds, up to the counts
const HEADER: usize = 72;
/// `COL2` and later keep vertices in steps of 1/128 m
const STEP: f32 = 128.0;
const FLAG_NOT_EMPTY: u32 = 2;
const FLAG_FACE_GROUPS: u32 = 8;
/// The game checks no more spheres than this against each other
const MAX_SPHERES: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sphere {
    pub center: Vec3,
    pub radius: f32,
    /// Material, vehicle piece, brightness and light
    surface: [u8; 4],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Block {
    pub min: Vec3,
    pub max: Vec3,
    surface: [u8; 4],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Triangle {
    pub v: [Vec3; 3],
    surface: [u8; 4],
}

#[derive(Debug, Clone, PartialEq)]
pub struct Collision {
    header: Vec<u8>,
    version: u8,
    flags: u32,
    pub min: Vec3,
    pub max: Vec3,
    pub spheres: Vec<Sphere>,
    pub blocks: Vec<Block>,
    pub triangles: Vec<Triangle>,
    /// Vertices and faces that only cast a shadow, kept as they are
    shadow: Option<(u32, Vec<u8>, Vec<u8>)>,
}

/// Something that can be selected on its own.
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    /// Triangles that hang together and lie in one plane
    Plate(Vec<usize>),
    Block(usize),
    Sphere(usize),
}

/// The space "Burayı aç" clears: from `floor` upwards, without a limit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Opening {
    pub min: [f32; 2],
    pub max: [f32; 2],
    pub floor: f32,
}

fn broken() -> RwError {
    RwError::new("Çarpışma modelinin yapısı beklenenden farklı; düzenlenemiyor.")
}

fn four(data: &[u8], at: usize) -> RwResult<[u8; 4]> {
    Ok(get_u32(data, at)?.to_le_bytes())
}

fn short(data: &[u8], at: usize) -> RwResult<u16> {
    let b = data.get(at..at + 2).ok_or_else(broken)?;
    Ok(u16::from_le_bytes([b[0], b[1]]))
}

fn float(data: &[u8], at: usize) -> RwResult<f32> {
    Ok(f32::from_bits(get_u32(data, at)?))
}

fn push_vec3(out: &mut Vec<u8>, v: Vec3) {
    v.to_array().iter().for_each(|c| out.extend(c.to_le_bytes()));
}

fn normal(v: &[Vec3; 3]) -> Vec3 {
    (v[1] - v[0]).cross(v[2] - v[0]).normalize_or_zero()
}

fn quad(corners: [Vec3; 4], surface: [u8; 4]) -> [Triangle; 2] {
    let [a, b, c, d] = corners;
    [Triangle { v: [a, b, c], surface }, Triangle { v: [a, c, d], surface }]
}

fn area(v: &[Vec3]) -> f32 {
    (2..v.len()).map(|i| (v[i - 1] - v[0]).cross(v[i] - v[0]).length() * 0.5).sum()
}

/// Whether a point lies in the triangle when both are seen from above, and the height there.
fn height_at(v: &[Vec3; 3], x: f32, y: f32) -> Option<f32> {
    let [a, b, c] = *v;
    let det = (b.y - c.y) * (a.x - c.x) + (c.x - b.x) * (a.y - c.y);
    if det.abs() < 1e-7 {
        return None;
    }
    let u = ((b.y - c.y) * (x - c.x) + (c.x - b.x) * (y - c.y)) / det;
    let w = ((c.y - a.y) * (x - c.x) + (a.x - c.x) * (y - c.y)) / det;
    let edge = -1e-4;
    (u >= edge && w >= edge && u + w <= 1.0 - edge).then(|| u * a.z + w * b.z + (1.0 - u - w) * c.z)
}

/// The parts of a flat polygon where `n . p > d`, and the rest.
fn split(polygon: &[Vec3], n: Vec3, d: f32) -> (Vec<Vec3>, Vec<Vec3>) {
    let (mut inside, mut outside) = (Vec::new(), Vec::new());
    for (i, &a) in polygon.iter().enumerate() {
        let b = polygon[(i + 1) % polygon.len()];
        let (da, db) = (n.dot(a) - d, n.dot(b) - d);
        if da > 0.0 {
            inside.push(a);
        } else {
            outside.push(a);
        }
        if (da > 0.0) != (db > 0.0) {
            let m = a.lerp(b, da / (da - db));
            inside.push(m);
            outside.push(m);
        }
    }
    (inside, outside)
}

impl Opening {
    fn is_valid(&self) -> bool {
        let numbers = [self.min[0], self.min[1], self.max[0], self.max[1], self.floor];
        numbers.iter().all(|n| n.is_finite() && n.abs() < 200.0)
            && self.max[0] - self.min[0] > 0.3
            && self.max[1] - self.min[1] > 0.3
    }

    /// The five sides of the space, moved inwards so that walls standing on them stay.
    fn sides(&self, edge: f32) -> [(Vec3, f32); 5] {
        [
            (Vec3::X, self.min[0] + edge),
            (Vec3::NEG_X, edge - self.max[0]),
            (Vec3::Y, self.min[1] + edge),
            (Vec3::NEG_Y, edge - self.max[1]),
            (Vec3::Z, self.floor + 0.07 + edge),
        ]
    }

    /// What is left of a triangle outside of the space; `None` if it is not in the way.
    fn cut(&self, t: &Triangle) -> Option<Vec<Triangle>> {
        // A little deeper than the cut itself, as vertices are rounded when they are written
        let deep = self.sides(0.02).into_iter().fold(t.v.to_vec(), |p, (n, d)| split(&p, n, d).0);
        if area(&deep) <= 1e-4 {
            return None;
        }
        let mut rest = t.v.to_vec();
        let mut kept = Vec::new();
        for (n, d) in self.sides(0.01) {
            let (inside, outside) = split(&rest, n, d);
            if area(&outside) > 1e-4 {
                kept.push(outside);
            }
            rest = inside;
        }
        let fan = |p: Vec<Vec3>| (2..p.len()).map(move |i| [p[0], p[i - 1], p[i]]);
        let pieces = kept.into_iter().flat_map(fan).filter(|v| area(v) > 1e-4);
        Some(pieces.map(|v| Triangle { v, surface: t.surface }).collect())
    }

    /// How deep a sphere reaches into the space.
    fn depth_of(&self, s: &Sphere) -> f32 {
        let low = Vec3::new(self.min[0], self.min[1], self.floor);
        let high = Vec3::new(self.max[0], self.max[1], f32::MAX);
        s.radius - s.center.distance(s.center.clamp(low, high))
    }

    fn cut_block(&self, b: &Block) -> Option<Vec<Block>> {
        let low = Vec3::new(self.min[0], self.min[1], self.floor);
        let high = Vec3::new(self.max[0], self.max[1], f32::MAX);
        if (b.min + 0.02).cmpge(high).any() || (b.max - 0.02).cmple(low).any() {
            return None;
        }
        let mut rest = *b;
        let mut out = Vec::new();
        for axis in 0..3 {
            if low[axis] - rest.min[axis] > 0.02 {
                let mut piece = rest;
                piece.max[axis] = low[axis];
                rest.min[axis] = low[axis];
                out.push(piece);
            }
            if rest.max[axis] - high[axis] > 0.02 {
                let mut piece = rest;
                piece.min[axis] = high[axis];
                rest.max[axis] = high[axis];
                out.push(piece);
            }
        }
        Some(out)
    }
}

impl Collision {
    fn parse(data: &[u8]) -> RwResult<Self> {
        let version = match data.get(..4) {
            Some(b"COLL") => 1,
            Some(b"COL2") => 2,
            Some(b"COL3") => 3,
            _ => return Err(broken()),
        };
        let mut header = data.get(..HEADER).ok_or_else(broken)?.to_vec();
        // The size, which is worked out again when writing
        header[4..8].fill(0);
        let mut out = Self {
            version,
            flags: FLAG_NOT_EMPTY,
            min: get_vec3(data, if version == 1 { 48 } else { 32 })?,
            max: get_vec3(data, if version == 1 { 60 } else { 44 })?,
            header,
            spheres: Vec::new(),
            blocks: Vec::new(),
            triangles: Vec::new(),
            shadow: None,
        };
        if version == 1 {
            out.read_first(data)?;
        } else {
            out.read_later(data)?;
        }
        let fine = |v: Vec3| v.is_finite() && v.abs().max_element() < 1000.0;
        let ok = out.triangles.iter().all(|t| t.v.iter().all(|v| fine(*v)))
            && out.spheres.iter().all(|s| fine(s.center) && s.radius.is_finite())
            && out.blocks.iter().all(|b| fine(b.min) && fine(b.max));
        ok.then_some(out).ok_or_else(broken)
    }

    fn read_first(&mut self, data: &[u8]) -> RwResult<()> {
        let mut at = HEADER;
        let count = |at: &mut usize, size: usize| -> RwResult<usize> {
            let n = get_u32(data, *at)? as usize;
            *at += 4;
            (n <= data.len() / size).then_some(n).ok_or_else(broken)
        };
        for _ in 0..count(&mut at, 20)? {
            self.spheres.push(Sphere {
                radius: float(data, at)?,
                center: get_vec3(data, at + 4)?,
                surface: four(data, at + 16)?,
            });
            at += 20;
        }
        if count(&mut at, 1)? != 0 {
            return Err(broken());
        }
        for _ in 0..count(&mut at, 28)? {
            self.blocks.push(Block {
                min: get_vec3(data, at)?,
                max: get_vec3(data, at + 12)?,
                surface: four(data, at + 24)?,
            });
            at += 28;
        }
        let mut points = Vec::new();
        for _ in 0..count(&mut at, 12)? {
            points.push(get_vec3(data, at)?);
            at += 12;
        }
        for _ in 0..count(&mut at, 16)? {
            let mut v = [Vec3::ZERO; 3];
            for (i, v) in v.iter_mut().enumerate() {
                *v = *points.get(get_u32(data, at + i * 4)? as usize).ok_or_else(broken)?;
            }
            self.triangles.push(Triangle { v, surface: four(data, at + 12)? });
            at += 16;
        }
        Ok(())
    }

    fn read_later(&mut self, data: &[u8]) -> RwResult<()> {
        let spheres = short(data, HEADER)? as usize;
        let blocks = short(data, HEADER + 2)? as usize;
        let faces = short(data, HEADER + 4)? as usize;
        // Never seen in a vehicle, and nothing here could keep them right
        if data.get(HEADER + 6) != Some(&0) {
            return Err(broken());
        }
        self.flags = get_u32(data, HEADER + 8)?;
        // Offsets count from after the first four bytes
        let offset = |i: usize| Ok::<_, RwError>(get_u32(data, HEADER + 12 + i * 4)? as usize + 4);
        let at = offset(0)?;
        for at in (0..spheres).map(|i| at + i * 20) {
            self.spheres.push(Sphere {
                center: get_vec3(data, at)?,
                radius: float(data, at + 12)?,
                surface: four(data, at + 16)?,
            });
        }
        let at = offset(1)?;
        for at in (0..blocks).map(|i| at + i * 28) {
            self.blocks.push(Block {
                min: get_vec3(data, at)?,
                max: get_vec3(data, at + 12)?,
                surface: four(data, at + 24)?,
            });
        }
        let (points, at) = (offset(3)?, offset(4)?);
        for at in (0..faces).map(|i| at + i * 8) {
            let mut v = [Vec3::ZERO; 3];
            for (i, v) in v.iter_mut().enumerate() {
                let p = points + short(data, at + i * 2)? as usize * 6;
                let c = |k: usize| Ok::<_, RwError>(short(data, p + k * 2)? as i16 as f32 / STEP);
                *v = Vec3::new(c(0)?, c(1)?, c(2)?);
            }
            let [material, light] = short(data, at + 6)?.to_le_bytes();
            self.triangles.push(Triangle { v, surface: [material, 0, 0, light] });
        }
        if self.version == 3 {
            let count = get_u32(data, HEADER + 36)?;
            if count > 0 {
                let (points, faces) = (offset(7)?, offset(8)?);
                let points = data.get(points..faces).ok_or_else(broken)?.to_vec();
                let faces = data.get(faces..faces + count as usize * 8).ok_or_else(broken)?.to_vec();
                self.shadow = Some((count, points, faces));
            }
        }
        Ok(())
    }

    fn to_bytes(&self) -> RwResult<Vec<u8>> {
        let mut out = self.header.clone();
        // Everything has to be inside of the bounds, or the game does not look at it
        let center = (self.min + self.max) * 0.5;
        let old_center = get_vec3(&out, if self.version == 1 { 36 } else { 56 })?;
        let old = (
            get_vec3(&out, if self.version == 1 { 48 } else { 32 })?,
            get_vec3(&out, if self.version == 1 { 60 } else { 44 })?,
        );
        let radius_at = if self.version == 1 { 32 } else { 68 };
        let (center, radius) = if old == (self.min, self.max) {
            (old_center, float(&out, radius_at)?)
        } else {
            (center, self.min.distance(self.max) * 0.5)
        };
        put_u32(&mut out, radius_at, radius.to_bits())?;
        put_vec3(&mut out, if self.version == 1 { 36 } else { 56 }, center)?;
        put_vec3(&mut out, if self.version == 1 { 48 } else { 32 }, self.min)?;
        put_vec3(&mut out, if self.version == 1 { 60 } else { 44 }, self.max)?;
        if self.version == 1 {
            self.write_first(&mut out);
        } else {
            self.write_later(&mut out)?;
        }
        let size = out.len() as u32 - 8;
        put_u32(&mut out, 4, size)?;
        Ok(out)
    }

    fn write_first(&self, out: &mut Vec<u8>) {
        out.extend((self.spheres.len() as u32).to_le_bytes());
        for s in &self.spheres {
            out.extend(s.radius.to_le_bytes());
            push_vec3(out, s.center);
            out.extend(s.surface);
        }
        out.extend([0; 4]);
        out.extend((self.blocks.len() as u32).to_le_bytes());
        for b in &self.blocks {
            push_vec3(out, b.min);
            push_vec3(out, b.max);
            out.extend(b.surface);
        }
        let mut index = HashMap::new();
        let mut points = Vec::new();
        let mut faces = Vec::new();
        for t in &self.triangles {
            for v in t.v {
                let i = *index.entry(v.to_array().map(f32::to_bits)).or_insert_with(|| {
                    points.push(v);
                    points.len() as u32 - 1
                });
                faces.extend(i.to_le_bytes());
            }
            faces.extend(t.surface);
        }
        out.extend((points.len() as u32).to_le_bytes());
        points.into_iter().for_each(|p| push_vec3(out, p));
        out.extend((self.triangles.len() as u32).to_le_bytes());
        out.extend(faces);
    }

    fn write_later(&self, out: &mut Vec<u8>) -> RwResult<()> {
        let count = |n: usize| u16::try_from(n).map_err(|_| broken());
        out.extend(count(self.spheres.len())?.to_le_bytes());
        out.extend(count(self.blocks.len())?.to_le_bytes());
        out.extend(count(self.triangles.len())?.to_le_bytes());
        out.extend([0; 2]);
        out.extend((self.flags & !FLAG_FACE_GROUPS | FLAG_NOT_EMPTY).to_le_bytes());
        let offsets = out.len();
        out.resize(offsets + if self.version == 3 { 36 } else { 24 }, 0);
        let mark = |out: &mut Vec<u8>, i: usize| {
            let here = out.len() as u32 - 4;
            put_u32(out, offsets + i * 4, here)
        };
        if !self.spheres.is_empty() {
            mark(out, 0)?;
        }
        for s in &self.spheres {
            push_vec3(out, s.center);
            out.extend(s.radius.to_le_bytes());
            out.extend(s.surface);
        }
        if !self.blocks.is_empty() {
            mark(out, 1)?;
        }
        for b in &self.blocks {
            push_vec3(out, b.min);
            push_vec3(out, b.max);
            out.extend(b.surface);
        }
        if !self.triangles.is_empty() {
            mark(out, 3)?;
            let mut index = HashMap::new();
            let mut faces = Vec::new();
            for t in &self.triangles {
                for v in t.v {
                    let v = v.to_array().map(|c| (c * STEP).round().clamp(-32768.0, 32767.0) as i16);
                    let next = index.len();
                    let i = *index.entry(v).or_insert_with(|| {
                        v.iter().for_each(|c| out.extend(c.to_le_bytes()));
                        next
                    });
                    faces.extend(count(i)?.to_le_bytes());
                }
                faces.extend([t.surface[0], t.surface[3]]);
            }
            mark(out, 4)?;
            out.extend(faces);
        }
        if let Some((count, points, faces)) = &self.shadow {
            put_u32(out, offsets + 24, *count)?;
            mark(out, 7)?;
            out.extend(points);
            mark(out, 8)?;
            out.extend(faces);
        }
        Ok(())
    }

    pub fn items(&self) -> Vec<Item> {
        let mut plate_of: Vec<Option<usize>> = vec![None; self.triangles.len()];
        let mut plates: Vec<Vec<usize>> = Vec::new();
        let near = |a: Vec3, b: Vec3| a.distance_squared(b) < 1e-5;
        for first in 0..self.triangles.len() {
            if plate_of[first].is_some() {
                continue;
            }
            let mut plate = vec![first];
            plate_of[first] = Some(plates.len());
            let mut done = 0;
            while done < plate.len() {
                let t = self.triangles[plate[done]].v;
                done += 1;
                for (i, other) in self.triangles.iter().enumerate() {
                    let shared = || t.iter().filter(|a| other.v.iter().any(|b| near(**a, *b))).count();
                    if plate_of[i].is_none() && normal(&t).dot(normal(&other.v)).abs() > 0.999 && shared() >= 2 {
                        plate_of[i] = Some(plates.len());
                        plate.push(i);
                    }
                }
            }
            plate.sort_unstable();
            plates.push(plate);
        }
        let blocks = (0..self.blocks.len()).map(Item::Block);
        let spheres = (0..self.spheres.len()).map(Item::Sphere);
        plates.into_iter().map(Item::Plate).chain(blocks).chain(spheres).collect()
    }

    pub fn item_bounds(&self, item: &Item) -> (Vec3, Vec3) {
        match item {
            Item::Plate(t) => t
                .iter()
                .flat_map(|&i| self.triangles[i].v)
                .fold((Vec3::MAX, Vec3::MIN), |(a, b), v| (a.min(v), b.max(v))),
            Item::Block(i) => (self.blocks[*i].min, self.blocks[*i].max),
            Item::Sphere(i) => {
                let s = self.spheres[*i];
                (s.center - s.radius, s.center + s.radius)
            }
        }
    }

    /// Middle of the selected items.
    pub fn center_of(&self, items: &[Item], selected: &[bool]) -> Option<Vec3> {
        let chosen = items.iter().zip(selected).filter(|(_, s)| **s).map(|(i, _)| self.item_bounds(i));
        let (min, max) = chosen.reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))?;
        Some((min + max) * 0.5)
    }

    fn grow_bounds(&mut self) {
        for item in self.items() {
            let (min, max) = self.item_bounds(&item);
            self.min = self.min.min(min.max(self.min - 50.0));
            self.max = self.max.max(max.min(self.max + 50.0));
        }
    }

    pub fn transformed(&self, items: &[Item], selected: &[bool], t: &Transform) -> RwResult<Self> {
        let Some(center) = self.center_of(items, selected) else {
            return Ok(self.clone());
        };
        let m = t.around(center);
        if !m.is_finite() || t.scale <= 0.0 {
            return Err(broken());
        }
        let mut out = self.clone();
        for (item, _) in items.iter().zip(selected).filter(|(_, s)| **s) {
            match item {
                Item::Plate(list) => {
                    for &i in list {
                        out.triangles[i].v = out.triangles[i].v.map(|v| m.transform_point3(v));
                    }
                }
                Item::Block(i) => {
                    // Boxes cannot be tilted, so a turned one becomes the box around it
                    let b = &mut out.blocks[*i];
                    let half = (b.max - b.min) * 0.5;
                    let middle = m.transform_point3((b.min + b.max) * 0.5);
                    let half = m.x_axis.truncate().abs() * half.x
                        + m.y_axis.truncate().abs() * half.y
                        + m.z_axis.truncate().abs() * half.z;
                    (b.min, b.max) = (middle - half, middle + half);
                }
                Item::Sphere(i) => {
                    let s = &mut out.spheres[*i];
                    s.center = m.transform_point3(s.center);
                    s.radius *= t.scale;
                }
            }
        }
        // The first version draws the bounds in, and spheres reach past them in the originals too
        let moved = |c: &Self| c.center_of(items, selected).unwrap_or(center);
        let by = (moved(&out) - center).abs();
        if by.max_element() > 0.0 || t.scale > 1.0 {
            out.grow_bounds();
        }
        Ok(out)
    }

    pub fn without(&self, items: &[Item], selected: &[bool]) -> RwResult<Self> {
        let gone: Vec<&Item> = items.iter().zip(selected).filter(|(_, s)| **s).map(|(i, _)| i).collect();
        if gone.is_empty() {
            return Err(RwError::new("Önce silinecek çarpışma parçasını seç."));
        }
        if gone.len() == items.len() {
            return Err(RwError::new("En az bir çarpışma parçası kalmalı; yoksa oyun çökebilir."));
        }
        let mut out = self.clone();
        let mut i = 0;
        out.triangles.retain(|_| {
            i += 1;
            !gone.iter().any(|g| matches!(g, Item::Plate(l) if l.contains(&(i - 1))))
        });
        i = 0;
        out.blocks.retain(|_| {
            i += 1;
            !gone.contains(&&Item::Block(i - 1))
        });
        i = 0;
        out.spheres.retain(|_| {
            i += 1;
            !gone.contains(&&Item::Sphere(i - 1))
        });
        Ok(out)
    }

    /// Height of the plate one would stand on there, at the bottom of the model.
    fn ground(&self, x: f32, y: f32) -> Option<f32> {
        let middle = (self.min.z + self.max.z) * 0.5;
        self.triangles
            .iter()
            .filter(|t| normal(&t.v).z.abs() > 0.7)
            .filter_map(|t| height_at(&t.v, x, y))
            .filter(|z| *z < middle)
            .reduce(f32::max)
    }

    /// The upper flat plates, which stand for the roof.
    fn roof(&self) -> impl Iterator<Item = &Triangle> {
        let middle = (self.min.z + self.max.z) * 0.5;
        self.triangles.iter().filter(move |t| {
            normal(&t.v).z.abs() > 0.85 && t.v.iter().all(|v| v.z > middle)
        })
    }

    /// The largest rectangle where there is a roof to bump into but none to see, apart from a few
    /// scraps left over from the cutting. `visible` are the triangles on screen.
    pub fn find_opening(&self, visible: &[[Vec3; 3]]) -> Option<Opening> {
        const CELL: f32 = 0.05;
        let (min, max) = self
            .roof()
            .flat_map(|t| t.v)
            .fold((Vec3::MAX, Vec3::MIN), |(a, b), v| (a.min(v), b.max(v)));
        if min.x > max.x {
            return None;
        }
        let columns = (((max.x - min.x) / CELL).floor() as usize).min(400);
        let rows = (((max.y - min.y) / CELL).floor() as usize).min(1000);
        let at = |column: usize, row: usize| {
            (min.x + (column as f32 + 0.5) * CELL, min.y + (row as f32 + 0.5) * CELL)
        };
        let mut above = vec![false; columns * rows];
        let mut below: Vec<f32> = vec![f32::MIN; columns * rows];
        let mut roof = vec![None; columns * rows];
        let cells = |v: &[Vec3; 3]| {
            let low = v[0].min(v[1]).min(v[2]);
            let high = v[0].max(v[1]).max(v[2]);
            let cell = |p: f32, start: f32, count: usize| (((p - start) / CELL).max(0.0) as usize).min(count);
            let (x0, x1) = (cell(low.x, min.x, columns), cell(high.x + CELL, min.x, columns));
            let (y0, y1) = (cell(low.y, min.y, rows), cell(high.y + CELL, min.y, rows));
            (y0..y1).flat_map(move |y| (x0..x1).map(move |x| (x, y)))
        };
        for t in self.roof() {
            for (x, y) in cells(&t.v) {
                let (px, py) = at(x, y);
                if let Some(z) = height_at(&t.v, px, py) {
                    roof[y * columns + x] = Some(z);
                }
            }
        }
        for v in visible {
            for (x, y) in cells(v) {
                let i = y * columns + x;
                let (px, py) = at(x, y);
                if let (Some(roof), Some(z)) = (roof[i], height_at(v, px, py)) {
                    if z > roof - 0.25 {
                        above[i] = true;
                    } else {
                        below[i] = below[i].max(z);
                    }
                }
            }
        }
        // Rectangle with the best score, where covered cells count against it: for each range of
        // columns, the best run of rows
        let score = |i: usize| if roof[i].is_some() && !above[i] { 2 } else { -3 };
        let mut best = (0, 0, 0, 0, 0);
        for x in 0..columns {
            let mut sums = vec![0i32; rows];
            for end in x..columns {
                let (mut run, mut from) = (0, 0);
                for (y, sum) in sums.iter_mut().enumerate() {
                    *sum += score(y * columns + end);
                    if run <= 0 {
                        (run, from) = (0, y);
                    }
                    run += *sum;
                    if run > best.0 {
                        best = (run, x, end + 1, from, y + 1);
                    }
                }
            }
        }
        let (size, x0, x1, y0, y1) = best;
        if (size as f32) * 0.5 * CELL * CELL < 0.15 {
            return None;
        }
        // What one sees through the hole is where the feet should end up
        let mut seen: Vec<f32> = (y0..y1)
            .flat_map(|y| (x0..x1).map(move |x| y * columns + x))
            .map(|i| below[i])
            .filter(|z| *z > f32::MIN)
            .collect();
        seen.sort_by(f32::total_cmp);
        let (cx, cy) = (min.x + (x0 + x1) as f32 * 0.5 * CELL, min.y + (y0 + y1) as f32 * 0.5 * CELL);
        let ground = self.ground(cx, cy).unwrap_or(self.min.z + 0.3);
        let floor = seen.get(seen.len() / 4).copied().unwrap_or(ground).max(ground);
        let opening = Opening {
            min: [min.x + x0 as f32 * CELL, min.y + y0 as f32 * CELL],
            max: [min.x + x1 as f32 * CELL, min.y + y1 as f32 * CELL],
            floor,
        };
        opening.is_valid().then_some(opening)
    }

    /// A place to start from when nothing was cut out of the visible roof: its rear half.
    pub fn default_opening(&self) -> Opening {
        let (min, max) = self
            .roof()
            .flat_map(|t| t.v)
            .fold((Vec3::MAX, Vec3::MIN), |(a, b), v| (a.min(v), b.max(v)));
        let (min, max) = if min.x < max.x { (min, max) } else { (self.min, self.max) };
        let (width, length) = (max.x - min.x, max.y - min.y);
        let y = min.y + length * 0.25;
        Opening {
            min: [min.x + width * 0.1, min.y + length * 0.05],
            max: [max.x - width * 0.1, min.y + length * 0.5],
            floor: self.ground((min.x + max.x) * 0.5, y).unwrap_or(self.min.z + 0.3),
        }
    }

    /// How high the surroundings of the opening are.
    pub fn height_over(&self, o: &Opening) -> f32 {
        let (x, y) = ((o.min[0] + o.max[0]) * 0.5, (o.min[1] + o.max[1]) * 0.5);
        self.roof()
            .filter_map(|t| height_at(&t.v, x, y))
            .reduce(f32::max)
            .unwrap_or(self.max.z)
            .max(o.floor + 0.2)
    }

    /// Clears the space so that one can stand in it: cuts the roof, takes out what fills the
    /// inside, and puts walls, a floor and small spheres around it instead.
    pub fn open(&self, o: &Opening) -> RwResult<Self> {
        if !o.is_valid() {
            return Err(RwError::new("Açılacak yer çok küçük; en az 30 × 30 cm olmalı."));
        }
        let mut out = self.clone();
        let mut top = f32::MIN;
        let mut surface = [0; 4];
        out.triangles.clear();
        for t in &self.triangles {
            match o.cut(t) {
                Some(pieces) => {
                    top = t.v.iter().fold(top, |top, v| top.max(v.z));
                    surface = t.surface;
                    out.triangles.extend(pieces);
                }
                None => out.triangles.push(*t),
            }
        }
        out.blocks.clear();
        for b in &self.blocks {
            match o.cut_block(b) {
                Some(pieces) => {
                    top = top.max(b.max.z);
                    surface = b.surface;
                    out.blocks.extend(pieces);
                }
                None => out.blocks.push(*b),
            }
        }
        let (removed, kept): (Vec<Sphere>, Vec<Sphere>) =
            self.spheres.iter().partition(|s| o.depth_of(s) > 0.02);
        out.spheres = kept;
        if let Some(s) = removed.first() {
            surface = [s.surface[0], 0, 0, s.surface[3]];
        }
        if top == f32::MIN && removed.is_empty() {
            return Err(RwError::new("Burası zaten açık; engel olan bir şey yok."));
        }
        out.replace_spheres(o, &removed);
        if out.spheres.len() > MAX_SPHERES {
            return Err(RwError::new("Bu araçta çok fazla çarpışma küresi var; daha küçük bir yer aç."));
        }

        let top = removed.iter().fold(top, |t, s| t.max(s.center.z + s.radius)).min(self.max.z);
        let ([x0, y0], [x1, y1]) = (o.min, o.max);
        if top - o.floor > 0.1 {
            let corners = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)];
            for i in 0..4 {
                let ((ax, ay), (bx, by)) = (corners[i], corners[(i + 1) % 4]);
                let wall = [
                    Vec3::new(ax, ay, o.floor),
                    Vec3::new(bx, by, o.floor),
                    Vec3::new(bx, by, top),
                    Vec3::new(ax, ay, top),
                ];
                out.triangles.extend(quad(wall, surface));
            }
        }
        let has_floor = (0..5).all(|i| {
            (0..5).all(|j| {
                let x = x0 + (x1 - x0) * (0.02 + 0.24 * i as f32);
                let y = y0 + (y1 - y0) * (0.02 + 0.24 * j as f32);
                let near = |t: &Triangle| height_at(&t.v, x, y).is_some_and(|z| (z - o.floor).abs() < 0.08);
                out.triangles.iter().any(near)
            })
        });
        if !has_floor {
            let z = o.floor;
            let floor = [Vec3::new(x0, y0, z), Vec3::new(x1, y0, z), Vec3::new(x1, y1, z), Vec3::new(x0, y1, z)];
            out.triangles.extend(quad(floor, surface));
        }
        out.grow_bounds_to_triangles();
        Ok(out)
    }

    fn grow_bounds_to_triangles(&mut self) {
        for v in self.triangles.iter().flat_map(|t| t.v) {
            self.min = self.min.min(v);
            self.max = self.max.max(v);
        }
    }

    /// Vehicles hit walls and each other with their spheres only, so the outside of the ones that
    /// were taken out gets rows of small ones.
    fn replace_spheres(&mut self, o: &Opening, removed: &[Sphere]) {
        if removed.is_empty() {
            return;
        }
        let edge = |f: fn(f32, f32) -> f32, axis: usize, sign: f32| {
            removed.iter().map(|s| s.center[axis] + s.radius * sign).reduce(f).unwrap_or(0.0)
        };
        let low = Vec3::from_array([0, 1, 2].map(|a| edge(f32::min, a, -1.0))).max(self.min);
        let high = Vec3::from_array([0, 1, 2].map(|a| edge(f32::max, a, 1.0))).min(self.max);
        let surface_near = |p: Vec3| {
            let nearest = removed
                .iter()
                .min_by(|a, b| a.center.distance_squared(p).total_cmp(&b.center.distance_squared(p)));
            nearest.map_or([0; 4], |s| s.surface)
        };
        // Evenly spread from one end to the other
        let along = |from: f32, to: f32, step: f32| -> Vec<f32> {
            let n = ((to - from) / step).ceil().max(0.0) as usize;
            if to <= from {
                return vec![(from + to) * 0.5];
            }
            (0..=n).map(|i| from + (to - from) * i as f32 / n.max(1) as f32).collect()
        };
        let mut new: Vec<Sphere> = Vec::new();
        for axis in 0..2 {
            let other = 1 - axis;
            for side in [-1.0f32, 1.0] {
                let (inner, outer) = if side < 0.0 { (o.min[axis], low[axis]) } else { (o.max[axis], high[axis]) };
                let gap = (outer - inner) * side;
                // The sides always; front and rear only where they are the end of the vehicle
                let is_end = !self.spheres.iter().any(|s| (s.center[axis] - inner) * side > 0.0);
                if axis == 1 && (gap < 0.05 || !is_end) {
                    continue;
                }
                let radius = (gap * 0.5).clamp(0.2, 0.35);
                let place = inner + side * radius.max(gap - radius);
                for a in along(low[other] + radius, high[other] - radius, 0.65) {
                    for z in along(low.z + radius, high.z - radius, 0.7) {
                        let mut center = Vec3::ZERO;
                        center[axis] = place;
                        center[other] = a;
                        center.z = z;
                        let s = Sphere { center, radius, surface: surface_near(center) };
                        let doubled = new.iter().any(|n| n.center.distance(center) < radius * 0.8);
                        if o.depth_of(&s) <= 0.02 && !doubled {
                            new.push(s);
                        }
                    }
                }
            }
        }
        self.spheres.extend(new);
    }
}

impl DffDoc {
    fn collision_place(&self) -> Option<(usize, usize)> {
        let sections = self.clump.children().iter().enumerate();
        sections.filter(|(_, c)| c.kind == CHUNK_EXTENSION).find_map(|(i, c)| {
            let at = c.children().iter().position(|c| c.kind == CHUNK_COLLISION)?;
            Some((i, at))
        })
    }

    /// `None` if the model has no collision of its own.
    pub fn collision(&self) -> RwResult<Option<Collision>> {
        match self.collision_place() {
            Some((i, at)) => {
                Collision::parse(self.clump.children()[i].children()[at].bytes()?).map(Some)
            }
            None => Ok(None),
        }
    }

    pub fn set_collision(&mut self, collision: &Collision) -> RwResult<()> {
        let (i, at) = self.collision_place().ok_or_else(broken)?;
        let bytes = collision.to_bytes()?;
        // Never write what could not be read again
        Collision::parse(&bytes)?;
        *self.clump.children_mut()?[i].children_mut()?[at].bytes_mut()? = bytes;
        self.drop_padding();
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::tests::panel_dff;
    use super::*;

    const CAR: [u8; 4] = [63, 0, 0, 0];

    /// Shaped like a real off-road car: a flat roof, a floor, slopes and large spheres inside.
    pub(crate) fn car() -> Collision {
        let p = Vec3::new;
        let mut triangles = Vec::new();
        for corners in [
            [p(-1.0, -3.0, 1.0), p(1.0, -3.0, 1.0), p(1.0, 1.0, 1.0), p(-1.0, 1.0, 1.0)],
            [p(-1.0, -3.0, -0.75), p(1.0, -3.0, -0.75), p(1.0, 3.0, -0.75), p(-1.0, 3.0, -0.75)],
            [p(-1.0, 1.0, 1.0), p(1.0, 1.0, 1.0), p(1.0, 1.5, 0.5), p(-1.0, 1.5, 0.5)],
        ] {
            triangles.extend(quad(corners, CAR));
        }
        let sphere = |x, y, z, radius| Sphere { center: p(x, y, z), radius, surface: CAR };
        let mut spheres = Vec::new();
        for y in [-2.5, -1.7, -0.9, 0.1] {
            spheres.extend([sphere(-0.5, y, 0.2, 0.875), sphere(0.5, y, 0.2, 0.875)]);
        }
        for y in [1.5, 2.8] {
            spheres.extend([sphere(-0.7, y, 0.0, 0.625), sphere(0.7, y, 0.0, 0.625)]);
        }
        let mut header = b"COL3\0\0\0\0car".to_vec();
        header.resize(HEADER, 0);
        Collision {
            header,
            version: 3,
            flags: 18,
            min: p(-1.25, -3.25, -1.0),
            max: p(1.25, 3.25, 1.5),
            spheres,
            blocks: vec![Block { min: p(-0.5, -2.0, -0.5), max: p(0.5, 2.0, 0.0), surface: CAR }],
            triangles,
            shadow: Some((1, vec![1; 18], vec![0, 0, 1, 0, 2, 0, 5, 0])),
        }
    }

    pub(crate) fn dff_with(c: &Collision) -> Vec<u8> {
        let mut doc = DffDoc::parse(&panel_dff()).unwrap();
        let lib = doc.clump.lib_id;
        let col = Chunk::raw_chunk(CHUNK_COLLISION, lib, c.to_bytes().unwrap());
        let extension = Chunk { kind: CHUNK_EXTENSION, lib_id: lib, body: Body::Children(vec![col]) };
        doc.clump.children_mut().unwrap().push(extension);
        doc.to_bytes()
    }

    /// Whether a person (a column of spheres as in the game) fits with the feet at `at`.
    pub(crate) fn has_room(c: &Collision, at: Vec3) -> bool {
        let body = [0.4, 0.9, 1.4].map(|z| Sphere { center: at + Vec3::Z * z, radius: 0.35, surface: CAR });
        body.iter().all(|b| {
            let hits = |p: Vec3, r: f32| p.distance(b.center) < r + b.radius - 0.03;
            !c.spheres.iter().any(|s| hits(s.center, s.radius))
                && !c.blocks.iter().any(|k| hits(b.center.clamp(k.min, k.max), 0.0))
                && !c.triangles.iter().any(|t| (0..=20).any(|i| (0..=20 - i).any(|j| {
                    let (u, w) = (i as f32 / 20.0, j as f32 / 20.0);
                    hits(t.v[0] * (1.0 - u - w) + t.v[1] * u + t.v[2] * w, 0.0)
                })))
        })
    }

    #[test]
    fn all_versions_are_written_back() {
        for version in [1, 2, 3] {
            let mut c = car();
            c.version = version;
            c.header[..4].copy_from_slice([b"COLL", b"COL2", b"COL3"][version as usize - 1]);
            if version < 3 {
                c.shadow = None;
            }
            if version == 1 {
                c.flags = FLAG_NOT_EMPTY;
            }
            let bytes = c.to_bytes().unwrap();
            assert_eq!(get_u32(&bytes, 4).unwrap() as usize, bytes.len() - 8);
            let again = Collision::parse(&bytes).unwrap();
            assert_eq!((&again.spheres, &again.blocks), (&c.spheres, &c.blocks));
            assert_eq!((&again.triangles, &again.shadow), (&c.triangles, &c.shadow));
            assert_eq!((again.min, again.max), (c.min, c.max));
            assert_eq!(again.to_bytes().unwrap(), bytes);
            for cut in [3, 71, 90, bytes.len() - 1] {
                assert!(Collision::parse(&bytes[..cut]).is_err(), "version {version} cut at {cut}");
            }
        }
    }

    #[test]
    fn items_can_be_moved_and_removed() {
        let c = car();
        let items = c.items();
        assert_eq!(items.len(), 3 + 1 + 12);
        assert_eq!(items[0], Item::Plate(vec![0, 1]));
        let only = |n: usize| (0..items.len()).map(|i| i == n).collect::<Vec<_>>();
        let up = Transform { move_by: [0.0, 0.0, 2.0], scale: 0.5, ..Default::default() };
        let moved = c.transformed(&items, &only(4), &up).unwrap();
        assert_eq!(moved.spheres[0].center, Vec3::new(-0.5, -2.5, 2.2));
        assert_eq!(moved.spheres[0].radius, 0.4375);
        assert_eq!(moved.spheres[1..], c.spheres[1..]);
        assert!(moved.max.z >= 2.6, "the bounds follow");
        let moved = c.transformed(&items, &only(0), &Transform { scale: 1.0, ..up }).unwrap();
        assert!(moved.triangles[..2].iter().all(|t| t.v.iter().all(|v| v.z == 3.0)));
        assert_eq!(moved.triangles[2..], c.triangles[2..]);

        let less = c.without(&items, &only(1)).unwrap();
        assert_eq!(less.triangles.len(), 4);
        assert_eq!(c.without(&items, &only(3)).unwrap().blocks.len(), 0);
        assert_eq!(c.without(&items, &only(5)).unwrap().spheres.len(), 11);
        assert!(c.without(&items, &vec![false; 16]).is_err());
        assert!(c.without(&items, &vec![true; 16]).is_err());
    }

    #[test]
    fn opening_makes_room_and_keeps_the_outside_solid() {
        let c = car();
        let o = Opening { min: [-0.8, -2.8], max: [0.8, -0.4], floor: -0.75 };
        let inside = Vec3::new(0.0, -1.5, -0.75);
        assert!(!has_room(&c, inside));
        let open = c.open(&o).unwrap();
        for (x, y) in [(0.0, -1.5), (-0.4, -2.4), (0.4, -0.8)] {
            assert!(has_room(&open, Vec3::new(x, y, -0.75)), "{x} {y}");
        }
        // The front of the roof is still there, and so is the ground
        let at = |c: &Collision, x, y| c.triangles.iter().filter_map(|t| height_at(&t.v, x, y)).fold(f32::MIN, f32::max);
        assert!((at(&open, 0.0, 0.5) - 1.0).abs() < 1e-4);
        assert_eq!(at(&open, 0.0, -1.5), -0.75);
        // Coming from outside one is stopped on every side, at every height
        for z in [-0.5, 0.0, 0.5] {
            for y in [-2.6, -2.0, -1.0, 0.0] {
                for x in [-1.0, 1.0] {
                    let p = Vec3::new(x, y, z);
                    let near = open.spheres.iter().any(|s| s.center.distance(p) < s.radius + 0.35);
                    assert!(near, "nothing at {p}");
                }
            }
            let p = Vec3::new(0.3, -3.0, z);
            assert!(open.spheres.iter().any(|s| s.center.distance(p) < s.radius + 0.35), "rear at {z}");
        }
        assert!(open.spheres.len() <= 70, "{}", open.spheres.len());
        assert!(open.open(&o).is_err(), "nothing left to open");
        let mut doc = DffDoc::parse(&dff_with(&c)).unwrap();
        doc.set_collision(&open).unwrap();
        let again = DffDoc::parse(&doc.to_bytes()).unwrap().collision().unwrap().unwrap();
        assert!(has_room(&again, inside));

        // A higher floor is added where there was none
        let high = c.open(&Opening { floor: 0.0, ..o }).unwrap();
        assert_eq!(at(&high, 0.0, -1.5), 0.0);
        assert!(has_room(&high, Vec3::new(0.0, -1.5, 0.0)));
        assert!(c.open(&Opening { max: [-0.7, -0.4], ..o }).is_err());
    }

    #[test]
    fn the_hole_in_the_visible_roof_is_found() {
        let c = car();
        // Roof with a hole from X -0.7 to 0.7 and Y -2.5 to -0.5, and a floor to look at
        let mut visible = Vec::new();
        let mut add = |x0: f32, x1: f32, y0: f32, y1: f32, z: f32| {
            let p = |x, y| Vec3::new(x, y, z);
            visible.extend(quad([p(x0, y0), p(x1, y0), p(x1, y1), p(x0, y1)], CAR).map(|t| t.v));
        };
        add(-1.1, -0.7, -3.1, 1.1, 1.05);
        add(0.7, 1.1, -3.1, 1.1, 1.05);
        add(-0.7, 0.7, -3.1, -2.5, 1.05);
        add(-0.7, 0.7, -0.5, 1.1, 1.05);
        add(-1.0, 1.0, -3.0, 1.0, -0.4);
        // Leftovers of the cutting in the corners
        add(-0.7, -0.5, -2.5, -2.2, 1.0);
        add(0.5, 0.7, -2.5, -2.2, 1.0);
        let o = c.find_opening(&visible).unwrap();
        for (a, b) in [(o.min[0], -0.7), (o.max[0], 0.7), (o.min[1], -2.5), (o.max[1], -0.5)] {
            assert!((a - b).abs() < 0.06, "{o:?}");
        }
        assert!((o.floor + 0.4).abs() < 1e-4);
        let p = |x, y| Vec3::new(x, y, 1.0);
        visible.extend(quad([p(-1.0, -3.0), p(1.0, -3.0), p(1.0, 1.0), p(-1.0, 1.0)], CAR).map(|t| t.v));
        assert_eq!(c.find_opening(&visible), None);
        assert!(has_room(&c.open(&c.default_opening()).unwrap(), Vec3::new(0.0, -2.0, -0.75)));
    }

    #[test]
    fn models_without_collision() {
        let doc = DffDoc::parse(&panel_dff()).unwrap();
        assert_eq!(doc.collision().unwrap(), None);
        assert!(doc.clone().set_collision(&car()).is_err());
    }
}
