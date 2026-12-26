<p align="center">
  <img src="assets/logo.png" alt="SA-MP Cache Viewer Logo" width="128" />
</p>

<h1 align="center">SA-MP Cache Viewer</h1>

<p align="center">
  <strong>Pure-Rust DFF / TXD / IMG studio</strong> for GTA San Andreas and SA-MP.<br/>
  Browse, preview, search and export cache assets, edit IMG archives and the models inside them.
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="MIT License" /></a>
  <img src="https://img.shields.io/badge/language-Rust-orange.svg" alt="Rust" />
</p>

---

> **TR:** SA-MP cache klasörlerindeki `.dff` ve `.txd` dosyalarını 3D önizleme, otomatik doku eşleştirme, kategori filtresi ve yerel AI arama ile incelemek; `.img` arşivlerini ve içindeki modelleri düzenlemek için **saf Rust** ile yazılmış açık kaynak masaüstü uygulaması. Türkçe kullanım özeti [aşağıda](#türkçe-kullanım).

The interface is in Turkish; button names are given in *italics* below.

**Contents:** [Download](#download) · [Features](#features) · [Build & Run](#build--run) · [Editing a model](#editing-a-model) · [Türkçe kullanım](#türkçe-kullanım) · [Shortcuts](#keyboard-shortcuts--kısayollar) · [Limits](#limits) · [Project layout](#project-layout) · [Tests](#tests) · [Contributing](#contributing) · [License](#license)

---

## Download

Get `samp-cache-viewer.exe` from the [latest release](https://github.com/muhammetdag/samp-cache-viewer/releases/latest) and run it; there is nothing to install (64-bit Windows).

**TR:** [Son sürümden](https://github.com/muhammetdag/samp-cache-viewer/releases/latest) `samp-cache-viewer.exe` dosyasını indirip çalıştırman yeterli, kurulum gerekmez (64 bit Windows).

---

## Features

### Browse and preview

- **Folder-first workflow**: finds server folders under `Documents\GTA San Andreas User Files\SAMP\cache` by itself, or pick any folder with `Ctrl+O`.
- **Automatic DFF ↔ TXD matching**: parallel background indexing (`rayon`) pairs models with their texture archives and lists which models use a selected `.txd`. The TXD can also be chosen by hand.
- **3D OpenGL viewport (`glow`)**
  - Orbit (`Left drag`), pan (`Right / Middle / Shift+Left drag`), zoom (`Scroll`), fit (`F` / `Home`)
  - Automatic upright orientation, plus 90° rotation on `X` / `Y` / `Z`
  - Textured, solid, wireframe and normals modes; grid, axes, bounding box, turntable, backface culling, 5 studio backgrounds
  - Vehicles as in the game: shared textures from the game's `models\generic` folder (found automatically, or picked under *Ayarlar*), two selectable paint colours, all wheels, intact or damaged parts
- **TXD gallery**: thumbnail grid and a zoomable inspector with transparency checkerboard; single or batch PNG export.
- **Categories and local search**
  - Sorts models into skin, vehicle, weapon and object from their frame and texture names
  - Turkish / English synonyms: searching `fbi` also finds `fib`, `swat`, `police`, `vest`
  - Dominant-colour search (`siyah skin`, `kırmızı araç`)
  - Optional, offline **Ollama** vision tagging (`http://127.0.0.1:11434`)
- **Export and organization**: `.obj + .mtl + .png` export, viewport screenshots, favorites, notes, custom tags, recent folders.
- **Large folders**: virtualized list, built for folders with thousands of files.

### IMG archive editor (`VER2`: GTA San Andreas / SA-MP)

- Open an `.img` with `Ctrl+Shift+O`, drag & drop or the command line. Preview, matching, search and export work straight from the archive.
- Add, replace, extract, rename and delete entries; create new archives.
- Nothing is written until you save (`Ctrl+S`). The archive is rebuilt in a temporary file first, and the first save keeps the original as `<name>.img.bak`.

### Model editor (*Düzenle*, inside an open IMG archive)

- **Parts**: move, rotate, scale or delete a part together with its damaged / intact version; move wheel, light and other position dummies.
- **Materials**: colour, alpha, vehicle paint slot and texture name.
- **Regions** (*Bölge seç*): select triangles with a brush, a box or by surface, then move, rotate, scale, inflate, subdivide, delete or give them their own material. Soft falloff, left/right symmetry, seams stay closed.
- **Collision** (*Çarpışma*): see the invisible shape vehicles bump with; select, move, resize or delete its plates, boxes and spheres. *Burayı aç* clears the space below a hole you cut in the roof.
- Undo / redo per model. Everything an edit does not touch is written back byte for byte.

### RenderWare parser

Own `.dff` and `.txd` decoders without C/C++ RenderWare libraries. Texture formats: `DXT1`, `DXT3`, `DXT5`, `BGRA8888`, `BGRX8888`, `BGR888`, `R5G6B5`, `A1R5G5B5`, `A4R4G4B4`, `PAL4`, `PAL8`, `LUM8`.

---

## Build & Run

Requirements: a recent stable [Rust](https://rustup.rs/) toolchain. Developed and tested on Windows; other systems are untested.

```bash
git clone https://github.com/muhammetdag/samp-cache-viewer.git
cd samp-cache-viewer
cargo build --release
```

```powershell
# Launch directly
.\target\release\samp-cache-viewer.exe

# Or pass a cache folder
.\target\release\samp-cache-viewer.exe "C:\Users\<You>\Documents\GTA San Andreas User Files\SAMP\cache\127.0.0.1.7777"

# Or an IMG archive
.\target\release\samp-cache-viewer.exe "C:\Games\GTA San Andreas\SAMP\custom.img"
```

---

## Editing a model

1. Work on a **copy** of your archive. Close the game first.
2. Open the `.img`, pick a `.dff` and switch to the *Düzenle* tab.
3. Select a part in the list or in the 3D view, or press *Bölge seç* to work on some of its triangles.
4. Press `Ctrl+S` to write the archive.

**Standing inside a vehicle.** Deleting part of the roof only changes what you see; the collision model still blocks you.

1. Cut the hole with *Bölge seç*, then switch from *Görünen model* to *Çarpışma*.
2. Press *Açılacak yeri göster*. A purple box marks the opening found; drag its edges to resize it.
3. Press *Burayı aç*, then save. The plates above are cut and the spheres inside are removed; walls and rows of small spheres are added to keep the outside solid.

> [!WARNING]
> Edited files only change your own game. Other players keep seeing and colliding with the original model, and servers may treat modified files as cheating. Try edits on a local server first and ask the server's staff before using them online.

---

## Türkçe kullanım

1. Arşivinin bir **kopyasıyla** çalış, oyunu kapat.
2. `Ctrl+Shift+O` ile `.img` dosyasını aç, listeden bir `.dff` seç ve **Düzenle** sekmesine geç.
3. Parçayı listeden ya da 3D görüntüden seç. Parçanın yalnızca bir kısmını düzenlemek için **Bölge seç**'e bas.
4. `Ctrl+S` ile kaydet. İlk kayıtta asıl dosya `<ad>.img.bak` olarak saklanır.

**Aracın içine girebilmek için:** Çatıyı silmek yalnızca görüntüyü değiştirir, görünmez çarpışma modeli yerinde kalır.

1. Çatıyı **Bölge seç** ile kes, sonra **Çarpışma**'ya geç.
2. **Açılacak yeri göster**'e bas. Mor kutuyu kenarlarından çekerek büyütüp küçültebilirsin.
3. **Burayı aç**'a bas ve kaydet.

> [!WARNING]
> Değişiklikler yalnızca senin oyununda geçerlidir; diğer oyuncular modelin aslını görür. Sunucular değiştirilmiş dosyaları hile sayabilir. Önce yerel sunucuda dene, çevrim içi kullanmadan önce sunucu yetkililerine sor.

---

## Keyboard Shortcuts / Kısayollar

| Key | Action |
| --- | --- |
| `Ctrl+O` | Open folder |
| `Ctrl+Shift+O` | Open IMG archive |
| `Ctrl+S` / `Ctrl+Shift+S` | Save archive / save as |
| `Ctrl+A` | Select all listed archive entries |
| `F2` / `Delete` | Rename / delete the selected archive entries |
| `Ctrl+F` | Focus search bar |
| `↑` / `↓` (`K` / `J`) | Previous / next file |
| `F` / `Home` | Fit model in camera |
| `X` / `Y` / `Z` | Rotate model +90° |
| `0` | Reset model rotation |
| `W` / `T` | Toggle wireframe / textures |
| `G` / `B` | Toggle grid / bounding box |
| `R` | Toggle turntable |
| `S` | Toggle favorite |

In the *Düzenle* tab:

| Key | Action |
| --- | --- |
| `Ctrl+Z` / `Ctrl+Y` | Undo / redo a model edit |
| `Delete` / `Esc` | Delete / deselect the selected part, region or collision pieces |
| `Left drag` / `Ctrl+Left drag` | Region: select / unselect triangles (`Right drag` turns the camera) |
| `Click` / `Ctrl+Click` | Collision: select / add or remove a piece; clicking the same spot again picks the one behind |

---

## Limits

- GTA III / VC (`.dir` + `.img`) and GTA IV archives are not supported.
- Textures inside a `.txd` cannot be edited, and new shapes cannot be drawn from nothing.
- Collision does not follow edits of the visible model by itself.
- *Burayı aç* refuses an opening that would need more than 128 collision spheres; choose a smaller area.

---

## Project layout

| Path | Contents |
| --- | --- |
| `src/rw/` | RenderWare readers (`dff`, `txd`, `dxt`) |
| `src/rw/edit.rs`, `src/rw/edit/` | Lossless DFF writer; region and collision edits |
| `src/archive.rs` | IMG reading, editing and saving |
| `src/cache.rs`, `src/ai.rs` | Scanning, texture matching, categories and search |
| `src/game.rs`, `src/vehicle.rs` | Shared game textures, vehicle paint and parts |
| `src/renderer.rs`, `src/raster.rs` | OpenGL viewport and software thumbnails |
| `src/app.rs`, `src/app/` | User interface, archive editor and model editor |
| `src/export.rs`, `src/config.rs` | OBJ / PNG export and saved settings |

---

## Tests

```bash
cargo test --release
```

No game files are included or needed: tests that use real data are skipped unless you have it.

| Variable | Effect |
| --- | --- |
| `IMG_TEST_FILE` | Path of a real `.img` to check reading and every kind of model edit on. It is only read. |
| `SAMP_CACHE_DIR` | Cache folder for the parsing test. Without it, an installed SA-MP cache is used if there is one. |

---

## Contributing

Issues and pull requests are welcome. Please run `cargo test --release` before opening a pull request, and do not attach game files or other people's models; describing the file or its error message is enough.

---

## License

MIT License, see [LICENSE](LICENSE).

This is an unofficial fan project, not affiliated with Rockstar Games, Take-Two Interactive or the SA-MP team. It contains no game assets. Only edit and share models you have the right to use.
