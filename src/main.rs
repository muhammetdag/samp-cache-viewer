#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use samp_cache_viewer::app::SampCacheApp;

const APP_ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");

fn main() -> eframe::Result<()> {
    // A cache folder or an .img archive
    let initial_path = std::env::args_os().nth(1).map(std::path::PathBuf::from);

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("SA-MP Cache Viewer — DFF / TXD / IMG Studio")
        .with_inner_size([1480.0, 900.0])
        .with_min_inner_size([960.0, 600.0]);

    if let Ok(icon) = eframe::icon_data::from_png_bytes(APP_ICON_PNG) {
        viewport = viewport.with_icon(icon);
    }

    let native_options = eframe::NativeOptions {
        viewport,
        depth_buffer: 24,
        ..Default::default()
    };

    eframe::run_native(
        "SA-MP Cache Viewer",
        native_options,
        Box::new(move |cc| Ok(Box::new(SampCacheApp::new(cc, initial_path)))),
    )
}
