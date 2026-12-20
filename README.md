<p align="center">
  <img src="assets/logo.png" alt="SA-MP Cache Viewer Logo" width="128" />
</p>

<h1 align="center">SA-MP Cache Viewer</h1>

<p align="center">
  <strong>Pure-Rust DFF / TXD Studio</strong> — Browse, preview, match, search, and export GTA San Andreas / SA-MP cache assets.
</p>

---

> **TR:** SA-MP cache klasörlerindeki `.dff` ve `.txd` dosyalarını tek tek açmadan, doğrudan klasör seçerek 3D önizleme, otomatik doku eşleştirme, kategori filtresi ve yerel AI arama ile incelemek için **saf Rust** ile geliştirilmiş açık kaynak masaüstü uygulamasıdır.

---

## Features / Özellikler

- **Folder-First Workflow & Auto Server Discovery**  
  Automatically discovers server folders under `Documents\GTA San Andreas User Files\SAMP\cache`. Pick any folder (`Ctrl+O`) and browse thousands of files immediately.
- **Pure-Rust RenderWare 3.x Parser**  
  Custom `.dff` (`Clump`, `FrameList`, `GeometryList`, `BinMeshPLG`, `Material`, `Texture`) and `.txd` (`DXT1`, `DXT3`, `DXT5`, `BGRA8888`, `BGRX8888`, `BGR888`, `R5G6B5`, `A1R5G5B5`, `A4R4G4B4`, `PAL4`, `PAL8`, `LUM8`) decoders with zero external C/C++ runtime dependencies.
- **Automatic DFF ↔ TXD Texture Matching**  
  Background parallel indexing (`rayon`) matches `.dff` models with their `.txd` texture archives automatically, and lists which `.dff` models use a selected `.txd`. Manual TXD override is also supported.
- **3D OpenGL Viewport (`glow`)**
  - Orbit (`Left Drag`), Pan (`Right / Middle / Shift+Left Drag`), Zoom (`Scroll` / `−` `+`), Fit (`F` / `Home`)
  - Smart auto-upright orientation (`Skin` → `Z=90°`, `Vehicle / Weapon / Object` → `0°`), plus instant `X° / Y° / Z°` 90° rotation controls (`0` resets)
  - 3-point studio lighting, alpha blending pass, render modes (`Textured`, `Solid`, `Wireframe`, `Normals`), 5 studio backgrounds, `Grid`, `Axes`, `Bounding Box`, `Turntable`, `Backface Culling`
- **TXD Texture Gallery**  
  Thumbnail grid + zoomable/pannable checkerboard transparency inspector, single or batch PNG export.
- **Smart Categories & Local AI Search**
  - Auto-classifies `.dff` files into **`Skin`**, **`Vehicle` (`Araç`)**, **`Weapon` (`Silah`)**, and **`Object` (`Obje`)** from RenderWare frame & texture metadata.
  - Built-in Turkish/English semantic synonym expansion (e.g. searching `fbi` also surfaces `fib`, `swat`, `police`, `vest`, `badge`, `tactical`).
  - Pure-Rust headless 3D software thumbnail rasterizer (`src/raster.rs`) powering parallel dominant-color indexing (`siyah skin`, `kırmızı araç`, etc.).
  - Optional offline **Ollama Vision AI** tagging (`http://127.0.0.1:11434`) to generate captions and searchable tags cached per server folder.
- **Export & Organization**
  - Export `.dff` to **`.obj + .mtl + .png`** (preserving the current viewport rotation!)
  - Export 3D viewport screenshots as `.png`
  - Persistent favorites (`S`), batch-copy favorites to a folder, per-model personal notes, custom tags, and recent folders
- **Performance**  
  Virtualized sidebar list (6,000+ files at 60 FPS), directional zero-drift arrow-key auto-scroll, `70 ms` arrow-key debounce, pre-lowercased search index, and parallel `rayon` indexing.

---

## Build & Run

Requirements: [Rust](https://rustup.rs/) (stable toolchain).

```bash
git clone https://github.com/muhammetdag/samp-cache-viewer.git
cd samp-cache-viewer
cargo build --release
```

Run:

```powershell
# Launch directly
.\target\release\samp-cache-viewer.exe

# Or pass a cache folder path
.\target\release\samp-cache-viewer.exe "C:\Users\<You>\Documents\GTA San Andreas User Files\SAMP\cache\127.0.0.1.7777"
```

---

## Keyboard Shortcuts / Kısayollar

| Key | Action |
| --- | --- |
| `Ctrl+O` | Open folder |
| `Ctrl+F` | Focus search bar |
| `↑` / `↓` (`J` / `K`) | Previous / next file (with auto-scroll & debounce) |
| `F` / `Home` | Frame / fit model in camera |
| `X` / `Y` / `Z` | Rotate model +90° |
| `0` | Reset model rotation to category default |
| `W` | Toggle wireframe mode |
| `T` | Toggle textures |
| `G` | Toggle grid |
| `B` | Toggle bounding box |
| `R` | Toggle turntable auto-rotate |
| `S` | Toggle favorite |

---

## Tests

```bash
cargo test
```

- `tests/core_tests.rs`: Unit tests for model classification, semantic & Turkish search, color analysis, software 3D rasterizer, and rotated OBJ/MTL export.
- `tests/real_cache_test.rs`: Integration test validating DFF/TXD parsing against a real SA-MP cache directory (skips gracefully if the directory is absent).

---

## License

MIT License — see [LICENSE](LICENSE).
