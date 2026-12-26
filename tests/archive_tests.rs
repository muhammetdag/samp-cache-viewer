use samp_cache_viewer::archive::{safe_file_name, validate_name, Archive, Imported, SECTOR};
use samp_cache_viewer::cache::{archive_entries, index_entry, FileKind};
use samp_cache_viewer::rw::edit::{DffDoc, Transform};
use samp_cache_viewer::rw::{dff::parse_dff, parse_chunk_tree, txd::parse_txd};
use rayon::prelude::*;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!("scv_archive_{}_{tag}", std::process::id()));
        fs::create_dir_all(&p).unwrap();
        TempDir(p)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn read(a: &Archive, name: &str) -> Vec<u8> {
    let e = a.entries.iter().find(|e| e.name == name).unwrap();
    e.source.read().unwrap()
}

fn sample(dir: &TempDir) -> (Archive, PathBuf) {
    let path = dir.0.join("a.img");
    let mut a = Archive::default();
    a.import_bytes("one.dff", vec![1; 3000]).unwrap();
    a.import_bytes("two.txd", vec![2; 2048]).unwrap();
    a.import_bytes("three.col", vec![3; 1]).unwrap();
    assert!(a.save(&path).unwrap().is_none());
    (a, path)
}

#[test]
fn roundtrip_layout_and_padding() {
    let d = TempDir::new("roundtrip");
    let (a, path) = sample(&d);
    assert!(!a.dirty);
    let raw = fs::read(&path).unwrap();
    assert_eq!(raw.len() as u64, SECTOR * (1 + 2 + 1 + 1));
    assert_eq!(&raw[..8], b"VER2\x03\0\0\0");
    assert_eq!(&raw[8..16], &[1, 0, 0, 0, 2, 0, 0, 0]);
    let one = read(&a, "one.dff");
    assert_eq!(one.len(), 4096);
    assert!(one[..3000].iter().all(|&b| b == 1) && one[3000..].iter().all(|&b| b == 0));
}

#[test]
fn edit_and_save_in_place_keeps_first_backup_and_ids() {
    let d = TempDir::new("edit");
    let (mut a, path) = sample(&d);
    let original = fs::read(&path).unwrap();
    let old_id = a.entries[0].id;
    assert_eq!(
        a.import_bytes("ONE.DFF", vec![9; 5000]).unwrap(),
        Imported::Replaced
    );
    assert_ne!(a.entries[0].id, old_id, "new content needs a new id");
    a.rename(a.entries[1].id, "renamed.txd").unwrap();
    a.remove(&HashSet::from([a.entries[2].id]));
    let ids: Vec<u64> = a.entries.iter().map(|e| e.id).collect();

    let bak = a.save(&path).unwrap().unwrap();
    assert_eq!(fs::read(&bak).unwrap(), original);
    assert_eq!(a.entries.iter().map(|e| e.id).collect::<Vec<_>>(), ids);
    assert_eq!(read(&a, "one.dff")[..5000], [9; 5000]);
    assert_eq!(read(&a, "renamed.txd"), vec![2; 2048]);

    a.remove(&HashSet::from([ids[0]]));
    assert!(a.save(&path).unwrap().is_none());
    assert_eq!(fs::read(&bak).unwrap(), original);
    assert_eq!(fs::read_dir(&d.0).unwrap().count(), 2, "no temp file left");
}

#[test]
fn table_spanning_two_sectors() {
    let d = TempDir::new("big_table");
    let mut a = Archive::default();
    for i in 0..100u8 {
        a.import_bytes(&format!("f{i}.dff"), vec![i; 10]).unwrap();
    }
    a.save(&d.0.join("b.img")).unwrap();
    assert_eq!(read(&a, "f0.dff")[..10], [0; 10]);
    assert_eq!(read(&a, "f99.dff")[..10], [99; 10]);
}

#[test]
fn rejects_bad_input() {
    let d = TempDir::new("bad");
    let p = d.0.join("x.img");
    for bytes in [&b""[..], b"VER3\0\0\0\0", b"VER2\xff\xff\xff\xff"] {
        fs::write(&p, bytes).unwrap();
        assert!(Archive::open(&p).is_err());
    }
    assert!(validate_name(&"a".repeat(24)).is_err());
    assert!(validate_name("araç.dff").is_err());
    assert!(validate_name(&"a".repeat(23)).is_ok());
    let mut a = Archive::default();
    a.import_bytes("a.dff", vec![1]).unwrap();
    a.import_bytes("b.dff", vec![1]).unwrap();
    assert!(a.rename(a.entries[0].id, "B.dff").is_err());
    assert!(a.import_bytes("c.dff", vec![]).is_err());
}

#[test]
fn truncated_entry_fails_without_touching_archive() {
    let d = TempDir::new("truncated");
    let (_, path) = sample(&d);
    let mut raw = fs::read(&path).unwrap();
    raw.truncate(SECTOR as usize + 100); // one.dff claims two sectors
    fs::write(&path, &raw).unwrap();
    let mut a = Archive::open(&path).unwrap();
    assert!(a.save(&path).is_err());
    assert_eq!(fs::read(&path).unwrap(), raw);
    assert_eq!(fs::read_dir(&d.0).unwrap().count(), 1);
}

#[test]
fn detects_external_change() {
    let d = TempDir::new("external");
    let (mut a, path) = sample(&d);
    let mut raw = fs::read(&path).unwrap();
    raw.extend([0; 2048]);
    fs::write(&path, &raw).unwrap();
    assert!(a.entries[0].source.read().is_err());
    assert!(a.save(&path).is_err());
    assert_eq!(fs::read(&path).unwrap(), raw);
}

#[test]
fn extraction_names_are_safe_and_unique() {
    assert_eq!(safe_file_name(r"..\..\evil.exe"), ".._.._evil.exe");
    assert_eq!(safe_file_name("nul.txd"), "_nul.txd");
    assert_eq!(safe_file_name(".."), "_");

    // Two records with the same name, as broken tools produce them.
    let d = TempDir::new("dupes");
    let (_, path) = sample(&d);
    let mut raw = fs::read(&path).unwrap();
    raw[8 + 32 + 8..8 + 32 + 16].copy_from_slice(b"ONE.dff\0");
    fs::write(&path, &raw).unwrap();
    let a = Archive::open(&path).unwrap();
    let ids = a.entries.iter().map(|e| e.id).collect();
    let plan = a.extract_plan(&ids, Path::new("out"));
    assert_eq!(plan[1].1, Path::new("out").join("ONE_2.dff"));
}

/// Every real model must survive unchanged, and an edit must change nothing but its target.
#[test]
fn real_models_survive_editing() {
    let Some(src) = std::env::var_os("IMG_TEST_FILE") else {
        eprintln!("IMG_TEST_FILE not set, skipping");
        return;
    };
    let archive = Archive::open(Path::new(&src)).unwrap();
    let (mut models, mut edited, mut refused) = (0, 0, Vec::new());
    for e in archive.entries.iter().filter(|e| e.name.to_lowercase().ends_with(".dff")) {
        let data = e.source.read().unwrap();
        let doc = match DffDoc::parse(&data) {
            Ok(d) => d,
            Err(_) => {
                refused.push(e.name.clone());
                continue;
            }
        };
        models += 1;
        assert!(doc.to_bytes() == data, "{} changed without an edit", e.name);

        let before = parse_dff(&data).unwrap();
        let parts = doc.parts();
        for (i, part) in parts.iter().enumerate() {
            let what = format!("{} / {}", e.name, part.name);
            let mut d = doc.clone();
            if !part.skinned {
                let pivot = d.part_center(i).unwrap();
                let t = Transform { move_by: [0.25, -0.5, 1.0], ..Default::default() };
                d.transform_part(i, &t, pivot).unwrap();
                let moved = d.part_center(i).unwrap() - pivot;
                assert!((moved - glam::Vec3::new(0.25, -0.5, 1.0)).length() < 1e-2, "{what}: {moved}");
            }
            d.set_color(i, 0, [1, 2, 3, 255]).unwrap();
            let after = parse_dff(&d.to_bytes()).unwrap();
            assert_eq!(after.warnings, before.warnings, "{what}");
            assert_eq!(after.total_triangles, before.total_triangles, "{what}");
            assert_eq!(after.render_meshes.len(), before.render_meshes.len(), "{what}");
            for (a, b) in after.render_meshes.iter().zip(&before.render_meshes) {
                if b.geometry_index != part.geometry {
                    let same = a.vertices.iter().zip(&b.vertices).all(|(a, b)| {
                        a.pos.map(f32::to_bits) == b.pos.map(f32::to_bits)
                    });
                    assert!(same && a.material.color == b.material.color, "{what} changed {}", b.frame_name);
                }
            }
            if parts.len() > 1 {
                let mut d = doc.clone();
                d.remove_part(i).unwrap();
                let left = DffDoc::parse(&d.to_bytes()).unwrap().parts();
                assert_eq!(left.len(), parts.len() - 1, "{what}");
                assert!(parse_dff(&d.to_bytes()).unwrap().warnings.len() <= before.warnings.len());
            }
            edited += 1;
        }
    }
    eprintln!("{models} models written back identically, {edited} parts edited, refused: {refused:?}");
    assert!(refused.len() * 20 <= models, "{refused:?}");
}

/// Opens the roof of every real vehicle, visible part and collision, and reads it back.
#[test]
fn collision_of_real_vehicles() {
    let Some(src) = std::env::var_os("IMG_TEST_FILE") else {
        eprintln!("IMG_TEST_FILE not set, skipping");
        return;
    };
    let archive = Archive::open(Path::new(&src)).unwrap();
    let mut done = 0;
    for e in archive.entries.iter().filter(|e| e.name.to_lowercase().ends_with(".dff")) {
        let data = e.source.read().unwrap();
        let Ok(mut doc) = DffDoc::parse(&data) else { continue };
        let Some(c) = doc.collision().unwrap() else { continue };
        doc.set_collision(&c).unwrap();
        assert!(doc.collision().unwrap().as_ref() == Some(&c), "{}", e.name);
        let o = c.default_opening();
        match c.open(&o) {
            Ok(open) => {
                doc.set_collision(&open).unwrap();
                let again = DffDoc::parse(&doc.to_bytes()).unwrap().collision().unwrap().unwrap();
                eprintln!(
                    "{}: {:?}, spheres {} -> {}, triangles {} -> {}",
                    e.name, o, c.spheres.len(), again.spheres.len(), c.triangles.len(), again.triangles.len()
                );
                assert!(again.open(&o).is_err(), "{}: not open", e.name);
                done += 1;
            }
            Err(err) => eprintln!("{}: {}", e.name, err.message),
        }
    }
    assert!(done > 20);
}

/// Shapes, splits, recolours and cuts a region of every part of every real model.
#[test]
fn regions_of_real_models() {
    let Some(src) = std::env::var_os("IMG_TEST_FILE") else {
        eprintln!("IMG_TEST_FILE not set, skipping");
        return;
    };
    let archive = Archive::open(Path::new(&src)).unwrap();
    let models: Vec<_> = archive.entries.iter().filter(|e| e.name.to_lowercase().ends_with(".dff")).collect();
    let results: Vec<(usize, usize)> = models
        .par_iter()
        .map(|e| {
            let data = e.source.read().unwrap();
            let Ok(doc) = DffDoc::parse(&data) else { return (0, 0) };
            let before = parse_dff(&data).unwrap();
            let (mut done, mut refused) = (0, 0);
            for (i, part) in doc.parts().iter().enumerate() {
                let what = format!("{} / {}", e.name, part.name);
                let Ok(mesh) = doc.part_mesh(i) else {
                    refused += 1;
                    continue;
                };
                let drawn: usize = before
                    .render_meshes
                    .iter()
                    .filter(|m| m.geometry_index == part.geometry)
                    .map(|m| m.indices.len() / 3)
                    .sum();
                let total = mesh.faces.len();
                assert!(total <= drawn && total > 0, "{what}: {total} of {drawn}");
                let start = total / 2;
                let selected = mesh.with_mirror(&mesh.grow(&mesh.surface(start, 20.0)));
                let influence = mesh.influence(&selected, 0.1, true).unwrap();
                let t = Transform { move_by: [0.05, 0.0, 0.1], ..Default::default() };
                let check = |d: &DffDoc, triangles: usize| {
                    let m = parse_dff(&d.to_bytes()).unwrap();
                    assert_eq!(m.warnings, before.warnings, "{what}");
                    assert_eq!(m.geometries.len(), before.geometries.len(), "{what}");
                    assert_eq!(d.part_mesh(i).unwrap().faces.len(), triangles, "{what}");
                    for (a, b) in doc.parts().iter().zip(d.parts()).filter(|(a, _)| a.geometry != part.geometry) {
                        assert_eq!(*a, b, "{what}");
                    }
                };

                let mut d = doc.clone();
                d.reshape(i, &mesh, &influence, &t, 0.01).unwrap();
                check(&d, total);
                let moved = d.part_mesh(i).unwrap();
                let far = moved.positions.iter().zip(&mesh.positions).map(|(a, b)| a.distance(*b));
                let far = far.filter(|d| d.is_finite()).fold(0.0, f32::max);
                assert!(far > 0.05 && far < 0.13, "{what}: {far}");

                let mut d = doc.clone();
                let material = d.region_materials(i, &mesh, &selected).unwrap()[0];
                d.isolate_material(i, &selected, material).unwrap();
                d.set_color(i, material, [1, 2, 3, 255]).unwrap();
                check(&d, total);
                if !part.skinned {
                    let now = d.subdivide(i, &selected).unwrap();
                    check(&d, now.len());
                }
                if selected.iter().any(|s| !s) {
                    let mut d = doc.clone();
                    d.delete_faces(i, &selected).unwrap();
                    check(&d, total - selected.iter().filter(|s| **s).count());
                }
                done += 1;
            }
            (done, refused)
        })
        .collect();
    let done: usize = results.iter().map(|r| r.0).sum();
    let refused: usize = results.iter().map(|r| r.1).sum();
    eprintln!("regions edited in {done} parts, refused in {refused}");
    assert!(done > 0 && refused * 20 <= done);
}

/// Set `IMG_TEST_FILE` to a real archive. It is only read; the copy goes to a temp folder.
#[test]
fn real_archive_roundtrip_and_preview() {
    let Some(src) = std::env::var_os("IMG_TEST_FILE") else {
        eprintln!("IMG_TEST_FILE not set, skipping");
        return;
    };
    let d = TempDir::new("real");
    let original = Archive::open(Path::new(&src)).unwrap();
    let mut copy = Archive::open(Path::new(&src)).unwrap();
    copy.save(&d.0.join("copy.img")).unwrap();
    assert_eq!(original.entries.len(), copy.entries.len());

    let (mut models, mut textures, mut failed) = (0, 0, Vec::new());
    let listed = archive_entries(&copy);
    for (i, (a, b)) in original.entries.iter().zip(&copy.entries).enumerate() {
        let data = b.source.read().unwrap();
        assert_eq!(a.name, b.name);
        assert!(a.source.read().unwrap() == data, "{} changed", a.name);

        let info = index_entry(i, &listed[i].source, listed[i].kind);
        let outcome = match listed[i].kind {
            FileKind::Dff => parse_dff(&data).map(|m| {
                models += 1;
                let size = m.bbox_max.iter().chain(&m.bbox_min).fold(0f32, |a, c| a.max(c.abs()));
                assert!(size < 10_000.0, "{}: camera would be {size} units away", b.name);
            }),
            FileKind::Txd => parse_txd(&data).map(|t| {
                textures += t.textures.len();
                assert!(t.warnings.is_empty(), "{}: {:?}", b.name, t.warnings);
            }),
            FileKind::Other => Ok(()),
        };
        if let Some(e) = outcome.err().map(|e| e.message).or(info.parse_error) {
            failed.push(format!("{}: {e}", b.name));
        }
        // Sector padding must not show up as chunks.
        assert!(parse_chunk_tree(&data, 6, 300).iter().all(|n| n.chunk_type != 0));
    }
    eprintln!(
        "{} entries identical, {models} models and {textures} textures read, failed: {failed:?}",
        listed.len()
    );
    assert!(failed.len() * 20 <= listed.len(), "{failed:#?}");
}
