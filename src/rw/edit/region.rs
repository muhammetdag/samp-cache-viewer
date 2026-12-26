//! Editing some of the triangles of a part.
//!
//! Vertices that lie on the same spot (texture seams, hard edges) always move together, so an
//! edit never tears the surface open.

use super::*;
use rayon::prelude::*;
use std::collections::{BTreeMap, HashMap, HashSet};

const GEOM_TRISTRIP: u32 = 0x01;
const MAX_VERTICES: usize = 65535;
/// Metres. Vertices closer than this count as one
const SAME_SPOT: f32 = 0.001;
/// Left and right halves are rarely exact mirror images
const MIRROR_SPOT: f32 = 0.01;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Face {
    pub v: [u32; 3],
    /// Position in the material list of the geometry
    pub material: u32,
}

/// The triangles of one part in the game's world space (Z up).
#[derive(Debug, Clone, Default)]
pub struct PartMesh {
    pub positions: Vec<Vec3>,
    normals: Vec<Vec3>,
    pub faces: Vec<Face>,
    /// The same number for vertices on the same spot
    spot: Vec<u32>,
    used: Vec<bool>,
}

/// How strongly an edit of the selection moves each vertex.
#[derive(Debug, Clone)]
pub struct Influence {
    weights: Vec<f32>,
    /// Sign of X on the selected side when both sides are edited
    side: Option<f32>,
    pub pivot: Vec3,
}

impl Influence {
    /// 1 on the selection, 0 where nothing moves
    pub fn weight(&self, vertex: usize) -> f32 {
        self.weights[vertex]
    }
}

fn mirror(v: Vec3) -> Vec3 {
    Vec3::new(-v.x, v.y, v.z)
}

impl PartMesh {
    pub fn corners(&self, face: usize) -> [Vec3; 3] {
        self.faces[face].v.map(|i| self.positions[i as usize])
    }

    pub fn center(&self, face: usize) -> Vec3 {
        let [a, b, c] = self.corners(face);
        (a + b + c) / 3.0
    }

    /// Not normalised: its length is twice the area.
    fn cross(&self, face: usize) -> Vec3 {
        let [a, b, c] = self.corners(face);
        (b - a).cross(c - a)
    }

    fn edges(&self, face: usize) -> [(u32, u32); 3] {
        let [a, b, c] = self.faces[face].v.map(|i| self.spot[i as usize]);
        [(a, b), (b, c), (c, a)].map(|(a, b)| (a.min(b), a.max(b)))
    }

    fn neighbours(&self) -> Vec<Vec<u32>> {
        let mut by_edge: HashMap<(u32, u32), Vec<u32>> = HashMap::new();
        for f in 0..self.faces.len() {
            for e in self.edges(f) {
                by_edge.entry(e).or_default().push(f as u32);
            }
        }
        (0..self.faces.len())
            .map(|f| {
                let shared = self.edges(f).into_iter().flat_map(|e| &by_edge[&e]);
                shared.copied().filter(|&n| n as usize != f).collect()
            })
            .collect()
    }

    fn flood(&self, start: &[usize], accept: impl Fn(usize) -> bool) -> Vec<bool> {
        let neighbours = self.neighbours();
        let mut out = vec![false; self.faces.len()];
        let mut stack = start.to_vec();
        while let Some(f) = stack.pop() {
            if !std::mem::replace(&mut out[f], true) {
                stack.extend(neighbours[f].iter().map(|&n| n as usize).filter(|&n| !out[n] && accept(n)));
            }
        }
        out
    }

    /// The panel around a triangle: everything connected that faces about the same way.
    pub fn surface(&self, face: usize, max_angle_deg: f32) -> Vec<bool> {
        let normal = self.cross(face).normalize_or_zero();
        let limit = max_angle_deg.to_radians().cos();
        self.flood(&[face], |f| self.cross(f).normalize_or_zero().dot(normal) >= limit)
    }

    /// Everything that hangs together with the selection.
    pub fn connected(&self, selected: &[bool]) -> Vec<bool> {
        let start: Vec<usize> = (0..self.faces.len()).filter(|&f| selected[f]).collect();
        self.flood(&start, |_| true)
    }

    pub fn grow(&self, selected: &[bool]) -> Vec<bool> {
        let spots: HashSet<u32> = (0..self.faces.len())
            .filter(|&f| selected[f])
            .flat_map(|f| self.faces[f].v.map(|i| self.spot[i as usize]))
            .collect();
        self.faces
            .iter()
            .map(|f| f.v.iter().any(|&i| spots.contains(&self.spot[i as usize])))
            .collect()
    }

    pub fn shrink(&self, selected: &[bool]) -> Vec<bool> {
        let rest: Vec<bool> = selected.iter().map(|s| !s).collect();
        self.grow(&rest).into_iter().map(|s| !s).collect()
    }

    /// The selection together with its mirror image on the other side of the model. The halves
    /// are often triangulated differently, so this goes by the surface and not by triangles.
    pub fn with_mirror(&self, selected: &[bool]) -> Vec<bool> {
        struct Mirrored {
            corners: [Vec3; 3],
            normal: Vec3,
            min: Vec3,
            max: Vec3,
        }
        let images: Vec<Mirrored> = (0..self.faces.len())
            .filter(|&f| selected[f])
            .map(|f| {
                let corners = self.corners(f).map(mirror);
                Mirrored {
                    corners,
                    normal: mirror(self.cross(f).normalize_or_zero()),
                    min: corners[0].min(corners[1]).min(corners[2]) - MIRROR_SPOT,
                    max: corners[0].max(corners[1]).max(corners[2]) + MIRROR_SPOT,
                }
            })
            .collect();
        let min = images.iter().map(|i| i.min).fold(Vec3::INFINITY, Vec3::min);
        let max = images.iter().map(|i| i.max).fold(Vec3::NEG_INFINITY, Vec3::max);
        let within = |p: Vec3, min: Vec3, max: Vec3| p.cmpge(min).all() && p.cmple(max).all();
        (0..self.faces.len())
            .into_par_iter()
            .map(|f| {
                if selected[f] {
                    return true;
                }
                let p = self.center(f);
                if !within(p, min, max) {
                    return false;
                }
                let normal = self.cross(f).normalize_or_zero();
                images.iter().any(|i| {
                    within(p, i.min, i.max) && normal.dot(i.normal) > 0.5 && {
                        let [a, b, c] = i.corners;
                        let side = |a: Vec3, b: Vec3| (b - a).cross(p - a).dot(i.normal);
                        let sides = [side(a, b), side(b, c), side(c, a)];
                        (p - a).dot(i.normal).abs() < MIRROR_SPOT
                            && (sides.iter().all(|s| *s >= 0.0) || sides.iter().all(|s| *s <= 0.0))
                    }
                })
            })
            .collect()
    }
    /// `falloff` is the distance in metres over which the surroundings follow along.
    pub fn influence(&self, selected: &[bool], falloff: f32, symmetric: bool) -> Option<Influence> {
        let mut points = Vec::new();
        let mut seen = HashSet::new();
        let mut own = vec![false; self.positions.len()];
        for f in (0..self.faces.len()).filter(|&f| selected[f]) {
            for i in self.faces[f].v {
                own[i as usize] = true;
                if seen.insert(self.spot[i as usize]) {
                    points.push(self.positions[i as usize]);
                }
            }
        }
        if points.is_empty() {
            return None;
        }
        let side = symmetric.then(|| {
            let x: f32 = points.iter().map(|p| p.x).sum();
            if x < 0.0 { -1.0 } else { 1.0 }
        });
        let fold = |p: Vec3| match side {
            Some(s) => Vec3::new(p.x.abs() * s, p.y, p.z),
            None => p,
        };
        points.iter_mut().for_each(|p| *p = fold(*p));
        let min = points.iter().copied().reduce(Vec3::min)?;
        let max = points.iter().copied().reduce(Vec3::max)?;
        let same = if symmetric { MIRROR_SPOT } else { SAME_SPOT };
        let reach = same.max(falloff);
        let weights = (0..self.positions.len())
            .into_par_iter()
            .map(|i| {
                if !self.used[i] {
                    return 0.0;
                }
                if own[i] {
                    return 1.0;
                }
                let p = fold(self.positions[i]);
                if p.cmplt(min - reach).any() || p.cmpgt(max + reach).any() {
                    return 0.0;
                }
                let nearest = points.iter().map(|q| q.distance_squared(p)).fold(f32::MAX, f32::min);
                let d = nearest.sqrt();
                if d <= same {
                    1.0
                } else if d < falloff {
                    let t = 1.0 - d / falloff;
                    t * t * (3.0 - 2.0 * t)
                } else {
                    0.0
                }
            })
            .collect();
        Some(Influence { weights, side, pivot: (min + max) * 0.5 })
    }

    /// Area-weighted direction of the triangles around each vertex, shared by the vertices of a
    /// spot that were shaded alike.
    fn shading_directions(&self, positions: &[Vec3], groups: &[Vec<u32>]) -> Vec<Vec3> {
        let mut own = vec![Vec3::ZERO; positions.len()];
        for f in &self.faces {
            let [a, b, c] = f.v.map(|i| positions[i as usize]);
            let n = (b - a).cross(c - a);
            f.v.iter().for_each(|&i| own[i as usize] += n);
        }
        let mut out = own.clone();
        for group in groups.iter().filter(|g| g.len() > 1) {
            for &i in group {
                let n = self.normals[i as usize];
                out[i as usize] = group
                    .iter()
                    .filter(|&&j| self.normals[j as usize].dot(n) > 0.995)
                    .map(|&j| own[j as usize])
                    .sum();
            }
        }
        out
    }
}

/// The arrays inside a geometry struct.
struct Arrays {
    /// Flags to morph count, and the surface values old versions have after them
    head: Vec<u8>,
    prelit: Vec<[u8; 4]>,
    uv_sets: Vec<Vec<[f32; 2]>>,
    faces: Vec<Face>,
    sphere: Vec<u8>,
    positions: Vec<Vec3>,
    normals: Vec<Vec3>,
    rest: Vec<u8>,
}

impl Arrays {
    fn parse(data: &[u8], version: u32) -> RwResult<Self> {
        let l = layout(data, version)?;
        let flags = get_u32(data, 0)?;
        if l.morphs != 1 {
            return Err(unexpected());
        }
        let mut at = if version < 0x34000 { 28 } else { 16 };
        let head = data[..at].to_vec();
        let mut prelit = Vec::new();
        if flags & GEOM_PRELIT != 0 {
            for _ in 0..l.vertices {
                prelit.push(get_u32(data, at)?.to_le_bytes());
                at += 4;
            }
        }
        let mut uv_sets = Vec::new();
        while at < l.triangles_at {
            let mut set = Vec::with_capacity(l.vertices);
            for _ in 0..l.vertices {
                set.push([f32::from_bits(get_u32(data, at)?), f32::from_bits(get_u32(data, at + 4)?)]);
                at += 8;
            }
            if set.is_empty() {
                break;
            }
            uv_sets.push(set);
        }
        let mut faces = Vec::with_capacity(l.triangles);
        for t in 0..l.triangles {
            let (a, b) = (get_u32(data, at + t * 8)?, get_u32(data, at + t * 8 + 4)?);
            // Stored as v2, v1, material, v3
            faces.push(Face { v: [a >> 16, a & 0xFFFF, b >> 16], material: b & 0xFFFF });
        }
        at = l.morphs_at;
        let sphere = data.get(at..at + 24).ok_or_else(unexpected)?.to_vec();
        at += 24;
        let mut read = |present: bool| -> RwResult<Vec<Vec3>> {
            let count = if present { l.vertices } else { 0 };
            let out = (0..count).map(|i| get_vec3(data, at + i * 12)).collect();
            at += count * 12;
            out
        };
        let positions = read(get_u32(&sphere, 16)? != 0)?;
        let normals = read(get_u32(&sphere, 20)? != 0)?;
        if positions.is_empty() {
            return Err(unexpected());
        }
        let rest = data[at.min(data.len())..].to_vec();
        Ok(Self { head, prelit, uv_sets, faces, sphere, positions, normals, rest })
    }

    fn to_bytes(&self) -> RwResult<Vec<u8>> {
        let mut out = self.head.clone();
        put_u32(&mut out, 4, self.faces.len() as u32)?;
        put_u32(&mut out, 8, self.positions.len() as u32)?;
        self.prelit.iter().for_each(|c| out.extend(c));
        for uv in self.uv_sets.iter().flatten() {
            uv.iter().for_each(|f| out.extend(f.to_le_bytes()));
        }
        for f in &self.faces {
            for x in [f.v[1], f.v[0], f.material, f.v[2]] {
                out.extend((x as u16).to_le_bytes());
            }
        }
        out.extend(&self.sphere);
        for v in self.positions.iter().chain(&self.normals) {
            v.to_array().iter().for_each(|f| out.extend(f.to_le_bytes()));
        }
        out.extend(&self.rest);
        Ok(out)
    }

    fn add_midpoint(&mut self, a: usize, b: usize) {
        if !self.prelit.is_empty() {
            self.prelit.push(mix_color(self.prelit[a], self.prelit[b]));
        }
        for set in &mut self.uv_sets {
            let ([au, av], [bu, bv]) = (set[a], set[b]);
            set.push([(au + bu) * 0.5, (av + bv) * 0.5]);
        }
        self.positions.push((self.positions[a] + self.positions[b]) * 0.5);
        if !self.normals.is_empty() {
            self.normals.push((self.normals[a] + self.normals[b]).normalize_or_zero());
        }
    }
}

fn mix_color(a: [u8; 4], b: [u8; 4]) -> [u8; 4] {
    std::array::from_fn(|i| ((a[i] as u16 + b[i] as u16) / 2) as u8)
}

/// Triangles of a `BinMesh` section, which is what the game draws.
fn drawn_faces(data: &[u8]) -> RwResult<Vec<Face>> {
    let strip = get_u32(data, 0)? & 1 != 0;
    let mut out = Vec::new();
    let mut at = 12;
    for _ in 0..get_u32(data, 4)? {
        let count = get_u32(data, at)? as usize;
        let material = get_u32(data, at + 4)?;
        at += 8;
        if data.len() < at + count * 4 {
            return Err(unexpected());
        }
        let index = |i: usize| get_u32(data, at + i * 4);
        let step = if strip { 1 } else { 3 };
        for i in (0..count.saturating_sub(2)).step_by(step) {
            let mut v = [index(i)?, index(i + 1)?, index(i + 2)?];
            if strip && i % 2 == 1 {
                v.swap(0, 1);
            }
            out.push(Face { v, material });
        }
        at += count * 4;
    }
    out.retain(|f| !is_degenerate(f));
    Ok(out)
}

fn is_degenerate(f: &Face) -> bool {
    f.v[0] == f.v[1] || f.v[1] == f.v[2] || f.v[0] == f.v[2]
}

fn same_faces(a: &[Face], b: &[Face]) -> bool {
    let sorted = |faces: &[Face]| {
        let mut keys: Vec<_> = faces
            .iter()
            .map(|f| {
                let first = (0..3).min_by_key(|&i| f.v[i]).unwrap_or(0);
                (f.material, f.v[first], f.v[(first + 1) % 3], f.v[(first + 2) % 3])
            })
            .collect();
        keys.sort_unstable();
        keys
    };
    a.len() == b.len() && sorted(a) == sorted(b)
}

impl DffDoc {
    fn arrays(&self, geometry: usize) -> RwResult<Arrays> {
        let g = self.geometry(geometry)?;
        let head = g.child(CHUNK_STRUCT)?;
        let mut arrays = Arrays::parse(head.bytes()?, unpack_rw_version(head.lib_id))?;
        arrays.faces.retain(|f| !is_degenerate(f));
        let drawn = g
            .child(CHUNK_EXTENSION)
            .and_then(|e| e.child(CHUNK_BIN_MESH_PLG))
            .and_then(|b| b.bytes())
            .and_then(drawn_faces);
        if let Ok(drawn) = drawn {
            if !drawn.is_empty() && !same_faces(&drawn, &arrays.faces) {
                arrays.faces = drawn;
            }
        }
        let count = arrays.positions.len() as u32;
        if arrays.faces.iter().any(|f| f.v.iter().any(|&i| i >= count)) {
            return Err(unexpected());
        }
        Ok(arrays)
    }

    pub fn part_mesh(&self, part: usize) -> RwResult<PartMesh> {
        let (frame, geometry) = self.atomic(part)?;
        let world = *self.frame_matrices()?.get(frame).ok_or_else(unexpected)?;
        let to_world = world.inverse().transpose();
        let arrays = self.arrays(geometry)?;
        let mut used = vec![false; arrays.positions.len()];
        arrays.faces.iter().flat_map(|f| f.v).for_each(|i| used[i as usize] = true);
        let mut spots = HashMap::new();
        let spot = arrays
            .positions
            .iter()
            .map(|p| {
                let next = spots.len() as u32;
                *spots.entry((*p * 10_000.0).round().as_ivec3()).or_insert(next)
            })
            .collect();
        let mut mesh = PartMesh {
            positions: arrays.positions.iter().map(|p| world.transform_point3(*p)).collect(),
            normals: arrays.normals.iter().map(|n| to_world.transform_vector3(*n).normalize_or_zero()).collect(),
            faces: arrays.faces,
            spot,
            used,
        };
        if mesh.normals.is_empty() {
            let mut normals = vec![Vec3::ZERO; mesh.positions.len()];
            for f in 0..mesh.faces.len() {
                let n = mesh.cross(f);
                mesh.faces[f].v.iter().for_each(|&i| normals[i as usize] += n);
            }
            mesh.normals = normals.into_iter().map(Vec3::normalize_or_zero).collect();
        }
        Ok(mesh)
    }

    /// Moves the vertices under `influence`. `mesh` must be the current state of the part.
    /// `inflate` pushes the surface outwards, in metres.
    pub fn reshape(
        &mut self,
        part: usize,
        mesh: &PartMesh,
        influence: &Influence,
        t: &Transform,
        inflate: f32,
    ) -> RwResult<()> {
        let matrix = t.around(influence.pivot);
        if !matrix.is_finite() || !inflate.is_finite() || t.scale <= 0.0 {
            return Err(unexpected());
        }
        let count = mesh.positions.len();
        let mut groups: Vec<Vec<u32>> = Vec::new();
        for (i, &s) in mesh.spot.iter().enumerate() {
            if groups.len() <= s as usize {
                groups.resize(s as usize + 1, Vec::new());
            }
            if mesh.used[i] {
                groups[s as usize].push(i as u32);
            }
        }

        let mut positions = mesh.positions.clone();
        for group in groups.iter().filter(|g| !g.is_empty()) {
            let weight = group.iter().map(|&i| influence.weights[i as usize]).fold(0.0, f32::max);
            if weight == 0.0 {
                continue;
            }
            let sum: Vec3 = group.iter().map(|&i| mesh.normals[i as usize]).sum();
            // Two sides of a thin sheet cancel each other out
            let outwards = match sum.try_normalize() {
                Some(n) if sum.length() > 0.1 => n,
                _ => mesh.normals[group[0] as usize],
            };
            for &i in group {
                let p = mesh.positions[i as usize];
                let other_side = influence.side.is_some_and(|s| p.x * s < 0.0);
                let fold = |v: Vec3| if other_side { mirror(v) } else { v };
                let from = fold(p);
                let to = matrix.transform_point3(from) + fold(outwards) * inflate;
                let mut moved = fold(from.lerp(to, weight));
                if influence.side.is_some() && p.x.abs() < SAME_SPOT {
                    moved.x = p.x;
                }
                positions[i as usize] = moved;
            }
        }

        let (frame, _) = self.atomic(part)?;
        let world = self.frame_matrices()?[frame];
        let to_local = world.inverse();
        let normal_to_local = world.transpose();
        let before = mesh.shading_directions(&mesh.positions, &groups);
        let after = mesh.shading_directions(&positions, &groups);

        let geometry = self.own_geometry(part)?;
        let head = self.geometry_mut(geometry)?.nth_mut(CHUNK_STRUCT, 0)?;
        let version = unpack_rw_version(head.lib_id);
        let data = head.bytes_mut()?;
        let l = layout(data, version)?;
        if l.vertices != count {
            return Err(unexpected());
        }
        let positions_at = l.morphs_at + 24;
        let normals_at = positions_at + count * 12;
        let has_normals = get_u32(data, l.morphs_at + 20)? != 0;
        let center = get_vec3(data, l.morphs_at)?;
        let mut radius = f32::from_bits(get_u32(data, l.morphs_at + 12)?);
        for i in (0..count).filter(|&i| mesh.used[i]) {
            if positions[i] != mesh.positions[i] {
                let p = to_local.transform_point3(positions[i]);
                if !p.is_finite() {
                    return Err(unexpected());
                }
                put_vec3(data, positions_at + i * 12, p)?;
                radius = radius.max(p.distance(center));
            }
            if has_normals && before[i] != after[i] {
                if let (Some(a), Some(b)) = (before[i].try_normalize(), after[i].try_normalize()) {
                    let at = normals_at + i * 12;
                    let length = get_vec3(data, at)?.length();
                    let turned = Quat::from_rotation_arc(a, b) * mesh.normals[i];
                    let local = normal_to_local.transform_vector3(turned).normalize_or_zero();
                    put_vec3(data, at, local * length)?;
                }
            }
        }
        // The game skips drawing by this sphere, so it has to cover the new shape
        put_u32(data, l.morphs_at + 12, radius.to_bits())?;
        self.drop_padding();
        Ok(())
    }

    /// Writes changed triangles both where tools and where the game look for them.
    fn put_arrays(&mut self, part: usize, mut arrays: Arrays) -> RwResult<()> {
        let geometry = self.own_geometry(part)?;
        let g = self.geometry_mut(geometry)?;
        let flags = get_u32(&arrays.head, 0)?;
        put_u32(&mut arrays.head, 0, flags & !GEOM_TRISTRIP)?;
        *g.head_mut()? = arrays.to_bytes()?;
        let bin_mesh = g
            .nth_mut(CHUNK_EXTENSION, 0)
            .and_then(|e| e.nth_mut(CHUNK_BIN_MESH_PLG, 0));
        if let Ok(bin_mesh) = bin_mesh {
            let data = bin_mesh.bytes_mut()?;
            // Transparent materials rely on the order in which they are drawn
            let mut order = Vec::new();
            let mut at = 12;
            for _ in 0..get_u32(data, 4)? {
                order.push(get_u32(data, at + 4)?);
                at += 8 + get_u32(data, at)? as usize * 4;
            }
            let mut by_material: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
            for f in &arrays.faces {
                by_material.entry(f.material).or_default().extend(f.v);
            }
            let mut meshes: Vec<(u32, Vec<u32>)> = order
                .into_iter()
                .filter_map(|m| by_material.remove(&m).map(|i| (m, i)))
                .collect();
            meshes.extend(by_material);
            let mut words = vec![0, meshes.len() as u32, arrays.faces.len() as u32 * 3];
            for (material, indices) in meshes {
                words.extend([indices.len() as u32, material]);
                words.extend(indices);
            }
            *data = words.into_iter().flat_map(u32::to_le_bytes).collect();
        }
        self.drop_padding();
        Ok(())
    }

    pub fn delete_faces(&mut self, part: usize, selected: &[bool]) -> RwResult<()> {
        let mut arrays = self.arrays(self.atomic(part)?.1)?;
        let mut keep = selected.iter().map(|s| !s);
        arrays.faces.retain(|_| keep.next().unwrap_or(true));
        if arrays.faces.is_empty() {
            return Err(RwError::new(
                "Parçanın tamamı seçili. Hepsini silmek için \"Tüm parça\" bölümünü kullan.",
            ));
        }
        self.put_arrays(part, arrays)
    }

    /// Splits every selected triangle into four, for finer shaping. The triangles around them are
    /// split where they touch, so no gaps appear. Returns the selection for the new triangles.
    pub fn subdivide(&mut self, part: usize, selected: &[bool]) -> RwResult<Vec<bool>> {
        if self.part(part)?.skinned {
            return Err(RwError::new("Kemiklere bağlı parçalar sıklaştırılamaz."));
        }
        let mesh = self.part_mesh(part)?;
        let mut arrays = self.arrays(self.atomic(part)?.1)?;
        let old_count = arrays.positions.len();
        let split: HashSet<(u32, u32)> = (0..mesh.faces.len())
            .filter(|&f| selected[f])
            .flat_map(|f| mesh.edges(f))
            .collect();

        let mut middles: HashMap<(u32, u32), u32> = HashMap::new();
        let mut added: Vec<(u32, u32)> = Vec::new();
        let mut middle = |a: u32, b: u32| {
            let key = (a.min(b), a.max(b));
            *middles.entry(key).or_insert_with(|| {
                added.push(key);
                (old_count + added.len() - 1) as u32
            })
        };
        let mut faces = Vec::new();
        let mut now_selected = Vec::new();
        for (f, face) in mesh.faces.iter().enumerate() {
            let cut = mesh.edges(f).map(|e| split.contains(&e));
            // Turned so that the uncut edges come last
            let turn = match cut {
                [true, true, _] | [true, false, false] | [false, false, false] => 0,
                [false, true, _] => 1,
                [true, false, true] | [false, false, true] => 2,
            };
            let [a, b, c] = std::array::from_fn(|i| face.v[(i + turn) % 3]);
            let new: Vec<[u32; 3]> = match cut.iter().filter(|c| **c).count() {
                0 => vec![[a, b, c]],
                1 => {
                    let m = middle(a, b);
                    vec![[a, m, c], [m, b, c]]
                }
                2 => {
                    let (m, n) = (middle(a, b), middle(b, c));
                    vec![[m, b, n], [a, m, n], [a, n, c]]
                }
                _ => {
                    let (m, n, o) = (middle(a, b), middle(b, c), middle(c, a));
                    vec![[a, m, o], [m, b, n], [o, n, c], [m, n, o]]
                }
            };
            for v in new {
                faces.push(Face { v, material: face.material });
                now_selected.push(selected[f]);
            }
        }
        if old_count + added.len() > MAX_VERTICES {
            return Err(RwError::new(
                "Parça çok ayrıntılı oldu (en fazla 65535 köşe). Daha küçük bir bölge seç.",
            ));
        }
        for &(a, b) in &added {
            arrays.add_midpoint(a as usize, b as usize);
        }
        arrays.faces = faces;
        self.put_arrays(part, arrays)?;

        let geometry = self.atomic(part)?.1;
        let night = self
            .geometry_mut(geometry)?
            .nth_mut(CHUNK_EXTENSION, 0)
            .and_then(|e| e.nth_mut(CHUNK_NIGHT_VERTEX_COLORS, 0));
        if let Ok(night) = night {
            let data = night.bytes_mut()?;
            if data.len() >= 4 + old_count * 4 {
                let color = |data: &[u8], i: u32| get_u32(data, 4 + i as usize * 4).map(u32::to_le_bytes);
                let mut new = Vec::with_capacity(added.len() * 4);
                for &(a, b) in &added {
                    new.extend(mix_color(color(data, a)?, color(data, b)?));
                }
                let at = 4 + old_count * 4;
                data.splice(at..at, new);
            }
        }
        Ok(now_selected)
    }

    /// Which entry of `materials` each place in the material list stands for.
    fn material_slots(&self, geometry: usize) -> RwResult<Vec<usize>> {
        let head = self.geometry(geometry)?.child(CHUNK_MATERIAL_LIST)?.head()?;
        let mut slots: Vec<usize> = Vec::new();
        let mut next = 0;
        for i in 0..get_u32(head, 0)? as usize {
            match usize::try_from(get_u32(head, 4 + i * 4)? as i32) {
                Ok(same_as) => slots.push(*slots.get(same_as).ok_or_else(unexpected)?),
                Err(_) => {
                    slots.push(next);
                    next += 1;
                }
            }
        }
        Ok(slots)
    }

    /// Entries of `materials` that the selected triangles use.
    pub fn region_materials(&self, part: usize, mesh: &PartMesh, selected: &[bool]) -> RwResult<Vec<usize>> {
        let slots = self.material_slots(self.atomic(part)?.1)?;
        let mut out: Vec<usize> = mesh
            .faces
            .iter()
            .zip(selected)
            .filter(|(_, s)| **s)
            .filter_map(|(f, _)| slots.get(f.material as usize).copied())
            .collect();
        out.sort_unstable();
        out.dedup();
        Ok(out)
    }

    /// Makes `material` belong to the selected triangles only; the others get a copy of it.
    pub fn isolate_material(&mut self, part: usize, selected: &[bool], material: usize) -> RwResult<()> {
        let geometry = self.atomic(part)?.1;
        let slots = self.material_slots(geometry)?;
        let mut arrays = self.arrays(geometry)?;
        let new_slot = slots.len() as u32;
        let mut others = false;
        for (f, _) in arrays.faces.iter_mut().zip(selected).filter(|(_, s)| !**s) {
            if slots.get(f.material as usize) == Some(&material) {
                f.material = new_slot;
                others = true;
            }
        }
        if !others {
            return Ok(());
        }
        self.put_arrays(part, arrays)?;
        let geometry = self.atomic(part)?.1;
        let list = self.geometry_mut(geometry)?.nth_mut(CHUNK_MATERIAL_LIST, 0)?;
        let copy = list.all(CHUNK_MATERIAL).nth(material).ok_or_else(unexpected)?.clone();
        let last = list
            .children()
            .iter()
            .rposition(|c| c.kind == CHUNK_MATERIAL)
            .ok_or_else(unexpected)?;
        list.children_mut()?.insert(last + 1, copy);
        let head = list.head_mut()?;
        add_to_count(head, 1)?;
        let at = 4 + slots.len() * 4;
        head.splice(at..at, u32::MAX.to_le_bytes());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::panel_dff;
    use super::*;
    use crate::rw::dff::parse_dff;

    fn open() -> (DffDoc, PartMesh) {
        let doc = DffDoc::parse(&panel_dff()).unwrap();
        let mesh = doc.part_mesh(0).unwrap();
        (doc, mesh)
    }

    fn pick(mesh: &PartMesh, wanted: impl Fn(Vec3) -> bool) -> Vec<bool> {
        (0..mesh.faces.len()).map(|f| wanted(mesh.center(f))).collect()
    }

    fn count(s: &[bool]) -> usize {
        s.iter().filter(|s| **s).count()
    }

    /// Edges used by one triangle only. A tear would add some.
    fn open_edges(mesh: &PartMesh) -> usize {
        let mut edges: HashMap<(u32, u32), usize> = HashMap::new();
        (0..mesh.faces.len()).flat_map(|f| mesh.edges(f)).for_each(|e| *edges.entry(e).or_default() += 1);
        edges.values().filter(|n| **n == 1).count()
    }

    #[test]
    fn selection_tools() {
        let (_, mesh) = open();
        assert_eq!(mesh.faces.len(), 32 + 2);
        let flat = pick(&mesh, |c| c.z == 0.0);
        let first = flat.iter().position(|s| *s).unwrap();
        assert_eq!(mesh.surface(first, 10.0), flat, "across the seam, not up the wall");
        assert_eq!(count(&mesh.connected(&mesh.surface(first, 1.0))), 34);
        let corner = pick(&mesh, |c| c.x < -0.5 && c.y < 0.5 && c.z == 0.0);
        assert_eq!(count(&corner), 2);
        let grown = mesh.grow(&corner);
        assert!(count(&grown) > 2);
        assert_eq!(mesh.shrink(&vec![true; 34]), vec![true; 34]);
        assert_eq!(mesh.shrink(&grown), corner);
        assert_eq!(mesh.with_mirror(&corner), pick(&mesh, |c| c.x.abs() > 0.5 && c.y < 0.5 && c.z == 0.0));
    }

    #[test]
    fn moving_a_region_leaves_the_rest_and_never_tears() {
        let (doc, mesh) = open();
        let selected = pick(&mesh, |c| c.x.abs() < 0.5 && c.y > 0.5 && c.y < 1.5 && c.z == 0.0);
        let t = Transform { move_by: [0.0, 0.0, 0.5], ..Default::default() };
        let sharp = mesh.influence(&selected, 0.0, false).unwrap();
        let mut d = doc.clone();
        d.reshape(0, &mesh, &sharp, &t, 0.0).unwrap();
        let after = d.part_mesh(0).unwrap();
        for (a, b) in after.positions.iter().zip(&mesh.positions) {
            let inside = b.x.abs() < 0.6 && b.y > 0.4 && b.y < 1.6 && b.z == 0.0;
            assert!((a.z - b.z - if inside { 0.5 } else { 0.0 }).abs() < 1e-5, "{b} -> {a}");
        }
        assert_eq!(open_edges(&after), open_edges(&mesh));
        assert!(parse_dff(&d.to_bytes()).unwrap().warnings.is_empty());

        // Shading follows: next to the bump the normals lean away from it
        let i = (0..mesh.positions.len()).find(|&i| mesh.positions[i].distance(Vec3::new(-1.0, 1.0, 0.0)) < 1e-4).unwrap();
        assert!(mesh.normals[i].z > 0.99 && after.normals[i].x < -0.1, "{}", after.normals[i]);

        // With a falloff the neighbours follow part of the way
        let soft = mesh.influence(&selected, 1.0, false).unwrap();
        let mut d = doc.clone();
        d.reshape(0, &mesh, &soft, &t, 0.0).unwrap();
        let z = d.part_mesh(0).unwrap().positions[i].z;
        assert!(z > 0.05 && z < 0.45, "{z}");
        // Moving nothing changes nothing
        let mut d = doc.clone();
        d.reshape(0, &mesh, &soft, &Transform::default(), 0.0).unwrap();
        assert_eq!(d.part_mesh(0).unwrap().positions, mesh.positions);
    }

    #[test]
    fn symmetric_and_inflate() {
        let (doc, mesh) = open();
        let left = pick(&mesh, |c| c.x < -0.5 && c.y < 0.5 && c.z == 0.0);
        let both = mesh.influence(&left, 0.0, true).unwrap();
        assert!(both.pivot.x < 0.0);
        let mut d = doc.clone();
        let t = Transform { move_by: [-0.2, 0.0, 0.0], ..Default::default() };
        d.reshape(0, &mesh, &both, &t, 0.1).unwrap();
        for (a, b) in d.part_mesh(0).unwrap().positions.iter().zip(&mesh.positions) {
            if b.x.abs() > 0.4 && b.y < 0.6 && b.z == 0.0 {
                assert!((a.x - b.x - 0.2 * b.x.signum()).abs() < 0.12, "{b} -> {a}");
                assert!(a.z > 0.03, "outwards is up here: {b} -> {a}");
            }
        }
    }

    #[test]
    fn deleting_and_splitting_triangles() {
        let (doc, mesh) = open();
        let selected = pick(&mesh, |c| c.x.abs() < 0.5 && c.y > 0.5 && c.y < 1.5 && c.z == 0.0);
        let mut d = doc.clone();
        d.delete_faces(0, &selected).unwrap();
        let model = parse_dff(&d.to_bytes()).unwrap();
        assert_eq!(model.total_triangles, 34 - count(&selected));
        assert!(d.delete_faces(0, &vec![true; 34 - count(&selected)]).is_err());

        let mut d = doc.clone();
        let now = d.subdivide(0, &selected).unwrap();
        let after = d.part_mesh(0).unwrap();
        assert_eq!(count(&now), count(&selected) * 4);
        assert_eq!(now.len(), after.faces.len());
        assert_eq!(open_edges(&after), open_edges(&mesh), "no gaps next to the split triangles");
        let area = |m: &PartMesh| (0..m.faces.len()).map(|f| m.cross(f).length()).sum::<f32>();
        assert!((area(&after) - area(&mesh)).abs() < 1e-3);
        assert!((0..after.faces.len()).all(|f| after.cross(f).dot(after.normals[after.faces[f].v[0] as usize]) > 0.0));
        let model = parse_dff(&d.to_bytes()).unwrap();
        assert!(model.warnings.is_empty(), "{:?}", model.warnings);
        assert_eq!(model.total_triangles, after.faces.len());
        // Night colours grew with the vertices
        let night = d.geometry(0).unwrap().child(CHUNK_EXTENSION).unwrap().child(CHUNK_NIGHT_VERTEX_COLORS).unwrap();
        assert_eq!(night.bytes().unwrap().len(), 4 + after.positions.len() * 4);
    }

    #[test]
    fn a_region_gets_its_own_material() {
        let (mut doc, mesh) = open();
        let selected = pick(&mesh, |c| c.x < -0.5 && c.y < 0.5 && c.z == 0.0);
        let used = doc.region_materials(0, &mesh, &selected).unwrap();
        assert_eq!(used, [0]);
        let old = doc.materials(0).unwrap();
        for color in [[1, 1, 1, 255], [9, 8, 7, 255]] {
            doc.isolate_material(0, &selected, 0).unwrap();
            doc.set_color(0, 0, color).unwrap();
        }
        let new = doc.materials(0).unwrap();
        assert_eq!(new.len(), old.len() + 1, "only one copy for repeated edits");
        assert_eq!(new[0].color, [9, 8, 7, 255]);
        assert_eq!(new[old.len()], old[0]);
        let after = doc.part_mesh(0).unwrap();
        assert!(after.faces.iter().zip(&mesh.faces).all(|(a, b)| a.v == b.v), "same order");
        assert_eq!(doc.region_materials(0, &after, &selected).unwrap(), [0]);
        let model = parse_dff(&doc.to_bytes()).unwrap();
        let colored: usize = model
            .render_meshes
            .iter()
            .filter(|m| m.material.color == [9, 8, 7, 255])
            .map(|m| m.indices.len() / 3)
            .sum();
        assert_eq!(colored, 2);
        assert_eq!(model.total_triangles, 34);
    }
}
