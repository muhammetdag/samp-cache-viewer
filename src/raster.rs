use crate::rw::dff::DffModel;
use crate::rw::txd::TxdTexture;
use glam::{Mat4, Vec2, Vec3};
use std::collections::HashMap;

/// Fast pure-Rust software 3D rasterizer for generating headless model thumbnails
/// on background threads (used by local AI CLIP indexing).
pub fn render_dff_thumbnail(
    model: &DffModel,
    textures: &HashMap<String, TxdTexture>,
    width: usize,
    height: usize,
) -> Vec<u8> {
    let mut rgb = vec![24u8; width * height * 3];
    // Subtle dark gradient background
    for y in 0..height {
        let t = y as f32 / (height.max(1) - 1) as f32;
        let r = (36.0 * (1.0 - t) + 18.0 * t) as u8;
        let g = (40.0 * (1.0 - t) + 21.0 * t) as u8;
        let b = (48.0 * (1.0 - t) + 26.0 * t) as u8;
        for x in 0..width {
            let idx = (y * width + x) * 3;
            rgb[idx] = r;
            rgb[idx + 1] = g;
            rgb[idx + 2] = b;
        }
    }

    if model.render_meshes.is_empty() {
        return rgb;
    }

    let mut depth = vec![f32::INFINITY; width * height];

    // Apply default upright Z=90° orientation matching the 3D viewport
    let mn = Vec3::from_array(model.bbox_min);
    let mx = Vec3::from_array(model.bbox_max);
    let center = (mn + mx) * 0.5;
    let rot_z90 = Mat4::from_rotation_z(90.0_f32.to_radians());
    let model_mat =
        Mat4::from_translation(center) * rot_z90 * Mat4::from_translation(-center);

    // Recompute rotated bounds for tight framing
    let corners = [
        Vec3::new(mn.x, mn.y, mn.z),
        Vec3::new(mx.x, mn.y, mn.z),
        Vec3::new(mn.x, mx.y, mn.z),
        Vec3::new(mx.x, mx.y, mn.z),
        Vec3::new(mn.x, mn.y, mx.z),
        Vec3::new(mx.x, mn.y, mx.z),
        Vec3::new(mn.x, mx.y, mx.z),
        Vec3::new(mx.x, mx.y, mx.z),
    ];
    let mut rmin = Vec3::splat(f32::INFINITY);
    let mut rmax = Vec3::splat(f32::NEG_INFINITY);
    for c in corners {
        let rc = model_mat.transform_point3(c);
        rmin = rmin.min(rc);
        rmax = rmax.max(rc);
    }
    let rcenter = (rmin + rmax) * 0.5;
    let radius = ((rmax - rmin).length() * 0.5).max(0.1);
    let fov = 42.0_f32.to_radians();
    let dist = (radius / (fov * 0.5).sin().max(0.2)) * 1.15;

    let yaw = 0.65_f32;
    let pitch = 0.25_f32;
    let cam_pos = rcenter
        + Vec3::new(
            yaw.cos() * pitch.cos(),
            pitch.sin(),
            yaw.sin() * pitch.cos(),
        ) * dist;

    let view = Mat4::look_at_rh(cam_pos, rcenter, Vec3::Y);
    let proj = Mat4::perspective_rh_gl(fov, width as f32 / height.max(1) as f32, 0.05, dist * 10.0);
    let mvp = proj * view * model_mat;
    let light_dir = Vec3::new(0.55, 0.85, 0.65).normalize();

    let wf = width as f32;
    let hf = height as f32;

    for mesh in &model.render_meshes {
        let tex_key = mesh.material.texture_name.to_ascii_lowercase();
        let tex = if !tex_key.is_empty() {
            textures.get(&tex_key)
        } else {
            None
        };
        let base_c = [
            mesh.material.color[0] as f32 / 255.0,
            mesh.material.color[1] as f32 / 255.0,
            mesh.material.color[2] as f32 / 255.0,
        ];

        for tri in mesh.indices.chunks_exact(3) {
            let v0 = &mesh.vertices[tri[0] as usize];
            let v1 = &mesh.vertices[tri[1] as usize];
            let v2 = &mesh.vertices[tri[2] as usize];

            let c0 = mvp * Vec3::from_array(v0.pos).extend(1.0);
            let c1 = mvp * Vec3::from_array(v1.pos).extend(1.0);
            let c2 = mvp * Vec3::from_array(v2.pos).extend(1.0);
            if c0.w <= 0.01 || c1.w <= 0.01 || c2.w <= 0.01 {
                continue;
            }

            let ndc0 = c0.truncate() / c0.w;
            let ndc1 = c1.truncate() / c1.w;
            let ndc2 = c2.truncate() / c2.w;

            let p0 = Vec2::new((ndc0.x * 0.5 + 0.5) * wf, (0.5 - ndc0.y * 0.5) * hf);
            let p1 = Vec2::new((ndc1.x * 0.5 + 0.5) * wf, (0.5 - ndc1.y * 0.5) * hf);
            let p2 = Vec2::new((ndc2.x * 0.5 + 0.5) * wf, (0.5 - ndc2.y * 0.5) * hf);

            let area = edge_fn(p0, p1, p2);
            if area.abs() < 0.001 {
                continue;
            }
            let inv_area = 1.0 / area;

            let min_x = p0.x.min(p1.x).min(p2.x).floor().max(0.0) as usize;
            let max_x = p0.x.max(p1.x).max(p2.x).ceil().min(wf - 1.0) as usize;
            let min_y = p0.y.min(p1.y).min(p2.y).floor().max(0.0) as usize;
            let max_y = p0.y.max(p1.y).max(p2.y).ceil().min(hf - 1.0) as usize;

            let n0 = rot_z90.transform_vector3(Vec3::from_array(v0.normal)).normalize_or_zero();
            let n1 = rot_z90.transform_vector3(Vec3::from_array(v1.normal)).normalize_or_zero();
            let n2 = rot_z90.transform_vector3(Vec3::from_array(v2.normal)).normalize_or_zero();

            let uv0 = Vec2::from_array(v0.uv);
            let uv1 = Vec2::from_array(v1.uv);
            let uv2 = Vec2::from_array(v2.uv);

            for y in min_y..=max_y {
                let py = y as f32 + 0.5;
                for x in min_x..=max_x {
                    let p = Vec2::new(x as f32 + 0.5, py);
                    let w0 = edge_fn(p1, p2, p) * inv_area;
                    let w1 = edge_fn(p2, p0, p) * inv_area;
                    let w2 = edge_fn(p0, p1, p) * inv_area;
                    if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                        continue;
                    }
                    let z = w0 * ndc0.z + w1 * ndc1.z + w2 * ndc2.z;
                    let di = y * width + x;
                    if z >= depth[di] || z < -1.0 || z > 1.0 {
                        continue;
                    }

                    let (tr, tg, tb, ta) = if let Some(t) = tex {
                        let u = (w0 * uv0.x + w1 * uv1.x + w2 * uv2.x).rem_euclid(1.0);
                        let v = (w0 * uv0.y + w1 * uv1.y + w2 * uv2.y).rem_euclid(1.0);
                        let tx = ((u * t.width as f32) as usize).min(t.width as usize - 1);
                        let ty = ((v * t.height as f32) as usize).min(t.height as usize - 1);
                        let ti = (ty * t.width as usize + tx) * 4;
                        if ti + 4 <= t.rgba.len() {
                            (
                                t.rgba[ti] as f32 / 255.0,
                                t.rgba[ti + 1] as f32 / 255.0,
                                t.rgba[ti + 2] as f32 / 255.0,
                                t.rgba[ti + 3],
                            )
                        } else {
                            (1.0, 1.0, 1.0, 255)
                        }
                    } else {
                        (1.0, 1.0, 1.0, 255)
                    };
                    if ta < 40 {
                        continue;
                    }

                    depth[di] = z;
                    let n = (n0 * w0 + n1 * w1 + n2 * w2).normalize_or_zero();
                    let ndl = n.dot(light_dir).abs();
                    let shade = (0.42 + ndl * 0.65).clamp(0.25, 1.15);

                    let oi = di * 3;
                    rgb[oi] = (tr * base_c[0] * shade * 255.0).clamp(0.0, 255.0) as u8;
                    rgb[oi + 1] = (tg * base_c[1] * shade * 255.0).clamp(0.0, 255.0) as u8;
                    rgb[oi + 2] = (tb * base_c[2] * shade * 255.0).clamp(0.0, 255.0) as u8;
                }
            }
        }
    }

    rgb
}

#[inline]
fn edge_fn(a: Vec2, b: Vec2, c: Vec2) -> f32 {
    (c.x - a.x) * (b.y - a.y) - (c.y - a.y) * (b.x - a.x)
}

/// Builds a compact RGB thumbnail directly from a TXD's first representative texture.
pub fn resize_rgba_to_rgb(rgba: &[u8], src_w: u32, src_h: u32, dst_w: usize, dst_h: usize) -> Vec<u8> {
    let mut out = vec![0u8; dst_w * dst_h * 3];
    if src_w == 0 || src_h == 0 || rgba.len() < (src_w * src_h * 4) as usize {
        return out;
    }
    for y in 0..dst_h {
        let sy = ((y as f32 / dst_h as f32) * src_h as f32) as usize;
        let sy = sy.min(src_h as usize - 1);
        for x in 0..dst_w {
            let sx = ((x as f32 / dst_w as f32) * src_w as f32) as usize;
            let sx = sx.min(src_w as usize - 1);
            let si = (sy * src_w as usize + sx) * 4;
            let di = (y * dst_w + x) * 3;
            out[di] = rgba[si];
            out[di + 1] = rgba[si + 1];
            out[di + 2] = rgba[si + 2];
        }
    }
    out
}
