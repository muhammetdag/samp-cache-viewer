pub mod dff;
pub mod dxt;
pub mod edit;
pub mod txd;

use std::fmt;

pub const CHUNK_STRUCT: u32 = 0x0001;
pub const CHUNK_STRING: u32 = 0x0002;
pub const CHUNK_EXTENSION: u32 = 0x0003;
pub const CHUNK_CAMERA: u32 = 0x0005;
pub const CHUNK_TEXTURE: u32 = 0x0006;
pub const CHUNK_MATERIAL: u32 = 0x0007;
pub const CHUNK_MATERIAL_LIST: u32 = 0x0008;
pub const CHUNK_ATOMIC_SECTION: u32 = 0x0009;
pub const CHUNK_PLANE_SECTION: u32 = 0x000A;
pub const CHUNK_WORLD: u32 = 0x000B;
pub const CHUNK_SPLINE: u32 = 0x000C;
pub const CHUNK_MATRIX: u32 = 0x000D;
pub const CHUNK_FRAME_LIST: u32 = 0x000E;
pub const CHUNK_GEOMETRY: u32 = 0x000F;
pub const CHUNK_CLUMP: u32 = 0x0010;
pub const CHUNK_LIGHT: u32 = 0x0012;
pub const CHUNK_UNICODE_STRING: u32 = 0x0013;
pub const CHUNK_ATOMIC: u32 = 0x0014;
pub const CHUNK_TEXTURE_NATIVE: u32 = 0x0015;
pub const CHUNK_TEXTURE_DICTIONARY: u32 = 0x0016;
pub const CHUNK_ANIM_DATABASE: u32 = 0x0017;
pub const CHUNK_IMAGE: u32 = 0x0018;
pub const CHUNK_SKIN_ANIMATION: u32 = 0x0019;
pub const CHUNK_GEOMETRY_LIST: u32 = 0x001A;
pub const CHUNK_RIGHT_TO_RENDER: u32 = 0x001F;
pub const CHUNK_SKIN_PLG: u32 = 0x0116;
pub const CHUNK_HANIM_PLG: u32 = 0x011E;
pub const CHUNK_USER_DATA_PLG: u32 = 0x011F;
pub const CHUNK_MATERIAL_EFFECTS_PLG: u32 = 0x0120;
pub const CHUNK_BIN_MESH_PLG: u32 = 0x050E;
pub const CHUNK_NATIVE_DATA_PLG: u32 = 0x0510;
pub const CHUNK_SPECULAR_MATERIAL: u32 = 0x0253_F2F6;
pub const CHUNK_NORMAL_MAP_PLG: u32 = 0x0253_F2F3;
pub const CHUNK_REFLECTION_MATERIAL: u32 = 0x0253_F2FC;
pub const CHUNK_NIGHT_VERTEX_COLORS: u32 = 0x0253_F2F9;
pub const CHUNK_FRAME_NAME: u32 = 0x0253_F2FE;
pub const CHUNK_PIPELINE_SET: u32 = 0x0253_F2F3;
pub const CHUNK_BREAKABLE_MODEL: u32 = 0x0253_F2FD;
pub const CHUNK_EXTRA_VERT_COLOR: u32 = 0x0253_F2F9;
pub const CHUNK_2DFX: u32 = 0x0253_F2F8;
pub const CHUNK_COLLISION: u32 = 0x0253_F2FA;

#[derive(Debug, Clone)]
pub struct RwError {
    pub message: String,
}

impl RwError {
    pub fn new(msg: impl Into<String>) -> Self {
        Self {
            message: msg.into(),
        }
    }
}

impl fmt::Display for RwError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for RwError {}

pub type RwResult<T> = Result<T, RwError>;

#[derive(Debug, Clone, Copy)]
pub struct ChunkHeader {
    pub chunk_type: u32,
    pub size: u32,
    pub lib_id: u32,
    pub version: u32,
    pub data_offset: usize,
}

impl ChunkHeader {
    pub fn end_offset(&self) -> usize {
        self.data_offset.saturating_add(self.size as usize)
    }
}

#[derive(Debug, Clone)]
pub struct ChunkNode {
    pub chunk_type: u32,
    pub name: String,
    pub offset: usize,
    pub size: u32,
    pub version: u32,
    pub children: Vec<ChunkNode>,
}

pub fn unpack_rw_version(lib_id: u32) -> u32 {
    if lib_id & 0xFFFF_0000 != 0 {
        (((lib_id >> 14) & 0x3FF00) + 0x30000) | ((lib_id >> 16) & 0x3F)
    } else {
        lib_id << 8
    }
}

pub fn format_rw_version(version: u32) -> String {
    let major = (version >> 16) & 0xF;
    let minor = (version >> 12) & 0xF;
    let rev = (version >> 8) & 0xF;
    let build = version & 0xFF;
    format!("{}.{}.{}.{}", major, minor, rev, build)
}

pub fn chunk_type_name(chunk_type: u32) -> &'static str {
    match chunk_type {
        CHUNK_STRUCT => "Struct",
        CHUNK_STRING => "String",
        CHUNK_EXTENSION => "Extension",
        CHUNK_CAMERA => "Camera",
        CHUNK_TEXTURE => "Texture",
        CHUNK_MATERIAL => "Material",
        CHUNK_MATERIAL_LIST => "MaterialList",
        CHUNK_ATOMIC_SECTION => "AtomicSection",
        CHUNK_PLANE_SECTION => "PlaneSection",
        CHUNK_WORLD => "World",
        CHUNK_SPLINE => "Spline",
        CHUNK_MATRIX => "Matrix",
        CHUNK_FRAME_LIST => "FrameList",
        CHUNK_GEOMETRY => "Geometry",
        CHUNK_CLUMP => "Clump",
        CHUNK_LIGHT => "Light",
        CHUNK_UNICODE_STRING => "UnicodeString",
        CHUNK_ATOMIC => "Atomic",
        CHUNK_TEXTURE_NATIVE => "TextureNative",
        CHUNK_TEXTURE_DICTIONARY => "TextureDictionary",
        CHUNK_ANIM_DATABASE => "AnimDatabase",
        CHUNK_IMAGE => "Image",
        CHUNK_SKIN_ANIMATION => "SkinAnimation",
        CHUNK_GEOMETRY_LIST => "GeometryList",
        CHUNK_RIGHT_TO_RENDER => "RightToRender",
        CHUNK_SKIN_PLG => "SkinPLG",
        CHUNK_HANIM_PLG => "HAnimPLG",
        CHUNK_USER_DATA_PLG => "UserDataPLG",
        CHUNK_MATERIAL_EFFECTS_PLG => "MaterialEffectsPLG",
        CHUNK_BIN_MESH_PLG => "BinMeshPLG",
        CHUNK_NATIVE_DATA_PLG => "NativeDataPLG",
        CHUNK_SPECULAR_MATERIAL => "SpecularMaterial",
        CHUNK_REFLECTION_MATERIAL => "ReflectionMaterial",
        CHUNK_NIGHT_VERTEX_COLORS => "NightVertexColors",
        CHUNK_FRAME_NAME => "FrameName",
        CHUNK_BREAKABLE_MODEL => "BreakableModel",
        CHUNK_2DFX => "2DFX",
        0x0253_F2F3 => "PipelineSet",
        0x0253_F2F4 => "UvAnimPLG",
        CHUNK_COLLISION => "Col",
        0x0253_F2FB => "Envmapping",
        _ => "Unknown",
    }
}

pub fn is_container_chunk(chunk_type: u32) -> bool {
    matches!(
        chunk_type,
        CHUNK_CLUMP
            | CHUNK_FRAME_LIST
            | CHUNK_GEOMETRY_LIST
            | CHUNK_GEOMETRY
            | CHUNK_MATERIAL_LIST
            | CHUNK_MATERIAL
            | CHUNK_TEXTURE
            | CHUNK_ATOMIC
            | CHUNK_EXTENSION
            | CHUNK_TEXTURE_DICTIONARY
            | CHUNK_TEXTURE_NATIVE
    )
}

#[derive(Clone, Copy)]
pub struct Reader<'a> {
    data: &'a [u8],
    pub pos: usize,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    pub fn len(&self) -> usize {
        self.data.len()
    }

    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    pub fn is_eof(&self) -> bool {
        self.pos >= self.data.len()
    }

    pub fn seek(&mut self, pos: usize) {
        self.pos = pos.min(self.data.len());
    }

    pub fn skip(&mut self, n: usize) {
        self.pos = self.pos.saturating_add(n).min(self.data.len());
    }

    pub fn slice(&self, start: usize, end: usize) -> Option<&'a [u8]> {
        if start <= end && end <= self.data.len() {
            Some(&self.data[start..end])
        } else {
            None
        }
    }

    pub fn read_bytes(&mut self, n: usize) -> RwResult<&'a [u8]> {
        let end = self
            .pos
            .checked_add(n)
            .ok_or_else(|| RwError::new("Offset overflow"))?;
        if end > self.data.len() {
            return Err(RwError::new(format!(
                "Unexpected EOF at 0x{:X} (need {} bytes, have {})",
                self.pos,
                n,
                self.remaining()
            )));
        }
        let s = &self.data[self.pos..end];
        self.pos = end;
        Ok(s)
    }

    pub fn read_u8(&mut self) -> RwResult<u8> {
        Ok(self.read_bytes(1)?[0])
    }

    pub fn read_u16(&mut self) -> RwResult<u16> {
        let b = self.read_bytes(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    pub fn read_u32(&mut self) -> RwResult<u32> {
        let b = self.read_bytes(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn read_i32(&mut self) -> RwResult<i32> {
        let b = self.read_bytes(4)?;
        Ok(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn read_f32(&mut self) -> RwResult<f32> {
        let b = self.read_bytes(4)?;
        Ok(f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn read_vec3(&mut self) -> RwResult<[f32; 3]> {
        Ok([self.read_f32()?, self.read_f32()?, self.read_f32()?])
    }

    pub fn read_fixed_cstr(&mut self, len: usize) -> RwResult<String> {
        let bytes = self.read_bytes(len)?;
        let nul = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        Ok(String::from_utf8_lossy(&bytes[..nul]).trim().to_string())
    }

    pub fn read_cstr_all(bytes: &[u8]) -> String {
        let nul = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        String::from_utf8_lossy(&bytes[..nul]).trim().to_string()
    }

    pub fn read_chunk_header(&mut self) -> RwResult<ChunkHeader> {
        let chunk_type = self.read_u32()?;
        let size = self.read_u32()?;
        let lib_id = self.read_u32()?;
        let version = unpack_rw_version(lib_id);
        let data_offset = self.pos;
        Ok(ChunkHeader {
            chunk_type,
            size,
            lib_id,
            version,
            data_offset,
        })
    }
}

/// Builds a shallow-to-deep RenderWare chunk tree for the inspector tab.
pub fn parse_chunk_tree(data: &[u8], max_depth: usize, max_nodes: usize) -> Vec<ChunkNode> {
    let mut nodes = Vec::new();
    let mut count = 0usize;
    parse_chunk_tree_range(data, 0, data.len(), 0, max_depth, max_nodes, &mut count, &mut nodes);
    nodes
}

#[allow(clippy::too_many_arguments)]
fn parse_chunk_tree_range(
    data: &[u8],
    start: usize,
    end: usize,
    depth: usize,
    max_depth: usize,
    max_nodes: usize,
    count: &mut usize,
    out: &mut Vec<ChunkNode>,
) {
    let mut r = Reader::new(data);
    r.seek(start);
    let safe_end = end.min(data.len());
    while r.pos + 12 <= safe_end && *count < max_nodes {
        let offset = r.pos;
        let Ok(hdr) = r.read_chunk_header() else {
            break;
        };
        // Zero padding up to the next IMG sector, not a chunk.
        if hdr.chunk_type == 0 && hdr.size == 0 && hdr.lib_id == 0 {
            break;
        }
        let chunk_end = hdr.end_offset();
        if chunk_end > safe_end || chunk_end < hdr.data_offset {
            break;
        }
        *count += 1;
        let mut children = Vec::new();
        if depth < max_depth && is_container_chunk(hdr.chunk_type) && hdr.size >= 12 {
            parse_chunk_tree_range(
                data,
                hdr.data_offset,
                chunk_end,
                depth + 1,
                max_depth,
                max_nodes,
                count,
                &mut children,
            );
        }
        out.push(ChunkNode {
            chunk_type: hdr.chunk_type,
            name: chunk_type_name(hdr.chunk_type).to_string(),
            offset,
            size: hdr.size,
            version: hdr.version,
            children,
        });
        r.seek(chunk_end);
    }
}
