use crate::rw::dff::DffModel;
use crate::rw::txd::TxdTexture;
use glam::{Mat4, Vec3};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::Path;

pub fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "unnamed".to_string()
    } else {
        cleaned
    }
}

pub fn save_rgba_png(rgba: &[u8], width: u32, height: u32, path: &Path) -> Result<(), String> {
    let expected = (width as usize)
        .saturating_mul(height as usize)
        .saturating_mul(4);
    if rgba.len() < expected {
        return Err("Pixel buffer smaller than texture dimensions".to_string());
    }
    let img = image::RgbaImage::from_raw(width, height, rgba[..expected].to_vec())
        .ok_or_else(|| "Failed to build RGBA image buffer".to_string())?;
    img.save(path).map_err(|e| e.to_string())
}

pub fn export_txd_textures_png(
    textures: &[TxdTexture],
    out_dir: &Path,
) -> Result<usize, String> {
    std::fs::create_dir_all(out_dir).map_err(|e| e.to_string())?;
    let mut exported = 0usize;
    for (i, tex) in textures.iter().enumerate() {
        let base = if tex.name.is_empty() {
            format!("texture_{}", i)
        } else {
            sanitize_filename(&tex.name)
        };
        let file_path = out_dir.join(format!("{}.png", base));
        save_rgba_png(&tex.rgba, tex.width, tex.height, &file_path)?;
        exported += 1;
    }
    Ok(exported)
}

pub fn export_dff_obj(
    model: &DffModel,
    textures: &HashMap<String, TxdTexture>,
    obj_path: &Path,
    model_name: &str,
    model_rot_deg: [f32; 3],
) -> Result<usize, String> {
    let parent = obj_path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;

    let center = (Vec3::from_array(model.bbox_min) + Vec3::from_array(model.bbox_max)) * 0.5;
    let rot_mat = Mat4::from_rotation_z(model_rot_deg[2].to_radians())
        * Mat4::from_rotation_y(model_rot_deg[1].to_radians())
        * Mat4::from_rotation_x(model_rot_deg[0].to_radians());
    let xform = Mat4::from_translation(center) * rot_mat * Mat4::from_translation(-center);

    let stem = obj_path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| sanitize_filename(model_name));
    let mtl_filename = format!("{}.mtl", stem);
    let mtl_path = parent.join(&mtl_filename);

    let mut obj = String::with_capacity(64 * 1024);
    let mut mtl = String::with_capacity(4 * 1024);
    let mut exported_tex_files = HashMap::<String, String>::new();

    let _ = writeln!(obj, "# Exported by SA-MP Cache Viewer (Pure Rust)");
    let _ = writeln!(obj, "# Model: {}", model_name);
    let _ = writeln!(obj, "mtllib {}\n", mtl_filename);

    let _ = writeln!(mtl, "# Materials for {}\n", model_name);

    let mut v_offset = 1usize;

    for (mesh_idx, mesh) in model.render_meshes.iter().enumerate() {
        let mat_name = format!("mat_{}", mesh_idx);
        let r = mesh.material.color[0] as f32 / 255.0;
        let g = mesh.material.color[1] as f32 / 255.0;
        let b = mesh.material.color[2] as f32 / 255.0;
        let a = mesh.material.color[3] as f32 / 255.0;

        let _ = writeln!(mtl, "newmtl {}", mat_name);
        let _ = writeln!(mtl, "Kd {:.4} {:.4} {:.4}", r, g, b);
        let _ = writeln!(mtl, "Ka {:.4} {:.4} {:.4}", r * 0.3, g * 0.3, b * 0.3);
        let _ = writeln!(
            mtl,
            "Ks {:.4} {:.4} {:.4}",
            mesh.material.specular, mesh.material.specular, mesh.material.specular
        );
        let _ = writeln!(mtl, "d {:.4}", a);

        if !mesh.material.texture_name.is_empty() {
            let key = mesh.material.texture_name.to_ascii_lowercase();
            if let Some(tex_file) = exported_tex_files.get(&key) {
                let _ = writeln!(mtl, "map_Kd {}", tex_file);
            } else if let Some(tex) = textures.get(&key) {
                let fname = format!("{}.png", sanitize_filename(&tex.name));
                let tpath = parent.join(&fname);
                if save_rgba_png(&tex.rgba, tex.width, tex.height, &tpath).is_ok() {
                    let _ = writeln!(mtl, "map_Kd {}", fname);
                    exported_tex_files.insert(key, fname);
                }
            }
        }
        let _ = writeln!(mtl);

        let group_name = if mesh.frame_name.is_empty() {
            format!("mesh_{}", mesh_idx)
        } else {
            format!("{}_{}", sanitize_filename(&mesh.frame_name), mesh_idx)
        };
        let _ = writeln!(obj, "o {}", group_name);
        let _ = writeln!(obj, "usemtl {}", mat_name);

        for v in &mesh.vertices {
            let p = xform.transform_point3(Vec3::from_array(v.pos));
            let _ = writeln!(obj, "v {:.6} {:.6} {:.6}", p.x, p.y, p.z);
        }
        for v in &mesh.vertices {
            // Flip V for standard OBJ UV convention
            let _ = writeln!(obj, "vt {:.6} {:.6}", v.uv[0], 1.0 - v.uv[1]);
        }
        for v in &mesh.vertices {
            let n = rot_mat
                .transform_vector3(Vec3::from_array(v.normal))
                .normalize_or_zero();
            let _ = writeln!(obj, "vn {:.6} {:.6} {:.6}", n.x, n.y, n.z);
        }

        for tri in mesh.indices.chunks_exact(3) {
            let i0 = v_offset + tri[0] as usize;
            let i1 = v_offset + tri[1] as usize;
            let i2 = v_offset + tri[2] as usize;
            let _ = writeln!(obj, "f {i0}/{i0}/{i0} {i1}/{i1}/{i1} {i2}/{i2}/{i2}");
        }
        let _ = writeln!(obj);
        v_offset += mesh.vertices.len();
    }

    std::fs::write(obj_path, obj).map_err(|e| e.to_string())?;
    std::fs::write(&mtl_path, mtl).map_err(|e| e.to_string())?;
    Ok(exported_tex_files.len())
}

pub fn reveal_in_explorer(path: &Path) {
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("explorer")
            .arg(format!("/select,{}", path.display()))
            .spawn();
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Some(parent) = path.parent() {
            let _ = std::process::Command::new("xdg-open").arg(parent).spawn();
        }
    }
}
