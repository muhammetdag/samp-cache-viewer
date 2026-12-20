use samp_cache_viewer::cache::{detect_samp_cache_dirs, scan_cache_folder, CacheIndex, FileKind};
use samp_cache_viewer::rw::{dff, txd};
use std::collections::HashMap;
use std::path::PathBuf;

#[test]
fn verify_real_samp_cache_sample() {
    let dir_opt = std::env::var("SAMP_CACHE_DIR")
        .ok()
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .or_else(|| detect_samp_cache_dirs().into_iter().next());
    let Some(dir) = dir_opt else {
        eprintln!("No SA-MP cache dir found (set SAMP_CACHE_DIR to enable), skipping");
        return;
    };
    let dir = dir.as_path();

    let entries = scan_cache_folder(dir, false);
    println!("Scanned {} entries", entries.len());
    assert!(!entries.is_empty(), "Expected cache entries");

    let dffs: Vec<_> = entries.iter().filter(|e| e.kind == FileKind::Dff).take(200).collect();
    let txds: Vec<_> = entries.iter().filter(|e| e.kind == FileKind::Txd).take(200).collect();

    let mut dff_ok = 0usize;
    let mut dff_err = 0usize;
    let mut dff_zero_tris = 0usize;
    let mut dff_err_samples = Vec::new();
    let mut dff_warn_samples = Vec::new();

    for e in &dffs {
        let bytes = std::fs::read(&e.path).unwrap();
        match dff::parse_dff(&bytes) {
            Ok(m) => {
                dff_ok += 1;
                if m.total_triangles == 0 {
                    dff_zero_tris += 1;
                }
                if !m.warnings.is_empty() && dff_warn_samples.len() < 5 {
                    dff_warn_samples.push((e.name.clone(), m.warnings.clone()));
                }
            }
            Err(err) => {
                dff_err += 1;
                if dff_err_samples.len() < 5 {
                    dff_err_samples.push((e.name.clone(), err.message));
                }
            }
        }
    }

    let mut txd_ok = 0usize;
    let mut txd_err = 0usize;
    let mut tex_total = 0usize;
    let mut format_counts: HashMap<String, usize> = HashMap::new();
    let mut txd_err_samples = Vec::new();
    let mut txd_warn_samples = Vec::new();

    for e in &txds {
        let bytes = std::fs::read(&e.path).unwrap();
        match txd::parse_txd(&bytes) {
            Ok(arch) => {
                txd_ok += 1;
                tex_total += arch.textures.len();
                for t in &arch.textures {
                    *format_counts.entry(t.format_name.clone()).or_insert(0) += 1;
                    assert_eq!(
                        t.rgba.len(),
                        (t.width as usize) * (t.height as usize) * 4,
                        "RGBA size mismatch in {} / {}",
                        e.name,
                        t.name
                    );
                }
                if !arch.warnings.is_empty() && txd_warn_samples.len() < 5 {
                    txd_warn_samples.push((e.name.clone(), arch.warnings.clone()));
                }
            }
            Err(err) => {
                txd_err += 1;
                if txd_err_samples.len() < 5 {
                    txd_err_samples.push((e.name.clone(), err.message));
                }
            }
        }
    }

    println!("DFF sample ({}): ok={}, err={}, zero_tris={}", dffs.len(), dff_ok, dff_err, dff_zero_tris);
    if !dff_err_samples.is_empty() {
        println!("DFF error samples: {:?}", dff_err_samples);
    }
    if !dff_warn_samples.is_empty() {
        println!("DFF warning samples: {:?}", dff_warn_samples);
    }
    println!("TXD sample ({}): ok={}, err={}, total_textures={}", txds.len(), txd_ok, txd_err, tex_total);
    println!("TXD formats: {:?}", format_counts);
    if !txd_err_samples.is_empty() {
        println!("TXD error samples: {:?}", txd_err_samples);
    }
    if !txd_warn_samples.is_empty() {
        println!("TXD warning samples: {:?}", txd_warn_samples);
    }

    assert!(
        dffs.is_empty() || dff_ok * 10 >= dffs.len() * 9,
        "Expected >=90% of DFFs to parse cleanly ({}/{})",
        dff_ok,
        dffs.len()
    );
    assert!(
        txds.is_empty() || txd_ok * 10 >= txds.len() * 9,
        "Expected >=90% of TXDs to parse cleanly ({}/{})",
        txd_ok,
        txds.len()
    );

    // Verify fast indexing & matching logic
    let mut index = CacheIndex::default();
    let mut entries_copy = entries.clone();
    for i in 0..entries_copy.len().min(50) {
        let res = samp_cache_viewer::cache::index_single_file(
            entries_copy[i].id,
            &entries_copy[i].path,
            entries_copy[i].kind,
        );
        entries_copy[i].texture_names = res.texture_names;
        index.insert_entry(&entries_copy[i]);
    }
    println!("Indexed {} texture keys for TXDs", index.tex_to_txds.len());
}
