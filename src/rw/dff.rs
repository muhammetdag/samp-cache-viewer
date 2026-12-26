use crate::rw::{
    format_rw_version, ChunkHeader, Reader, RwError, RwResult, CHUNK_ATOMIC, CHUNK_BIN_MESH_PLG, CHUNK_CLUMP,
    CHUNK_EXTENSION, CHUNK_FRAME_LIST, CHUNK_FRAME_NAME, CHUNK_GEOMETRY, CHUNK_GEOMETRY_LIST,
    CHUNK_MATERIAL, CHUNK_MATERIAL_LIST, CHUNK_STRING, CHUNK_STRUCT, CHUNK_TEXTURE,
};
use glam::{Mat4, Vec3};

pub const GEOM_FLAG_TRISTRIP: u32 = 0x01;
pub const GEOM_FLAG_POSITIONS: u32 = 0x02;
pub const GEOM_FLAG_TEXTURED: u32 = 0x04;
pub const GEOM_FLAG_PRELIT: u32 = 0x08;
pub const GEOM_FLAG_NORMALS: u32 = 0x10;
pub const GEOM_FLAG_LIGHT: u32 = 0x20;
pub const GEOM_FLAG_MODULATE_COLOR: u32 = 0x40;
pub const GEOM_FLAG_TEXTURED2: u32 = 0x80;
pub const GEOM_FLAG_NATIVE: u32 = 0x0100_0000;

#[derive(Debug, Clone)]
pub struct DffFrame {
    pub name: String,
    pub parent: i32,
    pub local_matrix: Mat4,
    pub world_matrix: Mat4,
}

#[derive(Debug, Clone)]
pub struct DffMaterial {
    pub color: [u8; 4],
    pub ambient: f32,
    pub specular: f32,
    pub diffuse: f32,
    pub texture_name: String,
    pub mask_name: String,
}

#[derive(Debug, Clone)]
pub struct DffSubmesh {
    pub material_index: usize,
    pub indices: Vec<u32>,
}

#[derive(Debug, Clone)]
pub struct DffVertex {
    pub pos: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub color: [u8; 4],
}

#[derive(Debug, Clone)]
pub struct DffGeometry {
    pub flags: u32,
    pub vertices: Vec<DffVertex>,
    pub materials: Vec<DffMaterial>,
    pub submeshes: Vec<DffSubmesh>,
    pub has_normals: bool,
    pub has_prelit: bool,
    pub has_uv: bool,
}

#[derive(Debug, Clone)]
pub struct DffModel {
    pub rw_version: u32,
    pub rw_version_str: String,
    pub frames: Vec<DffFrame>,
    pub geometries: Vec<DffGeometry>,
    pub atomic_count: usize,
    pub total_vertices: usize,
    pub total_triangles: usize,
    pub total_materials: usize,
    pub texture_names: Vec<String>,
    pub bbox_min: [f32; 3],
    pub bbox_max: [f32; 3],
    pub warnings: Vec<String>,
    /// Flattened world-space submeshes ready for rendering & OBJ export
    pub render_meshes: Vec<RenderMesh>,
}

#[derive(Debug, Clone)]
pub struct RenderMesh {
    pub vertices: Vec<DffVertex>,
    pub indices: Vec<u32>,
    pub material: DffMaterial,
    pub geometry_index: usize,
    pub frame_name: String,
}

#[derive(Debug, Clone)]
pub struct DffIndexInfo {
    pub rw_version: u32,
    pub texture_names: Vec<String>,
    pub frame_names: Vec<String>,
    pub geometry_count: usize,
    pub triangle_count: usize,
    pub vertex_count: usize,
}

#[inline]
fn z_up_to_y_up(v: [f32; 3]) -> [f32; 3] {
    [v[0], v[2], -v[1]]
}

#[inline]
fn z_up_to_y_up_vec(v: Vec3) -> Vec3 {
    Vec3::new(v.x, v.z, -v.y)
}

/// "Locked" models claim an oversized clump struct (normally 4 or 12 bytes) that hides
/// everything after it. Without this they would show up as an empty model.
fn check_not_locked(data: &[u8], clump: &ChunkHeader, geometry_count: usize) -> RwResult<()> {
    let mut r = Reader::new(data);
    r.seek(clump.data_offset);
    match r.read_chunk_header() {
        Ok(h) if geometry_count == 0 && h.chunk_type == CHUNK_STRUCT && h.size > 12 => Err(
            RwError::new("Model kilitlenmiş ya da bozuk: içindeki geometri okunamıyor."),
        ),
        _ => Ok(()),
    }
}

/// Fast metadata-only scan: extracts RW version, texture names, and rough counts without building render meshes.
pub fn read_dff_index_info(data: &[u8]) -> RwResult<DffIndexInfo> {
    let mut r = Reader::new(data);
    let clump_hdr = r.read_chunk_header()?;
    if clump_hdr.chunk_type != CHUNK_CLUMP {
        return Err(RwError::new(format!(
            "Not a DFF Clump (got chunk 0x{:X})",
            clump_hdr.chunk_type
        )));
    }
    let clump_end = clump_hdr.end_offset().min(data.len());
    let mut texture_names = Vec::new();
    let mut frame_names = Vec::new();
    let mut geometry_count = 0usize;
    let mut triangle_count = 0usize;
    let mut vertex_count = 0usize;

    while r.pos + 12 <= clump_end {
        let Ok(hdr) = r.read_chunk_header() else {
            break;
        };
        let end = hdr.end_offset().min(clump_end);
        if hdr.chunk_type == CHUNK_FRAME_LIST {
            let mut fr = Reader::new(&data[hdr.data_offset..end]);
            while fr.pos + 12 <= end - hdr.data_offset {
                let Ok(fh) = fr.read_chunk_header() else {
                    break;
                };
                let f_end = fh.end_offset().min(end - hdr.data_offset);
                if fh.chunk_type == CHUNK_EXTENSION {
                    if let Some(name) =
                        find_frame_name(&data[hdr.data_offset + fh.data_offset..hdr.data_offset + f_end])
                    {
                        if !name.is_empty() {
                            frame_names.push(name);
                        }
                    }
                }
                fr.seek(f_end);
            }
        } else if hdr.chunk_type == CHUNK_GEOMETRY_LIST {
            let mut gr = Reader::new(&data[hdr.data_offset..end]);
            while gr.pos + 12 <= end - hdr.data_offset {
                let Ok(gh) = gr.read_chunk_header() else {
                    break;
                };
                let g_end = gh.end_offset().min(end - hdr.data_offset);
                if gh.chunk_type == CHUNK_GEOMETRY {
                    geometry_count += 1;
                    let gslice = &data[hdr.data_offset + gh.data_offset..hdr.data_offset + g_end];
                    scan_geometry_meta(
                        gslice,
                        &mut vertex_count,
                        &mut triangle_count,
                        &mut texture_names,
                    );
                }
                gr.seek(g_end);
            }
        }
        r.seek(end);
    }

    check_not_locked(data, &clump_hdr, geometry_count)?;

    texture_names.sort_by_key(|a| a.to_ascii_lowercase());
    texture_names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    frame_names.sort_by_key(|a| a.to_ascii_lowercase());
    frame_names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));

    Ok(DffIndexInfo {
        rw_version: clump_hdr.version,
        texture_names,
        frame_names,
        geometry_count,
        triangle_count,
        vertex_count,
    })
}

fn scan_geometry_meta(
    data: &[u8],
    verts: &mut usize,
    tris: &mut usize,
    tex_names: &mut Vec<String>,
) {
    let mut r = Reader::new(data);
    while r.pos + 12 <= data.len() {
        let Ok(hdr) = r.read_chunk_header() else {
            break;
        };
        let end = hdr.end_offset().min(data.len());
        if hdr.chunk_type == CHUNK_STRUCT && hdr.size >= 16 {
            let mut sr = Reader::new(&data[hdr.data_offset..end]);
            let _flags = sr.read_u32().unwrap_or(0);
            *tris += sr.read_u32().unwrap_or(0) as usize;
            *verts += sr.read_u32().unwrap_or(0) as usize;
        } else if hdr.chunk_type == CHUNK_MATERIAL_LIST {
            if let Ok(mats) = parse_material_list(&data[hdr.data_offset..end]) {
                for m in mats {
                    if !m.texture_name.is_empty() {
                        tex_names.push(m.texture_name);
                    }
                }
            }
        }
        r.seek(end);
    }
}

pub fn parse_dff(data: &[u8]) -> RwResult<DffModel> {
    let mut r = Reader::new(data);
    let clump_hdr = r.read_chunk_header()?;
    if clump_hdr.chunk_type != CHUNK_CLUMP {
        return Err(RwError::new(format!(
            "Not a DFF Clump (got chunk 0x{:X})",
            clump_hdr.chunk_type
        )));
    }
    let clump_end = clump_hdr.end_offset().min(data.len());
    let mut frames: Vec<DffFrame> = Vec::new();
    let mut geometries: Vec<DffGeometry> = Vec::new();
    let mut atomics: Vec<(usize, usize)> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();

    while r.pos + 12 <= clump_end {
        let Ok(hdr) = r.read_chunk_header() else {
            warnings.push("Truncated chunk in Clump".to_string());
            break;
        };
        let end = hdr.end_offset().min(clump_end);
        if end < hdr.data_offset {
            break;
        }
        let slice = &data[hdr.data_offset..end];
        match hdr.chunk_type {
            CHUNK_FRAME_LIST => match parse_frame_list(slice) {
                Ok(f) => frames = f,
                Err(e) => warnings.push(format!("FrameList warning: {}", e)),
            },
            CHUNK_GEOMETRY_LIST => match parse_geometry_list(slice, &mut warnings) {
                Ok(g) => geometries = g,
                Err(e) => warnings.push(format!("GeometryList error: {}", e)),
            },
            CHUNK_ATOMIC => {
                if let Ok((fi, gi)) = parse_atomic(slice) {
                    atomics.push((fi, gi));
                }
            }
            _ => {}
        }
        r.seek(end);
    }

    check_not_locked(data, &clump_hdr, geometries.len())?;

    // Compute world matrices for frames
    compute_world_matrices(&mut frames);

    // Build flattened world-space render meshes
    let mut render_meshes = Vec::new();
    let mut bbox_min = Vec3::splat(f32::INFINITY);
    let mut bbox_max = Vec3::splat(f32::NEG_INFINITY);
    let mut total_vertices = 0usize;
    let mut total_triangles = 0usize;
    let mut total_materials = 0usize;
    let mut texture_names = Vec::new();

    let pairs: Vec<(Option<usize>, usize)> = if !atomics.is_empty() {
        atomics.into_iter().map(|(f, g)| (Some(f), g)).collect()
    } else {
        (0..geometries.len()).map(|g| (None, g)).collect()
    };

    for (frame_idx_opt, geom_idx) in pairs {
        let Some(geom) = geometries.get(geom_idx) else {
            warnings.push(format!("Atomic references missing geometry #{}", geom_idx));
            continue;
        };
        let (world_mat, frame_name) = if let Some(fi) = frame_idx_opt {
            if let Some(frame) = frames.get(fi) {
                (frame.world_matrix, frame.name.clone())
            } else {
                (Mat4::IDENTITY, format!("geom_{}", geom_idx))
            }
        } else {
            (Mat4::IDENTITY, format!("geom_{}", geom_idx))
        };

        let normal_mat = world_mat.inverse().transpose();

        // Transform vertices to world space (then Z-up -> Y-up)
        let transformed_verts: Vec<DffVertex> = geom
            .vertices
            .iter()
            .map(|v| {
                let p_local = Vec3::from_array(v.pos);
                let p_world = world_mat.transform_point3(p_local);
                let p_yup = z_up_to_y_up_vec(p_world);

                let n_local = Vec3::from_array(v.normal);
                let n_world = normal_mat.transform_vector3(n_local).normalize_or_zero();
                let n_yup = z_up_to_y_up_vec(n_world);

                DffVertex {
                    pos: p_yup.to_array(),
                    normal: n_yup.to_array(),
                    uv: v.uv,
                    color: v.color,
                }
            })
            .collect();

        total_vertices += transformed_verts.len();
        total_materials += geom.materials.len();

        for mat in &geom.materials {
            if !mat.texture_name.is_empty() {
                texture_names.push(mat.texture_name.clone());
            }
        }

        let default_mat = DffMaterial {
            color: [200, 205, 215, 255],
            ambient: 0.5,
            specular: 0.2,
            diffuse: 0.9,
            texture_name: String::new(),
            mask_name: String::new(),
        };

        for sm in &geom.submeshes {
            if sm.indices.len() < 3 {
                continue;
            }
            let mat = geom
                .materials
                .get(sm.material_index)
                .cloned()
                .unwrap_or_else(|| default_mat.clone());
            total_triangles += sm.indices.len() / 3;

            // Compact vertices per submesh so GPU upload & OBJ export stay clean and fast
            let mut remap = std::collections::HashMap::<u32, u32>::with_capacity(sm.indices.len());
            let mut sm_verts = Vec::new();
            let mut sm_indices = Vec::with_capacity(sm.indices.len());
            let vert_len = transformed_verts.len();

            for &orig_idx in &sm.indices {
                if (orig_idx as usize) >= vert_len {
                    continue;
                }
                let new_idx = *remap.entry(orig_idx).or_insert_with(|| {
                    let idx = sm_verts.len() as u32;
                    let vert = transformed_verts[orig_idx as usize].clone();
                    // Only drawn vertices count: some models carry garbage in unused ones.
                    let pos = Vec3::from_array(vert.pos);
                    if pos.is_finite() {
                        bbox_min = bbox_min.min(pos);
                        bbox_max = bbox_max.max(pos);
                    }
                    sm_verts.push(vert);
                    idx
                });
                sm_indices.push(new_idx);
            }

            // Recompute flat normals if geometry had no normals
            if !geom.has_normals && sm_indices.len() >= 3 {
                compute_smooth_normals(&mut sm_verts, &sm_indices);
            }

            // Keep exact tri count divisible by 3
            let tri_end = sm_indices.len() - (sm_indices.len() % 3);
            sm_indices.truncate(tri_end);

            if !sm_indices.is_empty() {
                render_meshes.push(RenderMesh {
                    vertices: sm_verts,
                    indices: sm_indices,
                    material: mat,
                    geometry_index: geom_idx,
                    frame_name: frame_name.clone(),
                });
            }
        }
    }

    texture_names.sort_by_key(|a| a.to_ascii_lowercase());
    texture_names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));

    if !bbox_min.is_finite() || !bbox_max.is_finite() {
        bbox_min = Vec3::new(-1.0, -1.0, -1.0);
        bbox_max = Vec3::new(1.0, 1.0, 1.0);
    }

    // Store raw z_up_to_y_up conversion note is not needed since bbox is already Y-up.
    let _ = z_up_to_y_up([0.0, 0.0, 0.0]);

    Ok(DffModel {
        rw_version: clump_hdr.version,
        rw_version_str: format_rw_version(clump_hdr.version),
        frames,
        geometries,
        atomic_count: render_meshes.len(),
        total_vertices,
        total_triangles,
        total_materials,
        texture_names,
        bbox_min: bbox_min.to_array(),
        bbox_max: bbox_max.to_array(),
        warnings,
        render_meshes,
    })
}

fn compute_smooth_normals(verts: &mut [DffVertex], indices: &[u32]) {
    let mut accum = vec![Vec3::ZERO; verts.len()];
    for tri in indices.chunks_exact(3) {
        let i0 = tri[0] as usize;
        let i1 = tri[1] as usize;
        let i2 = tri[2] as usize;
        let p0 = Vec3::from_array(verts[i0].pos);
        let p1 = Vec3::from_array(verts[i1].pos);
        let p2 = Vec3::from_array(verts[i2].pos);
        let n = (p1 - p0).cross(p2 - p0);
        accum[i0] += n;
        accum[i1] += n;
        accum[i2] += n;
    }
    for (v, n) in verts.iter_mut().zip(accum.into_iter()) {
        let nn = n.normalize_or_zero();
        v.normal = if nn.length_squared() > 0.0 {
            nn.to_array()
        } else {
            [0.0, 1.0, 0.0]
        };
    }
}

fn compute_world_matrices(frames: &mut [DffFrame]) {
    let count = frames.len();
    let mut computed = vec![false; count];
    let locals: Vec<Mat4> = frames.iter().map(|f| f.local_matrix).collect();
    let parents: Vec<i32> = frames.iter().map(|f| f.parent).collect();

    fn resolve(
        idx: usize,
        locals: &[Mat4],
        parents: &[i32],
        computed: &mut [bool],
        worlds: &mut [Mat4],
        depth: usize,
    ) -> Mat4 {
        if computed[idx] || depth > 64 {
            return worlds[idx];
        }
        computed[idx] = true;
        let p = parents[idx];
        let m = if p >= 0 && (p as usize) < locals.len() && (p as usize) != idx {
            let pm = resolve(p as usize, locals, parents, computed, worlds, depth + 1);
            pm * locals[idx]
        } else {
            locals[idx]
        };
        worlds[idx] = m;
        m
    }

    let mut worlds = vec![Mat4::IDENTITY; count];
    for i in 0..count {
        resolve(i, &locals, &parents, &mut computed, &mut worlds, 0);
    }
    for (f, w) in frames.iter_mut().zip(worlds.into_iter()) {
        f.world_matrix = w;
    }
}

fn parse_frame_list(data: &[u8]) -> RwResult<Vec<DffFrame>> {
    let mut r = Reader::new(data);
    let mut frames = Vec::new();
    let mut ext_idx = 0usize;

    while r.pos + 12 <= data.len() {
        let hdr = r.read_chunk_header()?;
        let end = hdr.end_offset().min(data.len());
        match hdr.chunk_type {
            CHUNK_STRUCT => {
                let mut sr = Reader::new(&data[hdr.data_offset..end]);
                let count = sr.read_u32()? as usize;
                for i in 0..count {
                    if sr.remaining() < 56 {
                        break;
                    }
                    let right = sr.read_vec3()?;
                    let up = sr.read_vec3()?;
                    let at = sr.read_vec3()?;
                    let pos = sr.read_vec3()?;
                    let parent = sr.read_i32()?;
                    let _flags = sr.read_u32()?;
                    let local_matrix = Mat4::from_cols_array(&[
                        right[0], right[1], right[2], 0.0,
                        up[0], up[1], up[2], 0.0,
                        at[0], at[1], at[2], 0.0,
                        pos[0], pos[1], pos[2], 1.0,
                    ]);
                    frames.push(DffFrame {
                        name: format!("frame_{}", i),
                        parent,
                        local_matrix,
                        world_matrix: local_matrix,
                    });
                }
            }
            CHUNK_EXTENSION => {
                if let Some(name) = find_frame_name(&data[hdr.data_offset..end]) {
                    if let Some(f) = frames.get_mut(ext_idx) {
                        if !name.is_empty() {
                            f.name = name;
                        }
                    }
                }
                ext_idx += 1;
            }
            _ => {}
        }
        r.seek(end);
    }

    Ok(frames)
}

fn find_frame_name(data: &[u8]) -> Option<String> {
    let mut r = Reader::new(data);
    while r.pos + 12 <= data.len() {
        let hdr = r.read_chunk_header().ok()?;
        let end = hdr.end_offset().min(data.len());
        if hdr.chunk_type == CHUNK_FRAME_NAME {
            return Some(Reader::read_cstr_all(&data[hdr.data_offset..end]));
        }
        r.seek(end);
    }
    None
}

fn parse_atomic(data: &[u8]) -> RwResult<(usize, usize)> {
    let mut r = Reader::new(data);
    while r.pos + 12 <= data.len() {
        let hdr = r.read_chunk_header()?;
        let end = hdr.end_offset().min(data.len());
        if hdr.chunk_type == CHUNK_STRUCT && hdr.size >= 8 {
            let mut sr = Reader::new(&data[hdr.data_offset..end]);
            let frame_idx = sr.read_u32()? as usize;
            let geom_idx = sr.read_u32()? as usize;
            return Ok((frame_idx, geom_idx));
        }
        r.seek(end);
    }
    Err(RwError::new("Atomic missing struct"))
}

fn parse_geometry_list(data: &[u8], warnings: &mut Vec<String>) -> RwResult<Vec<DffGeometry>> {
    let mut r = Reader::new(data);
    let mut geoms = Vec::new();
    while r.pos + 12 <= data.len() {
        let hdr = r.read_chunk_header()?;
        let end = hdr.end_offset().min(data.len());
        if hdr.chunk_type == CHUNK_GEOMETRY {
            match parse_geometry(&data[hdr.data_offset..end], hdr.version) {
                Ok(g) => geoms.push(g),
                Err(e) => warnings.push(format!("Skipped geometry #{}: {}", geoms.len(), e)),
            }
        }
        r.seek(end);
    }
    Ok(geoms)
}

fn parse_geometry(data: &[u8], rw_version: u32) -> RwResult<DffGeometry> {
    let mut r = Reader::new(data);
    let mut flags = 0u32;
    let mut vertices: Vec<DffVertex> = Vec::new();
    let mut materials: Vec<DffMaterial> = Vec::new();
    let mut fallback_submeshes: Vec<DffSubmesh> = Vec::new();
    let mut bin_mesh_submeshes: Option<Vec<DffSubmesh>> = None;
    let mut has_normals = false;
    let mut has_prelit = false;
    let mut has_uv = false;

    while r.pos + 12 <= data.len() {
        let hdr = r.read_chunk_header()?;
        let end = hdr.end_offset().min(data.len());
        let slice = &data[hdr.data_offset..end];

        match hdr.chunk_type {
            CHUNK_STRUCT => {
                let mut sr = Reader::new(slice);
                flags = sr.read_u32()?;
                let num_tris = sr.read_u32()? as usize;
                let num_verts = sr.read_u32()? as usize;
                let _num_morphs = sr.read_u32()?;

                if rw_version < 0x34000 && sr.remaining() >= 12 {
                    let _ambient = sr.read_f32()?;
                    let _specular = sr.read_f32()?;
                    let _diffuse = sr.read_f32()?;
                }

                if (flags & GEOM_FLAG_NATIVE) != 0 {
                    return Err(RwError::new("Native platform geometry is not supported"));
                }

                vertices = vec![
                    DffVertex {
                        pos: [0.0, 0.0, 0.0],
                        normal: [0.0, 0.0, 1.0],
                        uv: [0.0, 0.0],
                        color: [255, 255, 255, 255],
                    };
                    num_verts
                ];

                if (flags & GEOM_FLAG_PRELIT) != 0 {
                    has_prelit = true;
                    for v in &mut vertices {
                        if sr.remaining() < 4 {
                            break;
                        }
                        v.color = [
                            sr.read_u8()?,
                            sr.read_u8()?,
                            sr.read_u8()?,
                            sr.read_u8()?,
                        ];
                    }
                }

                let mut num_uv_sets = ((flags >> 16) & 0xFF) as usize;
                if num_uv_sets == 0 {
                    if (flags & GEOM_FLAG_TEXTURED2) != 0 {
                        num_uv_sets = 2;
                    } else if (flags & GEOM_FLAG_TEXTURED) != 0 {
                        num_uv_sets = 1;
                    }
                }

                if num_uv_sets > 0 {
                    has_uv = true;
                    for set_idx in 0..num_uv_sets {
                        for v in &mut vertices {
                            if sr.remaining() < 8 {
                                break;
                            }
                            let u = sr.read_f32()?;
                            let vv = sr.read_f32()?;
                            if set_idx == 0 {
                                v.uv = [u, vv];
                            }
                        }
                    }
                }

                // Read geometry triangles (RW order: v2, v1, mat_id, v3)
                let mut by_mat: std::collections::BTreeMap<usize, Vec<u32>> =
                    std::collections::BTreeMap::new();
                for _ in 0..num_tris {
                    if sr.remaining() < 8 {
                        break;
                    }
                    let v2 = sr.read_u16()? as u32;
                    let v1 = sr.read_u16()? as u32;
                    let mat_id = sr.read_u16()? as usize;
                    let v3 = sr.read_u16()? as u32;
                    let entry = by_mat.entry(mat_id).or_default();
                    entry.push(v1);
                    entry.push(v2);
                    entry.push(v3);
                }
                fallback_submeshes = by_mat
                    .into_iter()
                    .map(|(material_index, indices)| DffSubmesh {
                        material_index,
                        indices,
                    })
                    .collect();

                // Morph target 0
                if sr.remaining() >= 24 {
                    let _sx = sr.read_f32()?;
                    let _sy = sr.read_f32()?;
                    let _sz = sr.read_f32()?;
                    let _sr = sr.read_f32()?;
                    let has_verts = sr.read_u32()? != 0;
                    let has_norms = sr.read_u32()? != 0;

                    if has_verts {
                        for v in &mut vertices {
                            if sr.remaining() < 12 {
                                break;
                            }
                            v.pos = sr.read_vec3()?;
                        }
                    }
                    if has_norms {
                        has_normals = true;
                        for v in &mut vertices {
                            if sr.remaining() < 12 {
                                break;
                            }
                            v.normal = sr.read_vec3()?;
                        }
                    }
                }
            }
            CHUNK_MATERIAL_LIST => {
                materials = parse_material_list(slice).unwrap_or_default();
            }
            CHUNK_EXTENSION => {
                if let Some(bm) = find_bin_mesh_plg(slice) {
                    bin_mesh_submeshes = Some(bm);
                }
            }
            _ => {}
        }

        r.seek(end);
    }

    let submeshes = match bin_mesh_submeshes {
        Some(bm) if !bm.is_empty() => bm,
        _ => fallback_submeshes,
    };

    Ok(DffGeometry {
        flags,
        vertices,
        materials,
        submeshes,
        has_normals,
        has_prelit,
        has_uv,
    })
}

fn find_bin_mesh_plg(data: &[u8]) -> Option<Vec<DffSubmesh>> {
    let mut r = Reader::new(data);
    while r.pos + 12 <= data.len() {
        let hdr = r.read_chunk_header().ok()?;
        let end = hdr.end_offset().min(data.len());
        if hdr.chunk_type == CHUNK_BIN_MESH_PLG {
            let mut br = Reader::new(&data[hdr.data_offset..end]);
            let mesh_flags = br.read_u32().ok()?;
            let num_meshes = br.read_u32().ok()? as usize;
            let _total_indices = br.read_u32().ok()?;
            let is_tristrip = (mesh_flags & 1) != 0;

            let mut submeshes = Vec::with_capacity(num_meshes);
            for _ in 0..num_meshes {
                if br.remaining() < 8 {
                    break;
                }
                let idx_count = br.read_u32().ok()? as usize;
                let mat_idx = br.read_u32().ok()? as usize;
                let mut raw = Vec::with_capacity(idx_count.min(br.remaining() / 4));
                for _ in 0..idx_count {
                    if br.remaining() < 4 {
                        break;
                    }
                    raw.push(br.read_u32().ok()?);
                }
                let indices = if is_tristrip {
                    tristrip_to_trilist(&raw)
                } else {
                    raw
                };
                if indices.len() >= 3 {
                    submeshes.push(DffSubmesh {
                        material_index: mat_idx,
                        indices,
                    });
                }
            }
            return Some(submeshes);
        }
        r.seek(end);
    }
    None
}

fn tristrip_to_trilist(strip: &[u32]) -> Vec<u32> {
    if strip.len() < 3 {
        return Vec::new();
    }
    let mut out = Vec::with_capacity((strip.len() - 2) * 3);
    for i in 0..strip.len() - 2 {
        let a = strip[i];
        let b = strip[i + 1];
        let c = strip[i + 2];
        // Skip degenerate triangles
        if a == b || b == c || a == c {
            continue;
        }
        if i % 2 == 0 {
            out.push(a);
            out.push(b);
            out.push(c);
        } else {
            out.push(b);
            out.push(a);
            out.push(c);
        }
    }
    out
}

fn parse_material_list(data: &[u8]) -> RwResult<Vec<DffMaterial>> {
    let mut r = Reader::new(data);
    let mut indices: Vec<i32> = Vec::new();
    let mut parsed_mats: Vec<DffMaterial> = Vec::new();

    while r.pos + 12 <= data.len() {
        let hdr = r.read_chunk_header()?;
        let end = hdr.end_offset().min(data.len());
        match hdr.chunk_type {
            CHUNK_STRUCT => {
                let mut sr = Reader::new(&data[hdr.data_offset..end]);
                let count = sr.read_u32()? as usize;
                indices.reserve(count);
                for _ in 0..count {
                    if sr.remaining() < 4 {
                        break;
                    }
                    indices.push(sr.read_i32()?);
                }
            }
            CHUNK_MATERIAL => {
                if let Ok(mat) = parse_material(&data[hdr.data_offset..end]) {
                    parsed_mats.push(mat);
                } else {
                    parsed_mats.push(DffMaterial {
                        color: [200, 200, 200, 255],
                        ambient: 0.5,
                        specular: 0.2,
                        diffuse: 1.0,
                        texture_name: String::new(),
                        mask_name: String::new(),
                    });
                }
            }
            _ => {}
        }
        r.seek(end);
    }

    if indices.is_empty() {
        return Ok(parsed_mats);
    }

    let mut out = Vec::with_capacity(indices.len());
    let mut mat_cursor = 0usize;
    for ref_idx in indices {
        if ref_idx < 0 {
            if let Some(m) = parsed_mats.get(mat_cursor) {
                out.push(m.clone());
            }
            mat_cursor += 1;
        } else if let Some(m) = out.get(ref_idx as usize) {
            out.push(m.clone());
        } else if let Some(m) = parsed_mats.get(ref_idx as usize) {
            out.push(m.clone());
        }
    }
    Ok(out)
}

fn parse_material(data: &[u8]) -> RwResult<DffMaterial> {
    let mut r = Reader::new(data);
    let mut mat = DffMaterial {
        color: [255, 255, 255, 255],
        ambient: 0.5,
        specular: 0.1,
        diffuse: 1.0,
        texture_name: String::new(),
        mask_name: String::new(),
    };

    while r.pos + 12 <= data.len() {
        let hdr = r.read_chunk_header()?;
        let end = hdr.end_offset().min(data.len());
        match hdr.chunk_type {
            CHUNK_STRUCT => {
                let mut sr = Reader::new(&data[hdr.data_offset..end]);
                if sr.remaining() >= 16 {
                    let _flags = sr.read_u32()?;
                    mat.color = [
                        sr.read_u8()?,
                        sr.read_u8()?,
                        sr.read_u8()?,
                        sr.read_u8()?,
                    ];
                    let _unused = sr.read_u32()?;
                    let _is_textured = sr.read_u32()?;
                    if sr.remaining() >= 12 {
                        mat.ambient = sr.read_f32()?;
                        mat.specular = sr.read_f32()?;
                        mat.diffuse = sr.read_f32()?;
                    }
                }
            }
            CHUNK_TEXTURE => {
                let (name, mask) = parse_texture_chunk(&data[hdr.data_offset..end]);
                if !name.is_empty() {
                    mat.texture_name = name;
                }
                if !mask.is_empty() {
                    mat.mask_name = mask;
                }
            }
            _ => {}
        }
        r.seek(end);
    }

    Ok(mat)
}

fn parse_texture_chunk(data: &[u8]) -> (String, String) {
    let mut r = Reader::new(data);
    let mut strings = Vec::new();
    while r.pos + 12 <= data.len() {
        let Ok(hdr) = r.read_chunk_header() else {
            break;
        };
        let end = hdr.end_offset().min(data.len());
        if hdr.chunk_type == CHUNK_STRING {
            strings.push(Reader::read_cstr_all(&data[hdr.data_offset..end]));
        }
        r.seek(end);
    }
    let name = strings.first().cloned().unwrap_or_default();
    let mask = strings.get(1).cloned().unwrap_or_default();
    (name, mask)
}
