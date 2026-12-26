//! Reads and writes GTA San Andreas / SA-MP `VER2` IMG archives.
//!
//! Layout: `"VER2"`, entry count (u32), then 32-byte records: start sector (u32),
//! sector count (u16), packed size (u16, normally 0), NUL-terminated name (24 bytes).
//! A sector is 2048 bytes.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

pub const SECTOR: u64 = 2048;
pub const MAX_NAME: usize = 23;
const HEADER: u64 = 8;
const RECORD: u64 = 32;

pub type Result<T> = std::result::Result<T, String>;

/// Where the bytes of a listed file live.
#[derive(Debug, Clone)]
pub enum Source {
    /// A loose file in a folder.
    Disk(PathBuf),
    /// A slice of an IMG archive on disk.
    Packed {
        archive: Arc<PackedFile>,
        offset: u64,
        len: u64,
    },
    /// Added or replaced in an open archive, not saved yet.
    Memory(Arc<Vec<u8>>),
}

/// An archive on disk, remembered as it was when opened.
#[derive(Debug)]
pub struct PackedFile {
    path: PathBuf,
    len: u64,
    modified: Option<SystemTime>,
}

impl PackedFile {
    /// Opens the archive, refusing if another program changed it since: offsets would be wrong.
    fn open(&self) -> Result<File> {
        let file = ctx(File::open(&self.path), "Arşiv açılamadı")?;
        let meta = ctx(file.metadata(), "Arşiv bilgisi okunamadı")?;
        if meta.len() != self.len || meta.modified().ok() != self.modified {
            return Err(
                "Arşiv başka bir program tarafından değiştirilmiş. Yeniden açman gerekiyor.".into(),
            );
        }
        Ok(file)
    }
}

impl Source {
    pub fn read(&self) -> Result<Vec<u8>> {
        match self {
            Source::Disk(path) => fs::read(path).map_err(|e| e.to_string()),
            Source::Memory(bytes) => Ok(bytes.to_vec()),
            Source::Packed {
                archive,
                offset,
                len,
            } => read_packed(&mut archive.open()?, *offset, *len),
        }
    }

    pub fn is_unsaved(&self) -> bool {
        matches!(self, Source::Memory(_))
    }
}

fn read_packed(file: &mut File, offset: u64, len: u64) -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    ctx(file.seek(SeekFrom::Start(offset)), "Okunamadı")?;
    ctx(file.take(len).read_to_end(&mut buf), "Okunamadı")?;
    // Some tools leave out the padding of the very last sector; more missing means lost data.
    if buf.len() as u64 + SECTOR <= len {
        return Err("Kayıt bozuk: verisi arşivin sonunu aşıyor.".into());
    }
    buf.resize(len as usize, 0);
    Ok(buf)
}

#[derive(Debug, Clone)]
pub struct Entry {
    /// Stays the same while the content does, across renames and saves.
    pub id: u64,
    pub name: String,
    pub sectors: u16,
    pub source: Source,
}

impl Entry {
    pub fn size(&self) -> u64 {
        self.sectors as u64 * SECTOR
    }
}

#[derive(Default)]
pub struct Archive {
    pub path: Option<PathBuf>,
    pub entries: Vec<Entry>,
    pub dirty: bool,
    packed: Option<Arc<PackedFile>>,
    next_id: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Imported {
    Added,
    Replaced,
}

fn ctx<T>(r: io::Result<T>, what: impl std::fmt::Display) -> Result<T> {
    r.map_err(|e| format!("{what}: {e}"))
}

pub fn is_archive_path(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("img"))
}

pub fn validate_name(name: &str) -> Result<()> {
    if name.is_empty() {
        return Err("Ad boş olamaz.".into());
    }
    if name.len() > MAX_NAME {
        return Err(format!(
            "\"{name}\" çok uzun: en fazla {MAX_NAME} karakter olabilir."
        ));
    }
    if !name.bytes().all(|b| b.is_ascii_graphic() || b == b' ')
        || name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|'])
    {
        return Err(format!(
            "\"{name}\" geçersiz karakter içeriyor (Türkçe harf kullanılamaz)."
        ));
    }
    Ok(())
}

/// Names inside an archive are untrusted: keeps extraction inside the chosen folder
/// and away from reserved device names.
pub fn safe_file_name(name: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|c| {
            if c.is_control() || r#"\/:*?"<>|"#.contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    out.truncate(out.trim_end_matches(['.', ' ']).len());
    let stem = out
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    let numbered = (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.chars().count() == 4;
    if out.is_empty() || numbered || ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str()) {
        out.insert(0, '_');
    }
    out
}

impl Archive {
    pub fn open(path: &Path) -> Result<Self> {
        let mut file = ctx(File::open(path), "Dosya açılamadı")?;
        let meta = ctx(file.metadata(), "Dosya bilgisi okunamadı")?;
        if meta.len() < HEADER {
            return Err("Dosya bir IMG arşivi olamayacak kadar küçük.".into());
        }
        let mut head = [0u8; HEADER as usize];
        ctx(file.read_exact(&mut head), "Başlık okunamadı")?;
        if &head[..4] != b"VER2" {
            return Err("Bu dosya San Andreas (VER2) IMG arşivi değil. \
                        GTA III/VC ve GTA IV arşivleri desteklenmiyor."
                .into());
        }
        let count = u32::from_le_bytes(head[4..8].try_into().unwrap()) as u64;
        if HEADER + count * RECORD > meta.len() {
            return Err(format!(
                "Arşiv bozuk: {count} kayıt bildiriyor ama dosya bunun için çok küçük."
            ));
        }
        let mut table = vec![0u8; (count * RECORD) as usize];
        ctx(file.read_exact(&mut table), "Kayıt tablosu okunamadı")?;

        let packed = Arc::new(PackedFile {
            path: path.to_path_buf(),
            len: meta.len(),
            modified: meta.modified().ok(),
        });
        let mut archive = Archive {
            path: Some(path.to_path_buf()),
            packed: Some(Arc::clone(&packed)),
            ..Default::default()
        };
        for r in table.chunks_exact(RECORD as usize) {
            let start = u32::from_le_bytes(r[0..4].try_into().unwrap()) as u64;
            let streaming = u16::from_le_bytes(r[4..6].try_into().unwrap());
            let packed_size = u16::from_le_bytes(r[6..8].try_into().unwrap());
            let raw = &r[8..32];
            let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
            // Latin-1: one char per byte, so names are written back unchanged.
            let name = raw[..end].iter().map(|&b| b as char).collect();
            let sectors = if packed_size != 0 { packed_size } else { streaming };
            let source = Source::Packed {
                archive: Arc::clone(&packed),
                offset: start * SECTOR,
                len: sectors as u64 * SECTOR,
            };
            archive.push(name, sectors, source);
        }
        Ok(archive)
    }

    fn new_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    fn push(&mut self, name: String, sectors: u16, source: Source) {
        let id = self.new_id();
        self.entries.push(Entry {
            id,
            name,
            sectors,
            source,
        });
    }

    pub fn get(&self, id: u64) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }

    pub fn total_size(&self) -> u64 {
        self.entries.iter().map(Entry::size).sum()
    }

    /// Target paths for extraction. Entries sharing a name do not overwrite each other.
    pub fn extract_plan(&self, ids: &HashSet<u64>, dir: &Path) -> Vec<(u64, PathBuf)> {
        let mut used = HashSet::new();
        let mut plan = Vec::new();
        for entry in self.entries.iter().filter(|e| ids.contains(&e.id)) {
            let base = safe_file_name(&entry.name);
            let mut name = base.clone();
            let mut n = 2;
            while !used.insert(name.to_lowercase()) {
                name = match base.rsplit_once('.') {
                    Some((stem, ext)) => format!("{stem}_{n}.{ext}"),
                    None => format!("{base}_{n}"),
                };
                n += 1;
            }
            plan.push((entry.id, dir.join(name)));
        }
        plan
    }

    pub fn extract(&self, plan: &[(u64, PathBuf)]) -> Result<usize> {
        for (done, (id, target)) in plan.iter().enumerate() {
            let entry = self.get(*id).ok_or("Kayıt bulunamadı.")?;
            entry
                .source
                .read()
                .map_err(|e| format!("{}: {e}", entry.name))
                .and_then(|data| ctx(fs::write(target, data), target.display()))
                .map_err(|e| format!("{e} ({done} dosya çıkarıldı)"))?;
        }
        Ok(plan.len())
    }

    /// Adds a file under its own name; an entry with that name is replaced.
    pub fn import(&mut self, path: &Path) -> Result<Imported> {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or("Dosya adı okunamadı.")?;
        validate_name(name)?;
        let bytes = read_for_import(path)?;
        self.import_bytes(name, bytes)
    }

    pub fn import_bytes(&mut self, name: &str, bytes: Vec<u8>) -> Result<Imported> {
        validate_name(name)?;
        let existing = self
            .entries
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case(name))
            .map(|e| e.id);
        if let Some(id) = existing {
            self.replace_bytes(id, bytes)?;
            return Ok(Imported::Replaced);
        }
        let sectors = sectors_for(name, bytes.len() as u64)?;
        self.push(name.to_string(), sectors, Source::Memory(Arc::new(bytes)));
        self.dirty = true;
        Ok(Imported::Added)
    }

    /// Replaces the content of an entry, keeping its name.
    pub fn replace(&mut self, id: u64, path: &Path) -> Result<()> {
        let bytes = read_for_import(path)?;
        self.replace_bytes(id, bytes)
    }

    /// Stores an edited version of an entry. It keeps its id: it is still the same file.
    pub fn set_content(&mut self, id: u64, bytes: Arc<Vec<u8>>) -> Result<()> {
        let entry = self
            .entries
            .iter_mut()
            .find(|e| e.id == id)
            .ok_or("Kayıt bulunamadı.")?;
        entry.sectors = sectors_for(&entry.name, bytes.len() as u64)?;
        entry.source = Source::Memory(bytes);
        self.dirty = true;
        Ok(())
    }

    fn replace_bytes(&mut self, id: u64, bytes: Vec<u8>) -> Result<()> {
        let fresh = self.new_id();
        let entry = self
            .entries
            .iter_mut()
            .find(|e| e.id == id)
            .ok_or("Kayıt bulunamadı.")?;
        entry.sectors = sectors_for(&entry.name, bytes.len() as u64)?;
        entry.source = Source::Memory(Arc::new(bytes));
        entry.id = fresh;
        self.dirty = true;
        Ok(())
    }

    pub fn rename(&mut self, id: u64, name: &str) -> Result<()> {
        validate_name(name)?;
        if self
            .entries
            .iter()
            .any(|e| e.id != id && e.name.eq_ignore_ascii_case(name))
        {
            return Err(format!("\"{name}\" adında bir kayıt zaten var."));
        }
        let entry = self
            .entries
            .iter_mut()
            .find(|e| e.id == id)
            .ok_or("Kayıt bulunamadı.")?;
        if entry.name != name {
            entry.name = name.to_string();
            self.dirty = true;
        }
        Ok(())
    }

    pub fn remove(&mut self, ids: &HashSet<u64>) -> usize {
        let before = self.entries.len();
        self.entries.retain(|e| !ids.contains(&e.id));
        let removed = before - self.entries.len();
        self.dirty |= removed > 0;
        removed
    }

    /// Rebuilds the archive. It is written next to the target first and only takes its place
    /// when complete. The first overwrite keeps the original as `.bak`; its path is returned.
    /// Entry ids and order do not change.
    pub fn save(&mut self, target: &Path) -> Result<Option<PathBuf>> {
        let mut tmp = target.as_os_str().to_owned();
        tmp.push(format!(".{}.tmp", std::process::id()));
        let tmp = PathBuf::from(tmp);
        let result = self.write_to(&tmp).and_then(|()| {
            let backup = make_backup(target)?;
            ctx(
                replace_file(&tmp, target),
                "Arşivin üzerine yazılamadı (oyun veya başka bir program açık olabilir)",
            )?;
            Ok(backup)
        });
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        let backup = result?;
        let mut fresh = Self::open(target)?;
        for (new, old) in fresh.entries.iter_mut().zip(&self.entries) {
            new.id = old.id;
        }
        fresh.next_id = self.next_id;
        *self = fresh;
        Ok(backup)
    }

    fn write_to(&self, tmp: &Path) -> Result<()> {
        let mut original = match &self.packed {
            Some(p) => Some(p.open()?),
            None => None,
        };
        let out = ctx(File::create_new(tmp), "Geçici dosya oluşturulamadı")?;
        let mut w = BufWriter::with_capacity(1 << 20, out);
        let table_len = HEADER + self.entries.len() as u64 * RECORD;
        let table_sectors = table_len.div_ceil(SECTOR);
        let mut sector = table_sectors;

        let mut table = Vec::with_capacity((table_sectors * SECTOR) as usize);
        table.extend_from_slice(b"VER2");
        table.extend_from_slice(&(self.entries.len() as u32).to_le_bytes());
        for e in &self.entries {
            let start = u32::try_from(sector).map_err(|_| "Arşiv çok büyük.")?;
            table.extend_from_slice(&start.to_le_bytes());
            table.extend_from_slice(&e.sectors.to_le_bytes());
            table.extend_from_slice(&0u16.to_le_bytes());
            let mut name = [0u8; 24];
            for (slot, c) in name.iter_mut().zip(e.name.chars()) {
                *slot = c as u8;
            }
            table.extend_from_slice(&name);
            sector += e.sectors as u64;
        }
        table.resize((table_sectors * SECTOR) as usize, 0);

        let write = "Arşiv yazılamadı";
        ctx(w.write_all(&table), write)?;
        for e in &self.entries {
            // One handle for the whole archive instead of reopening it per entry.
            let mut data = match (&e.source, &mut original) {
                (Source::Packed { offset, len, .. }, Some(file)) => read_packed(file, *offset, *len),
                (other, _) => other.read(),
            }
            .map_err(|err| format!("{}: {err}", e.name))?;
            data.resize(e.size() as usize, 0);
            ctx(w.write_all(&data), write)?;
        }
        let file = w.into_inner().map_err(|e| format!("{write}: {e}"))?;
        ctx(file.sync_all(), write)
    }
}

fn sectors_for(name: &str, len: u64) -> Result<u16> {
    if len == 0 {
        return Err(format!("\"{name}\" boş bir dosya."));
    }
    u16::try_from(len.div_ceil(SECTOR))
        .map_err(|_| format!("\"{name}\" çok büyük: bir kayıt en fazla 128 MB olabilir."))
}

fn read_for_import(path: &Path) -> Result<Vec<u8>> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    // Checked before reading so a huge file is never pulled into memory.
    sectors_for(&name, ctx(fs::metadata(path), &name)?.len())?;
    ctx(fs::read(path), &name)
}

/// Our own preview threads may hold the archive open for a moment.
fn replace_file(from: &Path, to: &Path) -> io::Result<()> {
    for _ in 0..10 {
        if fs::rename(from, to).is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    fs::rename(from, to)
}

fn make_backup(target: &Path) -> Result<Option<PathBuf>> {
    let mut bak = target.as_os_str().to_owned();
    bak.push(".bak");
    let bak = PathBuf::from(bak);
    if !target.exists() || bak.exists() {
        return Ok(None);
    }
    if let Err(e) = fs::copy(target, &bak) {
        let _ = fs::remove_file(&bak);
        return Err(format!("Yedek alınamadı, arşive dokunulmadı: {e}"));
    }
    Ok(Some(bak))
}
