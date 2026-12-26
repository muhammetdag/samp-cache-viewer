use samp_cache_viewer::ai::{analyze_model_colors, score_entry_search, AiRecord};
use samp_cache_viewer::archive::Source;
use samp_cache_viewer::cache::{classify_model, CacheEntry, FileKind, ModelCategory};
use samp_cache_viewer::export::export_dff_obj;
use samp_cache_viewer::raster::render_dff_thumbnail;
use samp_cache_viewer::rw::dff::{DffMaterial, DffModel, DffVertex, RenderMesh};
use std::collections::HashMap;
use std::path::PathBuf;

fn sample_entry(name: &str, kind: FileKind, frames: &[&str], textures: &[&str]) -> CacheEntry {
    let frame_names: Vec<String> = frames.iter().map(|s| s.to_string()).collect();
    let texture_names: Vec<String> = textures.iter().map(|s| s.to_string()).collect();
    let category = classify_model(kind, &frame_names, &texture_names);
    CacheEntry {
        id: 0,
        name_lower: name.to_lowercase(),
        name: name.to_string(),
        stem: name.to_string(),
        path: PathBuf::from(name),
        source: Source::Disk(PathBuf::from(name)),
        archive_id: None,
        kind,
        category,
        size_bytes: 1024,
        indexed: true,
        parse_error: None,
        rw_version: 0x36003,
        textures_lower: texture_names.iter().map(|s| s.to_lowercase()).collect(),
        texture_names,
        frames_lower: frame_names.iter().map(|s| s.to_lowercase()).collect(),
        frame_names,
        vertex_count: 100,
        triangle_count: 50,
        geometry_count: 1,
        texture_count: 0,
        matched_tex_count: 0,
        best_txd_id: None,
    }
}

#[test]
fn classify_models_accurately() {
    let skin = sample_entry(
        "0x1.dff",
        FileKind::Dff,
        &["Root", "Pelvis", "Spine", "Head", "L Thigh", "R Thigh"],
        &["vest"],
    );
    assert_eq!(skin.category, ModelCategory::Skin);

    let veh = sample_entry(
        "0x2.dff",
        FileKind::Dff,
        &["chassis", "wheel_rf", "bump_front", "bonnet"],
        &["body"],
    );
    assert_eq!(veh.category, ModelCategory::Vehicle);

    let wep = sample_entry(
        "0x3.dff",
        FileKind::Dff,
        &["gun_root", "muzzle"],
        &["ak47_body"],
    );
    assert_eq!(wep.category, ModelCategory::Weapon);

    let obj = sample_entry("0x4.dff", FileKind::Dff, &["box_frame"], &["wood"]);
    assert_eq!(obj.category, ModelCategory::Object);
}

#[test]
fn semantic_and_turkish_search() {
    let fbi_skin = sample_entry(
        "0xABCDEF.dff",
        FileKind::Dff,
        &["Root", "Pelvis", "Spine", "Head", "L Thigh"],
        &["swat_vest", "fib_badge"],
    );
    let score = score_entry_search(&fbi_skin, "fbi", true, None);
    assert!(score > 0, "Expected 'fbi' to match swat_vest / fib_badge");

    let ai_rec = AiRecord {
        tags: vec!["siyah".to_string(), "tactical".to_string()],
        caption: "Koyu yelekli şapkalı ajan".to_string(),
        colors: vec!["siyah".to_string(), "black".to_string()],
        from_vlm: true,
    };
    let s2 = score_entry_search(&fbi_skin, "siyah", true, Some(&ai_rec));
    assert!(s2 >= 90, "Expected AI tag hit for 'siyah'");

    let s3 = score_entry_search(&fbi_skin, "şapka", true, Some(&ai_rec));
    assert!(s3 > 0, "Expected Turkish lowercase match for 'şapka'");
}

#[test]
fn dominant_color_analysis() {
    // 100 pure red pixels
    let mut red_buf = Vec::with_capacity(300);
    for _ in 0..100 {
        red_buf.extend_from_slice(&[220, 20, 20]);
    }
    let colors = analyze_model_colors(&red_buf);
    assert!(colors.contains(&"kırmızı".to_string()));
    assert!(colors.contains(&"red".to_string()));
}

#[test]
fn software_rasterizer_and_obj_export_rotation() {
    let model = DffModel {
        rw_version: 0x36003,
        rw_version_str: "3.6.0.3".to_string(),
        frames: Vec::new(),
        geometries: Vec::new(),
        atomic_count: 1,
        total_vertices: 3,
        total_triangles: 1,
        total_materials: 1,
        texture_names: Vec::new(),
        bbox_min: [-1.0, 0.0, 0.0],
        bbox_max: [1.0, 2.0, 0.0],
        warnings: Vec::new(),
        render_meshes: vec![RenderMesh {
            vertices: vec![
                DffVertex {
                    pos: [-1.0, 0.0, 0.0],
                    normal: [0.0, 0.0, 1.0],
                    uv: [0.0, 0.0],
                    color: [255, 255, 255, 255],
                },
                DffVertex {
                    pos: [1.0, 0.0, 0.0],
                    normal: [0.0, 0.0, 1.0],
                    uv: [1.0, 0.0],
                    color: [255, 255, 255, 255],
                },
                DffVertex {
                    pos: [0.0, 2.0, 0.0],
                    normal: [0.0, 0.0, 1.0],
                    uv: [0.5, 1.0],
                    color: [255, 255, 255, 255],
                },
            ],
            indices: vec![0, 1, 2],
            material: DffMaterial {
                color: [220, 80, 80, 255],
                ambient: 0.5,
                specular: 0.2,
                diffuse: 1.0,
                texture_name: String::new(),
                mask_name: String::new(),
            },
            geometry_index: 0,
            frame_name: "tri".to_string(),
        }],
    };

    let thumb = render_dff_thumbnail(&model, &HashMap::new(), 64, 64);
    assert_eq!(thumb.len(), 64 * 64 * 3);

    let tmp_dir = std::env::temp_dir().join("samp_cache_viewer_test");
    let obj_path = tmp_dir.join("test_rot.obj");
    export_dff_obj(&model, &HashMap::new(), &obj_path, "test_rot.dff", [0.0, 0.0, 90.0])
        .expect("OBJ export should succeed");
    let obj_text = std::fs::read_to_string(&obj_path).expect("Read exported OBJ");
    assert!(obj_text.contains("v "));
    assert!(obj_text.contains("f 1/1/1 2/2/2 3/3/3"));
    assert!(tmp_dir.join("test_rot.mtl").is_file());
    let _ = std::fs::remove_dir_all(&tmp_dir);
}
