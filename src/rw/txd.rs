use crate::rw::dxt;
use crate::rw::{
    format_rw_version, Reader, RwError, RwResult, CHUNK_STRUCT, CHUNK_TEXTURE_DICTIONARY,
    CHUNK_TEXTURE_NATIVE,
};

pub const FORMAT_DEFAULT: u32 = 0x0000;
pub const FORMAT_1555: u32 = 0x0100;
pub const FORMAT_565: u32 = 0x0200;
pub const FORMAT_4444: u32 = 0x0300;
pub const FORMAT_LUM8: u32 = 0x0400;
pub const FORMAT_8888: u32 = 0x0500;
pub const FORMAT_888: u32 = 0x0600;
pub const FORMAT_555: u32 = 0x0A00;

pub const FORMAT_EXT_PAL8: u32 = 0x2000;
pub const FORMAT_EXT_PAL4: u32 = 0x4000;
pub const FORMAT_EXT_MIPMAP: u32 = 0x8000;
pub const FORMAT_EXT_AUTO_MIPMAP: u32 = 0x1000;

pub const D3D_FMT_A8R8G8B8: u32 = 21;
pub const D3D_FMT_X8R8G8B8: u32 = 22;
pub const D3D_FMT_R5G6B5: u32 = 23;
pub const D3D_FMT_X1R5G5B5: u32 = 24;
pub const D3D_FMT_A1R5G5B5: u32 = 25;
pub const D3D_FMT_A4R4G4B4: u32 = 26;
pub const D3D_FMT_R8G8B8: u32 = 20;
pub const D3D_FMT_L8: u32 = 50;
pub const D3D_FMT_DXT1: u32 = u32::from_le_bytes(*b"DXT1");
pub const D3D_FMT_DXT2: u32 = u32::from_le_bytes(*b"DXT2");
pub const D3D_FMT_DXT3: u32 = u32::from_le_bytes(*b"DXT3");
pub const D3D_FMT_DXT4: u32 = u32::from_le_bytes(*b"DXT4");
pub const D3D_FMT_DXT5: u32 = u32::from_le_bytes(*b"DXT5");

#[derive(Debug, Clone)]
pub struct TxdTexture {
    pub name: String,
    pub mask_name: String,
    pub width: u32,
    pub height: u32,
    pub depth: u8,
    pub mipmap_count: u8,
    pub format_name: String,
    pub platform: String,
    pub has_alpha: bool,
    pub filter_mode: u8,
    pub u_addressing: u8,
    pub v_addressing: u8,
    pub raw_size: usize,
    /// Decoded RGBA8888 pixels (width * height * 4)
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct TxdArchive {
    pub rw_version: u32,
    pub rw_version_str: String,
    pub textures: Vec<TxdTexture>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct TxdIndexInfo {
    pub rw_version: u32,
    pub texture_count: usize,
    pub texture_names: Vec<String>,
}

/// Fast metadata-only scan: extracts texture names without decoding pixel buffers.
pub fn read_txd_texture_names(data: &[u8]) -> RwResult<TxdIndexInfo> {
    let mut r = Reader::new(data);
    let dict_hdr = r.read_chunk_header()?;
    if dict_hdr.chunk_type != CHUNK_TEXTURE_DICTIONARY {
        return Err(RwError::new(format!(
            "Not a TXD TextureDictionary (got chunk 0x{:X})",
            dict_hdr.chunk_type
        )));
    }
    let dict_end = dict_hdr.end_offset().min(data.len());
    let mut texture_names = Vec::new();
    let mut expected_count = 0usize;

    while r.pos + 12 <= dict_end {
        let Ok(hdr) = r.read_chunk_header() else {
            break;
        };
        let end = hdr.end_offset().min(dict_end);
        if hdr.chunk_type == CHUNK_STRUCT && hdr.size >= 2 {
            let mut sr = Reader::new(&data[hdr.data_offset..end]);
            expected_count = sr.read_u16().unwrap_or(0) as usize;
        } else if hdr.chunk_type == CHUNK_TEXTURE_NATIVE {
            if let Ok(tex_name) = read_texture_native_name(&data[hdr.data_offset..end]) {
                if !tex_name.is_empty() {
                    texture_names.push(tex_name);
                }
            }
        }
        r.seek(end);
    }

    Ok(TxdIndexInfo {
        rw_version: dict_hdr.version,
        texture_count: texture_names.len().max(expected_count),
        texture_names,
    })
}

fn read_texture_native_name(data: &[u8]) -> RwResult<String> {
    let mut r = Reader::new(data);
    while r.pos + 12 <= data.len() {
        let hdr = r.read_chunk_header()?;
        let end = hdr.end_offset().min(data.len());
        if hdr.chunk_type == CHUNK_STRUCT {
            let mut sr = Reader::new(&data[hdr.data_offset..end]);
            if sr.remaining() < 72 {
                return Err(RwError::new("TextureNative struct too small"));
            }
            let _platform = sr.read_u32()?;
            let _filter = sr.read_u32()?;
            let name = sr.read_fixed_cstr(32)?;
            return Ok(name);
        }
        r.seek(end);
    }
    Err(RwError::new("Missing TextureNative struct"))
}

pub fn parse_txd(data: &[u8]) -> RwResult<TxdArchive> {
    let mut r = Reader::new(data);
    let dict_hdr = r.read_chunk_header()?;
    if dict_hdr.chunk_type != CHUNK_TEXTURE_DICTIONARY {
        return Err(RwError::new(format!(
            "Not a TXD TextureDictionary (got chunk 0x{:X})",
            dict_hdr.chunk_type
        )));
    }
    let dict_end = dict_hdr.end_offset().min(data.len());
    let mut textures = Vec::new();
    let mut warnings = Vec::new();

    while r.pos + 12 <= dict_end {
        let Ok(hdr) = r.read_chunk_header() else {
            warnings.push("Truncated chunk inside TextureDictionary".to_string());
            break;
        };
        let end = hdr.end_offset().min(dict_end);
        if end < hdr.data_offset {
            break;
        }
        if hdr.chunk_type == CHUNK_TEXTURE_NATIVE {
            match parse_texture_native(&data[hdr.data_offset..end]) {
                Ok(tex) => textures.push(tex),
                Err(e) => warnings.push(format!("Skipped texture: {}", e)),
            }
        }
        r.seek(end);
    }

    Ok(TxdArchive {
        rw_version: dict_hdr.version,
        rw_version_str: format_rw_version(dict_hdr.version),
        textures,
        warnings,
    })
}

fn parse_texture_native(data: &[u8]) -> RwResult<TxdTexture> {
    let mut r = Reader::new(data);
    while r.pos + 12 <= data.len() {
        let hdr = r.read_chunk_header()?;
        let end = hdr.end_offset().min(data.len());
        if hdr.chunk_type == CHUNK_STRUCT {
            return parse_texture_native_struct(&data[hdr.data_offset..end]);
        }
        r.seek(end);
    }
    Err(RwError::new("TextureNative missing Struct chunk"))
}

fn parse_texture_native_struct(data: &[u8]) -> RwResult<TxdTexture> {
    let mut r = Reader::new(data);
    let platform_id = r.read_u32()?;
    let filter_flags = r.read_u32()?;
    let filter_mode = (filter_flags & 0xFF) as u8;
    let u_addressing = ((filter_flags >> 8) & 0x0F) as u8;
    let v_addressing = ((filter_flags >> 12) & 0x0F) as u8;

    let name = r.read_fixed_cstr(32)?;
    let mask_name = r.read_fixed_cstr(32)?;

    let raster_format = r.read_u32()?;
    let (platform, d3d_format, d3d8_has_alpha) = match platform_id {
        9 => ("D3D9".to_string(), r.read_u32()?, None),
        8 => ("D3D8".to_string(), 0, Some(r.read_u32()? != 0)),
        _ => (format!("Platform {}", platform_id), r.read_u32()?, None),
    };

    let width = r.read_u16()? as u32;
    let height = r.read_u16()? as u32;
    let depth = r.read_u8()?;
    let num_levels = r.read_u8()?;
    let _raster_type = r.read_u8()?;
    let flags_or_comp = r.read_u8()?;

    if width == 0 || height == 0 || width > 8192 || height > 8192 {
        return Err(RwError::new(format!(
            "Invalid texture dimensions {}x{} for '{}'",
            width, height, name
        )));
    }

    let is_pal8 = (raster_format & FORMAT_EXT_PAL8) != 0;
    let is_pal4 = (raster_format & FORMAT_EXT_PAL4) != 0;
    let base_format = raster_format & 0x0F00;

    let has_alpha = if platform_id == 9 {
        (flags_or_comp & 0x01) != 0
            || !mask_name.is_empty()
            || matches!(
                d3d_format,
                D3D_FMT_A8R8G8B8
                    | D3D_FMT_A1R5G5B5
                    | D3D_FMT_A4R4G4B4
                    | D3D_FMT_DXT2
                    | D3D_FMT_DXT3
                    | D3D_FMT_DXT4
                    | D3D_FMT_DXT5
            )
            || matches!(base_format, FORMAT_8888 | FORMAT_4444 | FORMAT_1555)
    } else {
        d3d8_has_alpha.unwrap_or(false)
            || !mask_name.is_empty()
            || matches!(base_format, FORMAT_8888 | FORMAT_4444 | FORMAT_1555)
    };

    // Palette comes before mipmap data_size
    let palette = if is_pal8 {
        if r.remaining() < 1024 {
            return Err(RwError::new("Truncated PAL8 palette"));
        }
        Some(r.read_bytes(1024)?)
    } else if is_pal4 {
        let pal_size = if r.remaining() >= 64 {
            64
        } else {
            return Err(RwError::new("Truncated PAL4 palette"));
        };
        Some(r.read_bytes(pal_size)?)
    } else {
        None
    };

    let data_size = r.read_u32()? as usize;
    let avail = r.remaining();
    let read_size = data_size.min(avail);
    let pixels = r.read_bytes(read_size)?;

    let w = width as usize;
    let h = height as usize;

    let (format_name, rgba) = if is_pal8 {
        let pal = palette.unwrap_or(&[]);
        let force_opaque = !has_alpha;
        ("PAL8".to_string(), dxt::decode_pal8(pal, pixels, w, h, force_opaque))
    } else if is_pal4 {
        let pal = palette.unwrap_or(&[]);
        let force_opaque = !has_alpha;
        ("PAL4".to_string(), dxt::decode_pal4(pal, pixels, w, h, force_opaque))
    } else if platform_id == 8 && flags_or_comp == 1 {
        ("DXT1".to_string(), dxt::decode_dxt1(pixels, w, h))
    } else if platform_id == 8 && flags_or_comp == 3 {
        ("DXT3".to_string(), dxt::decode_dxt3(pixels, w, h))
    } else if platform_id == 8 && flags_or_comp == 5 {
        ("DXT5".to_string(), dxt::decode_dxt5(pixels, w, h))
    } else if platform_id == 9 && d3d_format == D3D_FMT_DXT1 {
        ("DXT1".to_string(), dxt::decode_dxt1(pixels, w, h))
    } else if platform_id == 9 && (d3d_format == D3D_FMT_DXT2 || d3d_format == D3D_FMT_DXT3) {
        ("DXT3".to_string(), dxt::decode_dxt3(pixels, w, h))
    } else if platform_id == 9 && (d3d_format == D3D_FMT_DXT4 || d3d_format == D3D_FMT_DXT5) {
        ("DXT5".to_string(), dxt::decode_dxt5(pixels, w, h))
    } else if (platform_id == 9 && d3d_format == D3D_FMT_A8R8G8B8)
        || (depth == 32 && base_format == FORMAT_8888)
    {
        ("BGRA8888".to_string(), dxt::decode_bgra8888(pixels, w, h, false))
    } else if (platform_id == 9 && d3d_format == D3D_FMT_X8R8G8B8)
        || (depth == 32 && base_format == FORMAT_888)
    {
        ("BGRX8888".to_string(), dxt::decode_bgra8888(pixels, w, h, true))
    } else if (platform_id == 9 && d3d_format == D3D_FMT_R8G8B8)
        || (depth == 24 && base_format == FORMAT_888)
    {
        ("BGR888".to_string(), dxt::decode_bgr888(pixels, w, h))
    } else if (platform_id == 9 && d3d_format == D3D_FMT_R5G6B5) || base_format == FORMAT_565 {
        ("R5G6B5".to_string(), dxt::decode_r5g6b5(pixels, w, h))
    } else if (platform_id == 9 && d3d_format == D3D_FMT_A1R5G5B5) || base_format == FORMAT_1555 {
        ("A1R5G5B5".to_string(), dxt::decode_a1r5g5b5(pixels, w, h))
    } else if (platform_id == 9 && d3d_format == D3D_FMT_A4R4G4B4) || base_format == FORMAT_4444 {
        ("A4R4G4B4".to_string(), dxt::decode_a4r4g4b4(pixels, w, h))
    } else if (platform_id == 9 && d3d_format == D3D_FMT_X1R5G5B5) || base_format == FORMAT_555 {
        ("X1R5G5B5".to_string(), dxt::decode_r5g5b5(pixels, w, h))
    } else if (platform_id == 9 && d3d_format == D3D_FMT_L8) || base_format == FORMAT_LUM8 {
        ("LUM8".to_string(), dxt::decode_lum8(pixels, w, h))
    } else if depth == 32 {
        ("BGRA8888?".to_string(), dxt::decode_bgra8888(pixels, w, h, false))
    } else if depth == 24 {
        ("BGR888?".to_string(), dxt::decode_bgr888(pixels, w, h))
    } else if depth == 16 {
        ("R5G6B5?".to_string(), dxt::decode_r5g6b5(pixels, w, h))
    } else {
        return Err(RwError::new(format!(
            "Unsupported texture format (platform={}, raster=0x{:X}, d3d=0x{:X}, depth={}, flags=0x{:X})",
            platform_id, raster_format, d3d_format, depth, flags_or_comp
        )));
    };

    // Detect actual alpha usage in decoded pixels for cleaner rendering
    let detected_alpha = if has_alpha {
        rgba.chunks_exact(4).any(|px| px[3] < 250)
    } else {
        false
    };

    Ok(TxdTexture {
        name,
        mask_name,
        width,
        height,
        depth,
        mipmap_count: num_levels.max(1),
        format_name,
        platform,
        has_alpha: detected_alpha,
        filter_mode,
        u_addressing,
        v_addressing,
        raw_size: read_size,
        rgba,
    })
}
