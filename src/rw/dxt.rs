#[inline]
fn rgb565_to_rgb8(c: u16) -> [u8; 3] {
    let r = ((c >> 11) & 0x1F) as u32;
    let g = ((c >> 5) & 0x3F) as u32;
    let b = (c & 0x1F) as u32;
    [
        ((r * 255 + 15) / 31) as u8,
        ((g * 255 + 31) / 63) as u8,
        ((b * 255 + 15) / 31) as u8,
    ]
}

#[inline]
fn lerp_color(c0: [u8; 3], c1: [u8; 3], w0: u32, w1: u32, div: u32) -> [u8; 3] {
    [
        ((c0[0] as u32 * w0 + c1[0] as u32 * w1) / div) as u8,
        ((c0[1] as u32 * w0 + c1[1] as u32 * w1) / div) as u8,
        ((c0[2] as u32 * w0 + c1[2] as u32 * w1) / div) as u8,
    ]
}

pub fn decode_dxt1(src: &[u8], width: usize, height: usize) -> Vec<u8> {
    let mut out = vec![0u8; width.saturating_mul(height).saturating_mul(4)];
    let bw = (width + 3) / 4;
    let bh = (height + 3) / 4;
    let mut off = 0usize;

    for by in 0..bh {
        for bx in 0..bw {
            if off + 8 > src.len() {
                return out;
            }
            let c0_raw = u16::from_le_bytes([src[off], src[off + 1]]);
            let c1_raw = u16::from_le_bytes([src[off + 2], src[off + 3]]);
            let bits = u32::from_le_bytes([src[off + 4], src[off + 5], src[off + 6], src[off + 7]]);
            off += 8;

            let c0 = rgb565_to_rgb8(c0_raw);
            let c1 = rgb565_to_rgb8(c1_raw);

            let palette: [[u8; 4]; 4] = if c0_raw > c1_raw {
                let c2 = lerp_color(c0, c1, 2, 1, 3);
                let c3 = lerp_color(c0, c1, 1, 2, 3);
                [
                    [c0[0], c0[1], c0[2], 255],
                    [c1[0], c1[1], c1[2], 255],
                    [c2[0], c2[1], c2[2], 255],
                    [c3[0], c3[1], c3[2], 255],
                ]
            } else {
                let c2 = lerp_color(c0, c1, 1, 1, 2);
                [
                    [c0[0], c0[1], c0[2], 255],
                    [c1[0], c1[1], c1[2], 255],
                    [c2[0], c2[1], c2[2], 255],
                    [0, 0, 0, 0],
                ]
            };

            for py in 0..4 {
                let y = by * 4 + py;
                if y >= height {
                    continue;
                }
                for px in 0..4 {
                    let x = bx * 4 + px;
                    if x >= width {
                        continue;
                    }
                    let idx = ((bits >> ((py * 4 + px) * 2)) & 0x3) as usize;
                    let dst = (y * width + x) * 4;
                    out[dst..dst + 4].copy_from_slice(&palette[idx]);
                }
            }
        }
    }

    out
}

pub fn decode_dxt3(src: &[u8], width: usize, height: usize) -> Vec<u8> {
    let mut out = vec![0u8; width.saturating_mul(height).saturating_mul(4)];
    let bw = (width + 3) / 4;
    let bh = (height + 3) / 4;
    let mut off = 0usize;

    for by in 0..bh {
        for bx in 0..bw {
            if off + 16 > src.len() {
                return out;
            }
            let alpha_block = &src[off..off + 8];
            let c0_raw = u16::from_le_bytes([src[off + 8], src[off + 9]]);
            let c1_raw = u16::from_le_bytes([src[off + 10], src[off + 11]]);
            let bits = u32::from_le_bytes([
                src[off + 12],
                src[off + 13],
                src[off + 14],
                src[off + 15],
            ]);
            off += 16;

            let c0 = rgb565_to_rgb8(c0_raw);
            let c1 = rgb565_to_rgb8(c1_raw);
            let c2 = lerp_color(c0, c1, 2, 1, 3);
            let c3 = lerp_color(c0, c1, 1, 2, 3);
            let palette = [c0, c1, c2, c3];

            for py in 0..4 {
                let y = by * 4 + py;
                if y >= height {
                    continue;
                }
                let a_row = u16::from_le_bytes([alpha_block[py * 2], alpha_block[py * 2 + 1]]);
                for px in 0..4 {
                    let x = bx * 4 + px;
                    if x >= width {
                        continue;
                    }
                    let c_idx = ((bits >> ((py * 4 + px) * 2)) & 0x3) as usize;
                    let a4 = ((a_row >> (px * 4)) & 0xF) as u8;
                    let alpha = a4 | (a4 << 4);
                    let dst = (y * width + x) * 4;
                    let rgb = palette[c_idx];
                    out[dst] = rgb[0];
                    out[dst + 1] = rgb[1];
                    out[dst + 2] = rgb[2];
                    out[dst + 3] = alpha;
                }
            }
        }
    }

    out
}

pub fn decode_dxt5(src: &[u8], width: usize, height: usize) -> Vec<u8> {
    let mut out = vec![0u8; width.saturating_mul(height).saturating_mul(4)];
    let bw = (width + 3) / 4;
    let bh = (height + 3) / 4;
    let mut off = 0usize;

    for by in 0..bh {
        for bx in 0..bw {
            if off + 16 > src.len() {
                return out;
            }
            let a0 = src[off] as u32;
            let a1 = src[off + 1] as u32;
            let mut a_bits = 0u64;
            for i in 0..6 {
                a_bits |= (src[off + 2 + i] as u64) << (i * 8);
            }

            let mut a_pal = [0u8; 8];
            a_pal[0] = a0 as u8;
            a_pal[1] = a1 as u8;
            if a0 > a1 {
                a_pal[2] = ((6 * a0 + 1 * a1) / 7) as u8;
                a_pal[3] = ((5 * a0 + 2 * a1) / 7) as u8;
                a_pal[4] = ((4 * a0 + 3 * a1) / 7) as u8;
                a_pal[5] = ((3 * a0 + 4 * a1) / 7) as u8;
                a_pal[6] = ((2 * a0 + 5 * a1) / 7) as u8;
                a_pal[7] = ((1 * a0 + 6 * a1) / 7) as u8;
            } else {
                a_pal[2] = ((4 * a0 + 1 * a1) / 5) as u8;
                a_pal[3] = ((3 * a0 + 2 * a1) / 5) as u8;
                a_pal[4] = ((2 * a0 + 3 * a1) / 5) as u8;
                a_pal[5] = ((1 * a0 + 4 * a1) / 5) as u8;
                a_pal[6] = 0;
                a_pal[7] = 255;
            }

            let c0_raw = u16::from_le_bytes([src[off + 8], src[off + 9]]);
            let c1_raw = u16::from_le_bytes([src[off + 10], src[off + 11]]);
            let bits = u32::from_le_bytes([
                src[off + 12],
                src[off + 13],
                src[off + 14],
                src[off + 15],
            ]);
            off += 16;

            let c0 = rgb565_to_rgb8(c0_raw);
            let c1 = rgb565_to_rgb8(c1_raw);
            let c2 = lerp_color(c0, c1, 2, 1, 3);
            let c3 = lerp_color(c0, c1, 1, 2, 3);
            let palette = [c0, c1, c2, c3];

            for py in 0..4 {
                let y = by * 4 + py;
                if y >= height {
                    continue;
                }
                for px in 0..4 {
                    let x = bx * 4 + px;
                    if x >= width {
                        continue;
                    }
                    let pi = py * 4 + px;
                    let c_idx = ((bits >> (pi * 2)) & 0x3) as usize;
                    let a_idx = ((a_bits >> (pi * 3)) & 0x7) as usize;
                    let dst = (y * width + x) * 4;
                    let rgb = palette[c_idx];
                    out[dst] = rgb[0];
                    out[dst + 1] = rgb[1];
                    out[dst + 2] = rgb[2];
                    out[dst + 3] = a_pal[a_idx];
                }
            }
        }
    }

    out
}

pub fn decode_bgra8888(src: &[u8], width: usize, height: usize, force_opaque: bool) -> Vec<u8> {
    let pixels = width.saturating_mul(height);
    let mut out = vec![0u8; pixels.saturating_mul(4)];
    for i in 0..pixels {
        let s = i * 4;
        if s + 4 > src.len() {
            break;
        }
        out[s] = src[s + 2];
        out[s + 1] = src[s + 1];
        out[s + 2] = src[s];
        out[s + 3] = if force_opaque { 255 } else { src[s + 3] };
    }
    out
}

pub fn decode_bgr888(src: &[u8], width: usize, height: usize) -> Vec<u8> {
    let pixels = width.saturating_mul(height);
    let mut out = vec![0u8; pixels.saturating_mul(4)];
    for i in 0..pixels {
        let s = i * 3;
        let d = i * 4;
        if s + 3 > src.len() {
            break;
        }
        out[d] = src[s + 2];
        out[d + 1] = src[s + 1];
        out[d + 2] = src[s];
        out[d + 3] = 255;
    }
    out
}

pub fn decode_r5g6b5(src: &[u8], width: usize, height: usize) -> Vec<u8> {
    let pixels = width.saturating_mul(height);
    let mut out = vec![0u8; pixels.saturating_mul(4)];
    for i in 0..pixels {
        let s = i * 2;
        let d = i * 4;
        if s + 2 > src.len() {
            break;
        }
        let v = u16::from_le_bytes([src[s], src[s + 1]]);
        let rgb = rgb565_to_rgb8(v);
        out[d] = rgb[0];
        out[d + 1] = rgb[1];
        out[d + 2] = rgb[2];
        out[d + 3] = 255;
    }
    out
}

pub fn decode_a1r5g5b5(src: &[u8], width: usize, height: usize) -> Vec<u8> {
    let pixels = width.saturating_mul(height);
    let mut out = vec![0u8; pixels.saturating_mul(4)];
    for i in 0..pixels {
        let s = i * 2;
        let d = i * 4;
        if s + 2 > src.len() {
            break;
        }
        let v = u16::from_le_bytes([src[s], src[s + 1]]);
        let a = if (v & 0x8000) != 0 { 255 } else { 0 };
        let r = (((v >> 10) & 0x1F) as u32 * 255 + 15) / 31;
        let g = (((v >> 5) & 0x1F) as u32 * 255 + 15) / 31;
        let b = ((v & 0x1F) as u32 * 255 + 15) / 31;
        out[d] = r as u8;
        out[d + 1] = g as u8;
        out[d + 2] = b as u8;
        out[d + 3] = a;
    }
    out
}

pub fn decode_a4r4g4b4(src: &[u8], width: usize, height: usize) -> Vec<u8> {
    let pixels = width.saturating_mul(height);
    let mut out = vec![0u8; pixels.saturating_mul(4)];
    for i in 0..pixels {
        let s = i * 2;
        let d = i * 4;
        if s + 2 > src.len() {
            break;
        }
        let v = u16::from_le_bytes([src[s], src[s + 1]]);
        let a = ((v >> 12) & 0xF) as u8;
        let r = ((v >> 8) & 0xF) as u8;
        let g = ((v >> 4) & 0xF) as u8;
        let b = (v & 0xF) as u8;
        out[d] = r | (r << 4);
        out[d + 1] = g | (g << 4);
        out[d + 2] = b | (b << 4);
        out[d + 3] = a | (a << 4);
    }
    out
}

pub fn decode_r5g5b5(src: &[u8], width: usize, height: usize) -> Vec<u8> {
    let pixels = width.saturating_mul(height);
    let mut out = vec![0u8; pixels.saturating_mul(4)];
    for i in 0..pixels {
        let s = i * 2;
        let d = i * 4;
        if s + 2 > src.len() {
            break;
        }
        let v = u16::from_le_bytes([src[s], src[s + 1]]);
        let r = (((v >> 10) & 0x1F) as u32 * 255 + 15) / 31;
        let g = (((v >> 5) & 0x1F) as u32 * 255 + 15) / 31;
        let b = ((v & 0x1F) as u32 * 255 + 15) / 31;
        out[d] = r as u8;
        out[d + 1] = g as u8;
        out[d + 2] = b as u8;
        out[d + 3] = 255;
    }
    out
}

pub fn decode_lum8(src: &[u8], width: usize, height: usize) -> Vec<u8> {
    let pixels = width.saturating_mul(height);
    let mut out = vec![0u8; pixels.saturating_mul(4)];
    for i in 0..pixels {
        if i >= src.len() {
            break;
        }
        let l = src[i];
        let d = i * 4;
        out[d] = l;
        out[d + 1] = l;
        out[d + 2] = l;
        out[d + 3] = 255;
    }
    out
}

pub fn decode_pal8(palette: &[u8], indices: &[u8], width: usize, height: usize, force_opaque: bool) -> Vec<u8> {
    let pixels = width.saturating_mul(height);
    let mut out = vec![0u8; pixels.saturating_mul(4)];
    for i in 0..pixels {
        if i >= indices.len() {
            break;
        }
        let p = (indices[i] as usize) * 4;
        let d = i * 4;
        if p + 4 <= palette.len() {
            // RW D3D8/D3D9 palette entries are RGBA
            out[d] = palette[p];
            out[d + 1] = palette[p + 1];
            out[d + 2] = palette[p + 2];
            out[d + 3] = if force_opaque { 255 } else { palette[p + 3] };
        }
    }
    out
}

pub fn decode_pal4(palette: &[u8], indices: &[u8], width: usize, height: usize, force_opaque: bool) -> Vec<u8> {
    let pixels = width.saturating_mul(height);
    let mut out = vec![0u8; pixels.saturating_mul(4)];
    for i in 0..pixels {
        let byte_idx = i / 2;
        if byte_idx >= indices.len() {
            break;
        }
        let idx = if i % 2 == 0 {
            (indices[byte_idx] & 0x0F) as usize
        } else {
            ((indices[byte_idx] >> 4) & 0x0F) as usize
        };
        let p = idx * 4;
        let d = i * 4;
        if p + 4 <= palette.len() {
            out[d] = palette[p];
            out[d + 1] = palette[p + 1];
            out[d + 2] = palette[p + 2];
            out[d + 3] = if force_opaque { 255 } else { palette[p + 3] };
        }
    }
    out
}
