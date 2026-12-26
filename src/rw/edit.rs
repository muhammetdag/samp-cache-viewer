//! Lossless DFF editing.
//!
//! The file is kept as a tree of raw chunks and an edit patches only the bytes it is about, so
//! everything this program does not understand (effects, bones...) is written back
//! exactly as it was read. Coordinates are the game's own: X right, Y forward, Z up.

use super::*;
use glam::{EulerRot, Mat4, Quat, Vec3};

mod collision;
mod region;
pub use collision::{Collision, Item, Opening};
#[cfg(test)]
pub(crate) use collision::tests as collision_tests;
pub use region::{Face, Influence, PartMesh};

const GEOM_TEXTURED: u32 = 0x04;
const GEOM_PRELIT: u32 = 0x08;
const GEOM_MODULATE_COLOR: u32 = 0x40;
const GEOM_TEXTURED2: u32 = 0x80;
const GEOM_NATIVE: u32 = 0x0100_0000;
const FRAME_SIZE: usize = 56;
/// Linear filtering with mipmaps, wrapped in both directions
const DEFAULT_SAMPLER: u32 = 0x1106;
pub const MAX_TEXTURE_NAME: usize = 31;

#[derive(Clone)]
enum Body {
    Raw(Vec<u8>),
    Children(Vec<Chunk>),
}

#[derive(Clone)]
struct Chunk {
    kind: u32,
    lib_id: u32,
    body: Body,
}

impl Chunk {
    fn raw_chunk(kind: u32, lib_id: u32, data: Vec<u8>) -> Self {
        let body = Body::Raw(data);
        Self { kind, lib_id, body }
    }

    fn parse(header: &ChunkHeader, data: &[u8], depth: usize) -> Self {
        let children = if is_container_chunk(header.chunk_type) && depth < 16 {
            Self::parse_children(data, depth + 1)
        } else {
            None
        };
        Self {
            kind: header.chunk_type,
            lib_id: header.lib_id,
            body: match children {
                Some(c) => Body::Children(c),
                None => Body::Raw(data.to_vec()),
            },
        }
    }

    /// `None` unless the chunks fill `data` exactly; such data is kept as plain bytes.
    fn parse_children(data: &[u8], depth: usize) -> Option<Vec<Chunk>> {
        let mut r = Reader::new(data);
        let mut out = Vec::new();
        while !r.is_eof() {
            let h = r.read_chunk_header().ok()?;
            let body = r.read_bytes(h.size as usize).ok()?;
            out.push(Self::parse(&h, body, depth));
        }
        Some(out)
    }

    fn body_len(&self) -> usize {
        match &self.body {
            Body::Raw(d) => d.len(),
            Body::Children(c) => c.iter().map(|c| 12 + c.body_len()).sum(),
        }
    }

    fn write(&self, out: &mut Vec<u8>) {
        out.extend(self.kind.to_le_bytes());
        out.extend((self.body_len() as u32).to_le_bytes());
        out.extend(self.lib_id.to_le_bytes());
        match &self.body {
            Body::Raw(d) => out.extend(d),
            Body::Children(c) => c.iter().for_each(|c| c.write(out)),
        }
    }

    fn children(&self) -> &[Chunk] {
        match &self.body {
            Body::Children(c) => c,
            Body::Raw(_) => &[],
        }
    }

    fn children_mut(&mut self) -> RwResult<&mut Vec<Chunk>> {
        match &mut self.body {
            Body::Children(c) => Ok(c),
            Body::Raw(_) => Err(unexpected()),
        }
    }

    fn all(&self, kind: u32) -> impl Iterator<Item = &Chunk> {
        self.children().iter().filter(move |c| c.kind == kind)
    }

    fn child(&self, kind: u32) -> RwResult<&Chunk> {
        self.all(kind).next().ok_or_else(unexpected)
    }

    fn nth_mut(&mut self, kind: u32, n: usize) -> RwResult<&mut Chunk> {
        self.children_mut()?
            .iter_mut()
            .filter(|c| c.kind == kind)
            .nth(n)
            .ok_or_else(unexpected)
    }

    fn remove_nth(&mut self, kind: u32, n: usize) -> RwResult<()> {
        let children = self.children_mut()?;
        let at = children
            .iter()
            .enumerate()
            .filter(|(_, c)| c.kind == kind)
            .nth(n)
            .map(|(i, _)| i)
            .ok_or_else(unexpected)?;
        children.remove(at);
        Ok(())
    }

    fn bytes(&self) -> RwResult<&[u8]> {
        match &self.body {
            Body::Raw(d) => Ok(d),
            Body::Children(_) => Err(unexpected()),
        }
    }

    fn bytes_mut(&mut self) -> RwResult<&mut Vec<u8>> {
        match &mut self.body {
            Body::Raw(d) => Ok(d),
            Body::Children(_) => Err(unexpected()),
        }
    }

    /// The bytes of the leading `Struct` child.
    fn head(&self) -> RwResult<&[u8]> {
        self.child(CHUNK_STRUCT)?.bytes()
    }

    fn head_mut(&mut self) -> RwResult<&mut Vec<u8>> {
        self.nth_mut(CHUNK_STRUCT, 0)?.bytes_mut()
    }
}

fn unexpected() -> RwError {
    RwError::new("Modelin yapısı beklenenden farklı; bu düzenleme yapılamıyor.")
}

fn get_u32(data: &[u8], at: usize) -> RwResult<u32> {
    let b = data.get(at..at + 4).ok_or_else(unexpected)?;
    Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn put_u32(data: &mut [u8], at: usize, value: u32) -> RwResult<()> {
    data.get_mut(at..at + 4)
        .ok_or_else(unexpected)?
        .copy_from_slice(&value.to_le_bytes());
    Ok(())
}

fn get_vec3(data: &[u8], at: usize) -> RwResult<Vec3> {
    let f = |i: usize| Ok(f32::from_bits(get_u32(data, at + i * 4)?));
    Ok(Vec3::new(f(0)?, f(1)?, f(2)?))
}

fn put_vec3(data: &mut [u8], at: usize, v: Vec3) -> RwResult<()> {
    for (i, c) in v.to_array().into_iter().enumerate() {
        put_u32(data, at + i * 4, c.to_bits())?;
    }
    Ok(())
}

fn add_to_count(data: &mut [u8], delta: i32) -> RwResult<()> {
    let count = get_u32(data, 0)?
        .checked_add_signed(delta)
        .ok_or_else(unexpected)?;
    put_u32(data, 0, count)
}

fn string_body(name: &str) -> Vec<u8> {
    let mut data = name.as_bytes().to_vec();
    data.resize((name.len() / 4 + 1) * 4, 0);
    data
}

pub fn validate_texture_name(name: &str) -> RwResult<()> {
    if name.len() > MAX_TEXTURE_NAME {
        return Err(RwError::new(format!(
            "Doku adı en fazla {MAX_TEXTURE_NAME} karakter olabilir."
        )));
    }
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(RwError::new(
            "Doku adı boş olamaz; boşluk ve Türkçe harf içeremez.",
        ));
    }
    Ok(())
}

/// Byte offsets inside a geometry struct.
struct Layout {
    vertices: usize,
    triangles: usize,
    triangles_at: usize,
    morphs: usize,
    morphs_at: usize,
}

fn layout(data: &[u8], version: u32) -> RwResult<Layout> {
    let flags = get_u32(data, 0)?;
    if flags & GEOM_NATIVE != 0 {
        return Err(unexpected());
    }
    let triangles = get_u32(data, 4)? as usize;
    let vertices = get_u32(data, 8)? as usize;
    let morphs = get_u32(data, 12)? as usize;
    let uv_sets = match (flags >> 16) & 0xFF {
        0 if flags & GEOM_TEXTURED2 != 0 => 2,
        0 if flags & GEOM_TEXTURED != 0 => 1,
        n => n as usize,
    };
    let mut at = if version < 0x34000 { 28 } else { 16 };
    if flags & GEOM_PRELIT != 0 {
        at += vertices * 4;
    }
    at += vertices * 8 * uv_sets;
    let l = Layout {
        vertices,
        triangles,
        triangles_at: at,
        morphs,
        morphs_at: at + triangles * 8,
    };
    if l.morphs_at > data.len() {
        return Err(unexpected());
    }
    Ok(l)
}

/// A movable piece of the model.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub name: String,
    pub frame: usize,
    pub geometry: usize,
    pub triangles: usize,
    /// Bound to bones, so it cannot be moved on its own
    pub skinned: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Material {
    pub color: [u8; 4],
    pub texture: Option<String>,
}

/// Rotation and scale happen around the centre of the part.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform {
    pub move_by: [f32; 3],
    pub rotate_deg: [f32; 3],
    pub scale: f32,
}

impl Default for Transform {
    fn default() -> Self {
        Self {
            move_by: [0.0; 3],
            rotate_deg: [0.0; 3],
            scale: 1.0,
        }
    }
}

impl Transform {
    fn around(&self, pivot: Vec3) -> Mat4 {
        let [x, y, z] = self.rotate_deg.map(f32::to_radians);
        Mat4::from_scale_rotation_translation(
            Vec3::splat(self.scale),
            Quat::from_euler(EulerRot::ZYX, z, y, x),
            pivot + Vec3::from_array(self.move_by),
        ) * Mat4::from_translation(-pivot)
    }
}

#[derive(Clone)]
pub struct DffDoc {
    clump: Chunk,
    /// Whatever follows the model, normally zero padding up to the next IMG sector
    tail: Vec<u8>,
}

impl DffDoc {
    pub fn parse(data: &[u8]) -> RwResult<Self> {
        let mut r = Reader::new(data);
        let h = r.read_chunk_header()?;
        if h.chunk_type != CHUNK_CLUMP {
            return Err(unexpected());
        }
        let clump = Chunk::parse(&h, r.read_bytes(h.size as usize)?, 0);
        let tail = data[r.pos..].to_vec();
        let doc = Self { clump, tail };
        // Every edit relies on these, so an odd file is refused before anything is changed
        doc.frame_matrices()?;
        for i in 0..doc.part_count() {
            doc.part(i)?;
        }
        if doc.part_count() == 0 {
            return Err(unexpected());
        }
        Ok(doc)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(12 + self.clump.body_len() + self.tail.len());
        self.clump.write(&mut out);
        out.extend(&self.tail);
        out
    }

    fn drop_padding(&mut self) {
        if self.tail.iter().all(|&b| b == 0) {
            self.tail.clear();
        }
    }

    // ---- Reading ----

    fn part_count(&self) -> usize {
        self.clump.all(CHUNK_ATOMIC).count()
    }

    fn geometry(&self, index: usize) -> RwResult<&Chunk> {
        let list = self.clump.child(CHUNK_GEOMETRY_LIST)?;
        let geometry = list.all(CHUNK_GEOMETRY).nth(index);
        geometry.ok_or_else(unexpected)
    }

    fn geometry_mut(&mut self, index: usize) -> RwResult<&mut Chunk> {
        self.clump
            .nth_mut(CHUNK_GEOMETRY_LIST, 0)?
            .nth_mut(CHUNK_GEOMETRY, index)
    }

    /// Frame and geometry index of an atomic.
    fn atomic(&self, index: usize) -> RwResult<(usize, usize)> {
        let atomic = self.clump.all(CHUNK_ATOMIC).nth(index);
        let head = atomic.ok_or_else(unexpected)?.head()?;
        Ok((get_u32(head, 0)? as usize, get_u32(head, 4)? as usize))
    }

    fn frame_count(&self) -> RwResult<usize> {
        let head = self.clump.child(CHUNK_FRAME_LIST)?.head()?;
        let count = get_u32(head, 0)? as usize;
        if count > head.len() / FRAME_SIZE {
            return Err(unexpected());
        }
        Ok(count)
    }

    fn frame_name(&self, frame: usize) -> String {
        self.clump
            .child(CHUNK_FRAME_LIST)
            .ok()
            .and_then(|l| l.all(CHUNK_EXTENSION).nth(frame))
            .and_then(|e| e.child(CHUNK_FRAME_NAME).ok())
            .and_then(|n| n.bytes().ok())
            .map(Reader::read_cstr_all)
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| format!("frame_{frame}"))
    }

    fn frame_parent(&self, frame: usize) -> RwResult<Option<usize>> {
        let head = self.clump.child(CHUNK_FRAME_LIST)?.head()?;
        let parent = get_u32(head, 4 + frame * FRAME_SIZE + 48)? as i32;
        Ok(usize::try_from(parent).ok())
    }

    /// World matrix of every frame.
    fn frame_matrices(&self) -> RwResult<Vec<Mat4>> {
        let head = self.clump.child(CHUNK_FRAME_LIST)?.head()?;
        let count = self.frame_count()?;
        let mut local = Vec::with_capacity(count);
        for i in 0..count {
            let at = 4 + i * FRAME_SIZE;
            local.push(Mat4::from_cols(
                get_vec3(head, at)?.extend(0.0),
                get_vec3(head, at + 12)?.extend(0.0),
                get_vec3(head, at + 24)?.extend(0.0),
                get_vec3(head, at + 36)?.extend(1.0),
            ));
        }
        let mut world = Vec::with_capacity(count);
        for i in 0..count {
            let mut m = local[i];
            let mut parent = self.frame_parent(i)?;
            let mut steps = 0;
            while let Some(p) = parent {
                steps += 1;
                if p >= count || steps > count {
                    return Err(unexpected());
                }
                m = local[p] * m;
                parent = self.frame_parent(p)?;
            }
            world.push(m);
        }
        Ok(world)
    }

    fn part(&self, index: usize) -> RwResult<Part> {
        let (frame, geometry) = self.atomic(index)?;
        if frame >= self.frame_count()? {
            return Err(unexpected());
        }
        let g = self.geometry(geometry)?;
        let triangles = layout(g.head()?, unpack_rw_version(g.child(CHUNK_STRUCT)?.lib_id))?.triangles;
        let skinned = g
            .child(CHUNK_EXTENSION)
            .is_ok_and(|e| e.child(CHUNK_SKIN_PLG).is_ok());
        Ok(Part {
            name: self.frame_name(frame),
            frame,
            geometry,
            triangles,
            skinned,
        })
    }

    pub fn parts(&self) -> Vec<Part> {
        (0..self.part_count())
            .filter_map(|i| self.part(i).ok())
            .collect()
    }

    /// Named frames without a mesh: wheel, light, exhaust and seat positions.
    pub fn dummies(&self) -> Vec<(usize, String)> {
        let used: Vec<usize> = self.parts().iter().map(|p| p.frame).collect();
        (0..self.frame_count().unwrap_or(0))
            .filter(|f| !used.contains(f) && matches!(self.frame_parent(*f), Ok(Some(_))))
            .map(|f| (f, self.frame_name(f)))
            .collect()
    }

    pub fn dummy_name(&self, frame: usize) -> String {
        self.frame_name(frame)
    }

    pub fn frame_position(&self, frame: usize) -> Option<Vec3> {
        let world = self.frame_matrices().ok()?;
        world.get(frame).map(|m| m.w_axis.truncate())
    }

    /// The damaged version of an intact part, or the other way round.
    pub fn counterpart(&self, part: usize) -> Option<usize> {
        let parts = self.parts();
        let name = parts.get(part)?.name.to_ascii_lowercase();
        let other = if let Some(base) = name.strip_suffix("_ok") {
            format!("{base}_dam")
        } else {
            format!("{}_ok", name.strip_suffix("_dam")?)
        };
        parts.iter().position(|p| p.name.eq_ignore_ascii_case(&other))
    }

    /// Centre of the drawn triangles. Unused vertices may hold garbage.
    pub fn part_center(&self, part: usize) -> RwResult<Vec3> {
        let (frame, geometry) = self.atomic(part)?;
        let world = *self.frame_matrices()?.get(frame).ok_or_else(unexpected)?;
        let g = self.geometry(geometry)?.child(CHUNK_STRUCT)?;
        let data = g.bytes()?;
        let l = layout(data, unpack_rw_version(g.lib_id))?;
        let positions = l.morphs_at + 24;
        let (mut min, mut max) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
        for t in 0..l.triangles {
            for corner in [0, 2, 6] {
                let at = l.triangles_at + t * 8 + corner;
                let b = data.get(at..at + 2).ok_or_else(unexpected)?;
                let vertex = u16::from_le_bytes([b[0], b[1]]) as usize;
                if vertex < l.vertices {
                    let p = world.transform_point3(get_vec3(data, positions + vertex * 12)?);
                    if p.is_finite() {
                        min = min.min(p);
                        max = max.max(p);
                    }
                }
            }
        }
        let center = (min + max) * 0.5;
        if center.is_finite() {
            Ok(center)
        } else {
            Err(unexpected())
        }
    }

    pub fn materials(&self, part: usize) -> RwResult<Vec<Material>> {
        let (_, geometry) = self.atomic(part)?;
        let list = self.geometry(geometry)?.child(CHUNK_MATERIAL_LIST)?;
        list.all(CHUNK_MATERIAL)
            .map(|m| {
                let color = get_u32(m.head()?, 4)?.to_le_bytes();
                let texture = match m.child(CHUNK_TEXTURE) {
                    Ok(t) => Some(Reader::read_cstr_all(t.child(CHUNK_STRING)?.bytes()?)),
                    Err(_) => None,
                };
                Ok(Material { color, texture })
            })
            .collect()
    }

    // ---- Editing ----

    /// Gives the part its own geometry if others use it too, so an edit stays with this part.
    fn own_geometry(&mut self, part: usize) -> RwResult<usize> {
        let (_, geometry) = self.atomic(part)?;
        let users = (0..self.part_count())
            .filter(|&i| self.atomic(i).is_ok_and(|(_, g)| g == geometry))
            .count();
        if users < 2 {
            return Ok(geometry);
        }
        let copy = self.geometry(geometry)?.clone();
        let list = self.clump.nth_mut(CHUNK_GEOMETRY_LIST, 0)?;
        let fresh = list.all(CHUNK_GEOMETRY).count();
        list.children_mut()?.push(copy);
        add_to_count(list.head_mut()?, 1)?;
        let atomic = self.clump.nth_mut(CHUNK_ATOMIC, part)?;
        put_u32(atomic.head_mut()?, 4, fresh as u32)?;
        Ok(fresh)
    }

    pub fn remove_part(&mut self, part: usize) -> RwResult<()> {
        if self.part_count() < 2 {
            return Err(RwError::new("Modelin son parçası silinemez."));
        }
        let (_, geometry) = self.atomic(part)?;
        self.clump.remove_nth(CHUNK_ATOMIC, part)?;
        add_to_count(self.clump.head_mut()?, -1)?;

        let count = self.part_count();
        let still_used = (0..count).any(|i| self.atomic(i).is_ok_and(|(_, g)| g == geometry));
        if !still_used {
            let list = self.clump.nth_mut(CHUNK_GEOMETRY_LIST, 0)?;
            list.remove_nth(CHUNK_GEOMETRY, geometry)?;
            add_to_count(list.head_mut()?, -1)?;
            for i in 0..count {
                let (_, g) = self.atomic(i)?;
                if g > geometry {
                    let atomic = self.clump.nth_mut(CHUNK_ATOMIC, i)?;
                    put_u32(atomic.head_mut()?, 4, g as u32 - 1)?;
                }
            }
        }
        self.drop_padding();
        Ok(())
    }

    /// Writes the transform into the vertices: the game resets the matrices of many vehicle parts.
    pub fn transform_part(&mut self, part: usize, t: &Transform, pivot: Vec3) -> RwResult<()> {
        let info = self.part(part)?;
        if info.skinned {
            return Err(RwError::new(
                "Bu parça kemiklere bağlı; taşımak animasyonu bozar.",
            ));
        }
        let world = self.frame_matrices()?[info.frame];
        let m = world.inverse() * t.around(pivot) * world;
        if !m.is_finite() || t.scale <= 0.0 {
            return Err(unexpected());
        }
        let normals = m.inverse().transpose();

        let index = self.own_geometry(part)?;
        let geometry = self.geometry_mut(index)?;
        let head = geometry.nth_mut(CHUNK_STRUCT, 0)?;
        let version = unpack_rw_version(head.lib_id);
        let data = head.bytes_mut()?;
        let l = layout(data, version)?;
        let mut at = l.morphs_at;
        for _ in 0..l.morphs {
            // Bounding sphere, used by the game to skip what is off screen
            let center = m.transform_point3(get_vec3(data, at)?);
            let radius = f32::from_bits(get_u32(data, at + 12)?) * t.scale;
            put_vec3(data, at, center)?;
            put_u32(data, at + 12, radius.to_bits())?;
            let has_positions = get_u32(data, at + 16)? != 0;
            let has_normals = get_u32(data, at + 20)? != 0;
            at += 24;
            if has_positions {
                for _ in 0..l.vertices {
                    let p = m.transform_point3(get_vec3(data, at)?);
                    put_vec3(data, at, p)?;
                    at += 12;
                }
            }
            if has_normals {
                for _ in 0..l.vertices {
                    let n = get_vec3(data, at)?;
                    let turned = normals.transform_vector3(n).normalize_or_zero() * n.length();
                    put_vec3(data, at, turned)?;
                    at += 12;
                }
            }
        }
        if let Ok(extension) = geometry.nth_mut(CHUNK_EXTENSION, 0) {
            if let Ok(effects) = extension.nth_mut(CHUNK_2DFX, 0) {
                move_effects(effects.bytes_mut()?, &m)?;
            }
        }
        self.drop_padding();
        Ok(())
    }

    /// Moves a frame and everything attached to it.
    pub fn move_frame(&mut self, frame: usize, by: [f32; 3]) -> RwResult<()> {
        let parent = match self.frame_parent(frame)? {
            Some(p) => self.frame_matrices()?[p],
            None => Mat4::IDENTITY,
        };
        let by = parent.inverse().transform_vector3(Vec3::from_array(by));
        if !by.is_finite() {
            return Err(unexpected());
        }
        let head = self.clump.nth_mut(CHUNK_FRAME_LIST, 0)?.head_mut()?;
        let at = 4 + frame * FRAME_SIZE + 36;
        let position = get_vec3(head, at)?;
        put_vec3(head, at, position + by)?;
        self.drop_padding();
        Ok(())
    }

    fn material_mut(&mut self, part: usize, material: usize) -> RwResult<&mut Chunk> {
        let geometry = self.own_geometry(part)?;
        self.geometry_mut(geometry)?
            .nth_mut(CHUNK_MATERIAL_LIST, 0)?
            .nth_mut(CHUNK_MATERIAL, material)
    }

    pub fn set_color(&mut self, part: usize, material: usize, color: [u8; 4]) -> RwResult<()> {
        let head = self.material_mut(part, material)?.head_mut()?;
        put_u32(head, 4, u32::from_le_bytes(color))?;
        // Without this flag the game ignores material colours
        let (_, geometry) = self.atomic(part)?;
        let head = self.geometry_mut(geometry)?.head_mut()?;
        let flags = get_u32(head, 0)?;
        put_u32(head, 0, flags | GEOM_MODULATE_COLOR)?;
        self.drop_padding();
        Ok(())
    }

    /// `None` removes the texture and leaves the plain colour.
    pub fn set_texture(&mut self, part: usize, material: usize, name: Option<&str>) -> RwResult<()> {
        if let Some(name) = name {
            validate_texture_name(name)?;
            let (_, geometry) = self.atomic(part)?;
            let flags = get_u32(self.geometry(geometry)?.head()?, 0)?;
            if flags & (GEOM_TEXTURED | GEOM_TEXTURED2 | 0x00FF_0000) == 0 {
                return Err(RwError::new(
                    "Bu parçada kaplama koordinatı (UV) yok; doku eklenemez.",
                ));
            }
        }
        let m = self.material_mut(part, material)?;
        let lib_id = m.lib_id;
        let textured = m.child(CHUNK_TEXTURE).is_ok();
        match name {
            Some(name) if textured => {
                let t = m.nth_mut(CHUNK_TEXTURE, 0)?;
                *t.nth_mut(CHUNK_STRING, 0)?.bytes_mut()? = string_body(name);
                // The mask belongs to the old texture
                if let Ok(mask) = t.nth_mut(CHUNK_STRING, 1) {
                    *mask.bytes_mut()? = string_body("");
                }
            }
            Some(name) => {
                let texture = Chunk {
                    kind: CHUNK_TEXTURE,
                    lib_id,
                    body: Body::Children(vec![
                        Chunk::raw_chunk(CHUNK_STRUCT, lib_id, DEFAULT_SAMPLER.to_le_bytes().to_vec()),
                        Chunk::raw_chunk(CHUNK_STRING, lib_id, string_body(name)),
                        Chunk::raw_chunk(CHUNK_STRING, lib_id, string_body("")),
                        Chunk::raw_chunk(CHUNK_EXTENSION, lib_id, Vec::new()),
                    ]),
                };
                // Always right after the struct
                m.children_mut()?.insert(1, texture);
            }
            None if textured => m.remove_nth(CHUNK_TEXTURE, 0)?,
            None => {}
        }
        put_u32(m.head_mut()?, 12, name.is_some() as u32)?;
        self.drop_padding();
        Ok(())
    }
}

/// Lights, particles and other effects placed relative to the geometry.
fn move_effects(data: &mut [u8], m: &Mat4) -> RwResult<()> {
    let mut at = 4;
    for _ in 0..get_u32(data, 0)? {
        let p = m.transform_point3(get_vec3(data, at)?);
        put_vec3(data, at, p)?;
        at += 20 + get_u32(data, at + 16)? as usize;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::rw::dff::parse_dff;

    const LIB: u32 = 0x1803_FFFF;

    fn node(kind: u32, children: Vec<Chunk>) -> Chunk {
        Chunk { kind, lib_id: LIB, body: Body::Children(children) }
    }

    fn leaf(kind: u32, words: &[u32]) -> Chunk {
        Chunk::raw_chunk(kind, LIB, words.iter().flat_map(|w| w.to_le_bytes()).collect())
    }

    fn floats(v: &[f32]) -> Vec<u32> {
        v.iter().map(|f| f.to_bits()).collect()
    }

    fn geometry(texture: &str) -> Chunk {
        // Positions, normals, one UV set; no colour modulation. Vertex 3 is unused garbage.
        let mut head = vec![0x0001_0016, 1, 4, 1];
        head.extend(floats(&[0.0; 8]));
        head.extend([1 << 16, 2 << 16]); // v2=0 v1=1 material=0 v3=2
        head.extend(floats(&[0.0, 0.0, 0.0, 2.0]));
        head.extend([1, 1]);
        head.extend(floats(&[
            0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 2.0, 0.0, 9e20, 0.0, 0.0,
        ]));
        head.extend(floats(&[1.0, 0.0, 0.0].repeat(4)));
        let textured = node(
            CHUNK_MATERIAL,
            vec![
                leaf(CHUNK_STRUCT, &[0, 0xFF00_FF3C, 0, 1, 0, 0, 0]),
                node(
                    CHUNK_TEXTURE,
                    vec![
                        leaf(CHUNK_STRUCT, &[DEFAULT_SAMPLER]),
                        Chunk::raw_chunk(CHUNK_STRING, LIB, string_body(texture)),
                        Chunk::raw_chunk(CHUNK_STRING, LIB, string_body("mask")),
                        node(CHUNK_EXTENSION, vec![]),
                    ],
                ),
                node(CHUNK_EXTENSION, vec![leaf(CHUNK_REFLECTION_MATERIAL, &[7, 7])]),
            ],
        );
        let plain = node(
            CHUNK_MATERIAL,
            vec![
                leaf(CHUNK_STRUCT, &[0, 0xFF0A_0A0A, 0, 0, 0, 0, 0]),
                node(CHUNK_EXTENSION, vec![]),
            ],
        );
        let materials = leaf(CHUNK_STRUCT, &[2, u32::MAX, u32::MAX]);
        node(
            CHUNK_GEOMETRY,
            vec![
                leaf(CHUNK_STRUCT, &head),
                node(CHUNK_MATERIAL_LIST, vec![materials, textured, plain]),
                node(CHUNK_EXTENSION, vec![leaf(CHUNK_2DFX, &[1, 0, 0, 0, 9, 4, 5])]),
            ],
        )
    }

    /// `chassis`, `door_ok` and `door_dam`; the door hangs on a dummy turned by 90 degrees.
    pub(crate) fn sample_dff() -> Vec<u8> {
        sample_dff_with(0)
    }

    /// The same with `extra` more parts, all using the mesh of `chassis`.
    pub(crate) fn sample_dff_with(extra: u32) -> Vec<u8> {
        let frames: [(&str, i32, [f32; 3], bool); 6] = [
            ("car", -1, [0.0; 3], false),
            ("chassis", 0, [0.0; 3], false),
            ("door_dummy", 0, [1.0, 2.0, 3.0], true),
            ("door_ok", 2, [0.0; 3], false),
            ("door_dam", 2, [0.0; 3], false),
            ("wheel_rf_dummy", 2, [0.0; 3], false),
        ];
        let mut head = vec![frames.len() as u32];
        let mut names = Vec::new();
        for (name, parent, pos, turned) in frames {
            head.extend(floats(if turned {
                &[0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0]
            } else {
                &[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]
            }));
            head.extend(floats(&pos));
            head.extend([parent as u32, 0]);
            let name = Chunk::raw_chunk(CHUNK_FRAME_NAME, LIB, name.as_bytes().to_vec());
            names.push(node(CHUNK_EXTENSION, vec![name]));
        }
        names.insert(0, leaf(CHUNK_STRUCT, &head));
        let atomic = |frame, geometry| {
            let head = leaf(CHUNK_STRUCT, &[frame, geometry, 5, 0]);
            node(CHUNK_ATOMIC, vec![head, node(CHUNK_EXTENSION, vec![])])
        };
        let mut clump = node(
            CHUNK_CLUMP,
            vec![
                leaf(CHUNK_STRUCT, &[3 + extra, 0, 0]),
                node(CHUNK_FRAME_LIST, names),
                node(
                    CHUNK_GEOMETRY_LIST,
                    vec![leaf(CHUNK_STRUCT, &[3]), geometry("body"), geometry("door"), geometry("door")],
                ),
                atomic(1, 0),
                atomic(3, 1),
                atomic(4, 2),
                Chunk::raw_chunk(CHUNK_EXTENSION, LIB, b"not a chunk".to_vec()),
            ],
        );
        for _ in 0..extra {
            clump.children_mut().unwrap().insert(6, atomic(1, 0));
        }
        let mut out = Vec::new();
        clump.write(&mut out);
        out.resize(out.len().div_ceil(2048) * 2048, 0);
        out
    }

    /// One part: a floor of 4 x 4 squares from X -2 to 2 and Y 0 to 4 (halved), cut by a texture
    /// seam at X = 0, with a wall standing on its far edge. Drawn as triangle lists.
    pub(crate) fn panel_dff() -> Vec<u8> {
        let mut points: Vec<([f32; 3], [f32; 3], [f32; 2])> = Vec::new();
        let mut faces: Vec<([u32; 3], u32)> = Vec::new();
        for half in 0..2 {
            let start = points.len() as u32;
            for y in 0..5 {
                for x in 0..3 {
                    let px = (x + half * 2) as f32 * 0.5 - 1.0;
                    points.push(([px, y as f32 * 0.5, 0.0], [0.0, 0.0, 1.0], [x as f32, y as f32]));
                }
            }
            for y in 0..4 {
                for x in 0..2 {
                    let a = start + y * 3 + x;
                    faces.push(([a, a + 1, a + 4], 0));
                    faces.push(([a, a + 4, a + 3], 0));
                }
            }
        }
        // On the last square of the right half, facing the floor
        let start = points.len() as u32;
        for (x, z) in [(0.5, 0.0), (1.0, 0.0), (1.0, 1.0), (0.5, 1.0)] {
            points.push(([x, 2.0, z], [0.0, -1.0, 0.0], [x, z]));
        }
        faces.push(([start, start + 1, start + 2], 1));
        faces.push(([start, start + 2, start + 3], 1));

        let mut head = vec![0x0001_0016, faces.len() as u32, points.len() as u32, 1];
        points.iter().for_each(|p| head.extend(floats(&p.2)));
        for ([a, b, c], m) in &faces {
            head.extend([b | a << 16, m | c << 16]);
        }
        head.extend(floats(&[0.0, 1.0, 0.0, 1.5]));
        head.extend([1, 1]);
        points.iter().for_each(|p| head.extend(floats(&p.0)));
        points.iter().for_each(|p| head.extend(floats(&p.1)));
        let mut bin_mesh = vec![0, 2, faces.len() as u32 * 3];
        for m in 0..2 {
            let indices: Vec<u32> = faces.iter().filter(|f| f.1 == m).flat_map(|f| f.0).collect();
            bin_mesh.extend([indices.len() as u32, m]);
            bin_mesh.extend(indices);
        }
        let night: Vec<u32> = std::iter::once(1).chain(points.iter().map(|_| 0xFF80_4020)).collect();
        let material = |color| {
            let head = leaf(CHUNK_STRUCT, &[0, color, 0, 0, 0, 0, 0]);
            node(CHUNK_MATERIAL, vec![head, node(CHUNK_EXTENSION, vec![])])
        };
        let geometry = node(
            CHUNK_GEOMETRY,
            vec![
                leaf(CHUNK_STRUCT, &head),
                node(
                    CHUNK_MATERIAL_LIST,
                    vec![leaf(CHUNK_STRUCT, &[2, u32::MAX, u32::MAX]), material(0xFF20_2020), material(0xFF40_4040)],
                ),
                node(
                    CHUNK_EXTENSION,
                    vec![leaf(CHUNK_BIN_MESH_PLG, &bin_mesh), leaf(CHUNK_NIGHT_VERTEX_COLORS, &night)],
                ),
            ],
        );
        let mut frame = vec![1];
        frame.extend(floats(&[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]));
        frame.extend([u32::MAX, 0]);
        let name = Chunk::raw_chunk(CHUNK_FRAME_NAME, LIB, b"panel".to_vec());
        let clump = node(
            CHUNK_CLUMP,
            vec![
                leaf(CHUNK_STRUCT, &[1, 0, 0]),
                node(CHUNK_FRAME_LIST, vec![leaf(CHUNK_STRUCT, &frame), node(CHUNK_EXTENSION, vec![name])]),
                node(CHUNK_GEOMETRY_LIST, vec![leaf(CHUNK_STRUCT, &[1]), geometry]),
                node(CHUNK_ATOMIC, vec![leaf(CHUNK_STRUCT, &[0, 0, 5, 0]), node(CHUNK_EXTENSION, vec![])]),
            ],
        );
        let mut out = Vec::new();
        clump.write(&mut out);
        out
    }

    fn near(a: Vec3, b: [f32; 3]) -> bool {
        (a - Vec3::from_array(b)).length() < 1e-4
    }

    #[test]
    fn unchanged_model_is_written_back_exactly() {
        let data = sample_dff();
        assert!(DffDoc::parse(&data).unwrap().to_bytes() == data);
        assert!(DffDoc::parse(&data[..200]).is_err());
        assert!(DffDoc::parse(&[]).is_err());
    }

    #[test]
    fn parts_dummies_and_counterparts() {
        let doc = DffDoc::parse(&sample_dff()).unwrap();
        let names: Vec<_> = doc.parts().into_iter().map(|p| p.name).collect();
        assert_eq!(names, ["chassis", "door_ok", "door_dam"]);
        let dummies: Vec<_> = doc.dummies().into_iter().map(|d| d.1).collect();
        assert_eq!(dummies, ["door_dummy", "wheel_rf_dummy"]);
        assert_eq!((doc.counterpart(1), doc.counterpart(2), doc.counterpart(0)), (Some(2), Some(1), None));
    }

    #[test]
    fn transform_uses_world_axes_and_the_part_centre() {
        let mut doc = DffDoc::parse(&sample_dff()).unwrap();
        // The unused garbage vertex does not count
        assert!(near(doc.part_center(1).unwrap(), [0.0, 3.0, 3.0]));
        let pivot = doc.part_center(1).unwrap();
        let t = Transform { move_by: [0.5, 0.0, 0.0], rotate_deg: [0.0, 0.0, 90.0], scale: 2.0 };
        doc.transform_part(1, &t, pivot).unwrap();
        assert!(near(doc.part_center(1).unwrap(), [0.5, 3.0, 3.0]));
        assert!(near(doc.part_center(0).unwrap(), [1.0, 1.0, 0.0]), "others stay");

        let model = parse_dff(&doc.to_bytes()).unwrap();
        // Corner at (1,2,3): offset (1,-1) from the centre, doubled and turned to (2,2). Y-up here.
        let v = &model.render_meshes[1].vertices;
        assert!(v.iter().any(|v| near(Vec3::from(v.pos), [2.5, 3.0, -5.0])), "{v:?}");
        // Normal: X, turned by the dummy to Y and by the edit to -X
        assert!(near(Vec3::from(v[0].normal), [-1.0, 0.0, 0.0]), "{v:?}");
        // The effect sat on that corner and follows it
        let fx = doc.geometry(1).unwrap().child(CHUNK_EXTENSION).unwrap().child(CHUNK_2DFX).unwrap();
        let world = doc.frame_matrices().unwrap()[3];
        assert!(near(world.transform_point3(get_vec3(fx.bytes().unwrap(), 4).unwrap()), [2.5, 5.0, 3.0]));
    }

    #[test]
    fn moving_a_dummy_takes_its_children_along() {
        let mut doc = DffDoc::parse(&sample_dff()).unwrap();
        doc.move_frame(5, [0.0, 1.0, 0.0]).unwrap();
        assert!(near(doc.frame_position(5).unwrap(), [1.0, 3.0, 3.0]), "world axes");
        doc.move_frame(2, [0.0, 0.0, 1.0]).unwrap();
        assert!(near(doc.part_center(1).unwrap(), [0.0, 3.0, 4.0]));
        assert!(near(doc.frame_position(5).unwrap(), [1.0, 3.0, 4.0]));
    }

    #[test]
    fn removing_a_part_keeps_the_rest_linked() {
        let mut doc = DffDoc::parse(&sample_dff()).unwrap();
        doc.set_texture(2, 0, Some("broken")).unwrap();
        doc.remove_part(1).unwrap();
        let model = parse_dff(&doc.to_bytes()).unwrap();
        assert!(model.warnings.is_empty(), "{:?}", model.warnings);
        assert_eq!(model.geometries.len(), 2);
        assert_eq!(model.render_meshes[1].frame_name, "door_dam");
        assert_eq!(model.render_meshes[1].material.texture_name, "broken");
        assert_eq!(get_u32(doc.clump.head().unwrap(), 0).unwrap(), 2);
        doc.remove_part(0).unwrap();
        assert!(doc.remove_part(0).is_err());
    }

    #[test]
    fn material_edits_touch_only_that_material() {
        let mut doc = DffDoc::parse(&sample_dff()).unwrap();
        doc.set_color(0, 0, [1, 2, 3, 128]).unwrap();
        doc.set_texture(0, 0, Some("a_longer_name")).unwrap();
        doc.set_texture(0, 1, Some("new")).unwrap();
        let doc = DffDoc::parse(&doc.to_bytes()).unwrap();
        let m = doc.materials(0).unwrap();
        assert_eq!(m[0], Material { color: [1, 2, 3, 128], texture: Some("a_longer_name".into()) });
        assert_eq!(m[1], Material { color: [10, 10, 10, 255], texture: Some("new".into()) });
        assert_eq!(doc.materials(1).unwrap()[0].texture.as_deref(), Some("door"));
        assert!(get_u32(doc.geometry(0).unwrap().head().unwrap(), 0).unwrap() & GEOM_MODULATE_COLOR != 0);

        let mut doc = doc;
        doc.set_texture(0, 0, None).unwrap();
        assert_eq!(doc.materials(0).unwrap()[0].texture, None);
        assert_eq!(parse_dff(&doc.to_bytes()).unwrap().texture_names, ["door", "new"]);
        assert!(doc.set_texture(0, 0, Some("şapka")).is_err());
        assert!(doc.set_texture(0, 0, Some(&"x".repeat(32))).is_err());
    }

    #[test]
    fn shared_geometry_is_copied_before_an_edit() {
        let mut doc = DffDoc::parse(&sample_dff()).unwrap();
        let atomic = doc.clump.nth_mut(CHUNK_ATOMIC, 2).unwrap();
        put_u32(atomic.head_mut().unwrap(), 4, 1).unwrap();
        doc.set_color(1, 0, [9, 9, 9, 255]).unwrap();
        assert_eq!(doc.materials(1).unwrap()[0].color, [9, 9, 9, 255]);
        assert_eq!(doc.materials(2).unwrap()[0].color, [60, 255, 0, 255]);
        assert_eq!(parse_dff(&doc.to_bytes()).unwrap().geometries.len(), 4);
    }
}
