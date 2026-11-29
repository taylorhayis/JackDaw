//! Instrument packs and the shortlist the track picker uses.
//!
//! Built-in sounds are always available. The three SoundFont packs named in
//! the readme are downloaded into the user's data folder, then ticked onto
//! the shortlist. Playback reads the loaded fonts from `FontShelf`.

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use rustysynth::{SoundFont, Synthesizer, SynthesizerSettings};

use crate::song::{Instrument, Song, SoundPatch};
use crate::synth::{Owner, Voice};

pub type FontShelf = Arc<Mutex<std::collections::HashMap<String, Arc<SoundFont>>>>;

pub fn empty_shelf() -> FontShelf {
    Arc::new(Mutex::new(std::collections::HashMap::new()))
}

#[derive(Clone, Debug)]
pub struct ListedPreset {
    pub name: String,
    pub bank: i32,
    pub preset: i32,
}

/// A General MIDI family, so pianos sit together no matter which pack they came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Piano,
    Mallets,
    Organ,
    Guitar,
    Bass,
    Strings,
    Ensemble,
    Brass,
    Woodwind,
    Synth,
    Pad,
    Drums,
    Other,
}

impl Family {
    pub const ALL: [Family; 13] = [
        Family::Piano,
        Family::Mallets,
        Family::Organ,
        Family::Guitar,
        Family::Bass,
        Family::Strings,
        Family::Ensemble,
        Family::Brass,
        Family::Woodwind,
        Family::Synth,
        Family::Pad,
        Family::Drums,
        Family::Other,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Family::Piano => "Piano",
            Family::Mallets => "Mallets",
            Family::Organ => "Organ",
            Family::Guitar => "Guitar",
            Family::Bass => "Bass",
            Family::Strings => "Strings",
            Family::Ensemble => "Ensemble",
            Family::Brass => "Brass",
            Family::Woodwind => "Woodwind",
            Family::Synth => "Synth",
            Family::Pad => "Pad",
            Family::Drums => "Drums",
            Family::Other => "Other",
        }
    }

    pub fn from_preset(bank: i32, preset: i32) -> Self {
        if bank >= 128 {
            return Family::Drums;
        }
        match preset.clamp(0, 127) / 8 {
            0 => Family::Piano,
            1 => Family::Mallets,
            2 => Family::Organ,
            3 => Family::Guitar,
            4 => Family::Bass,
            5 => Family::Strings,
            6 => Family::Ensemble,
            7 => Family::Brass,
            8 | 9 => Family::Woodwind,
            10 => Family::Synth,
            11 => Family::Pad,
            _ => Family::Other,
        }
    }

    pub fn from_builtin(instrument: Instrument) -> Self {
        match instrument {
            Instrument::Piano | Instrument::ElectricPiano => Family::Piano,
            Instrument::Marimba | Instrument::Bell => Family::Mallets,
            Instrument::Organ => Family::Organ,
            Instrument::Bass => Family::Bass,
            Instrument::Flute => Family::Woodwind,
            Instrument::Lead => Family::Synth,
            Instrument::Pad => Family::Pad,
            Instrument::Drums => Family::Drums,
        }
    }
}

pub enum PackStatus {
    Missing,
    /// The file is on disk and has not been read yet.
    Cached,
    Downloading {
        got: Arc<AtomicU64>,
        total: Arc<AtomicU64>,
    },
    Loading,
    Ready,
    Error(String),
}

pub struct Pack {
    pub id: &'static str,
    pub name: &'static str,
    pub detail: &'static str,
    pub status: PackStatus,
    pub presets: Vec<ListedPreset>,
}

enum Source {
    Sf2(&'static str),
    Zip(&'static str),
    Deb(&'static str),
}

struct PackSpec {
    id: &'static str,
    name: &'static str,
    short: &'static str,
    detail: &'static str,
    source: Source,
}

const PACKS: &[PackSpec] = &[
    PackSpec {
        id: "fluid-r3",
        name: "FluidR3 GM",
        short: "FluidR3",
        detail: "The usual free General MIDI bank, from Debian's fluid-soundfont. About 120 MB.",
        source: Source::Deb(
            "https://ftp.debian.org/debian/pool/main/f/fluid-soundfont/fluid-soundfont-gm_3.1-5.3_all.deb",
        ),
    },
    PackSpec {
        id: "musescore-general",
        name: "MuseScore General",
        short: "MuseScore",
        detail: "MuseScore's General MIDI bank. About 210 MB.",
        source: Source::Sf2(
            "https://ftp.osuosl.org/pub/musescore/soundfont/MuseScore_General/MuseScore_General.sf2",
        ),
    },
    PackSpec {
        id: "general-user",
        name: "GeneralUser GS",
        short: "GeneralUser",
        detail: "A smaller General MIDI set by S. Christian Collins. About 30 MB.",
        source: Source::Zip(
            "https://github.com/ropensci/fluidsynth/releases/download/generaluser-gs-v1.471/generaluser-gs-v1.471.zip",
        ),
    },
];

enum Event {
    Ready {
        id: String,
        font: Arc<SoundFont>,
        presets: Vec<ListedPreset>,
    },
    Failed {
        id: String,
        message: String,
    },
    Preview(Vec<f32>),
}

pub struct Library {
    pub open: bool,
    pub filter: String,
    /// Pack libraries on the left, instead of instrument categories.
    pub by_pack: bool,
    /// `None` is every category.
    pub family: Option<Family>,
    /// `0` is every pack, `1` is the built-in sounds, then one per pack.
    pub pack_focus: u8,
    pub builtins: [bool; 10],
    pub patches: Vec<SoundPatch>,
    pub packs: Vec<Pack>,
    shelf: FontShelf,
    tx: Sender<Event>,
    rx: Receiver<Event>,
}

impl Library {
    pub fn new(shelf: FontShelf) -> Self {
        let (tx, rx) = mpsc::channel();
        let (builtins, patches) = load_shortlist();
        let packs = PACKS
            .iter()
            .map(|spec| Pack {
                id: spec.id,
                name: spec.name,
                detail: spec.detail,
                status: if sf2_path(spec.id).is_file() {
                    PackStatus::Cached
                } else {
                    PackStatus::Missing
                },
                presets: Vec::new(),
            })
            .collect();
        Self {
            open: false,
            filter: String::new(),
            by_pack: false,
            family: None,
            pack_focus: 0,
            builtins,
            patches,
            packs,
            shelf,
            tx,
            rx,
        }
    }

    /// Finished previews are returned so the window can play them.
    pub fn poll(&mut self, song: &Song) -> Vec<Vec<f32>> {
        self.refresh_presence();
        self.ensure(song);
        let mut previews = Vec::new();
        while let Ok(event) = self.rx.try_recv() {
            match event {
                Event::Ready { id, font, presets } => {
                    if let Ok(mut shelf) = self.shelf.lock() {
                        shelf.insert(id.clone(), font);
                    }
                    if let Some(pack) = self.packs.iter_mut().find(|pack| pack.id == id) {
                        pack.presets = presets;
                        pack.status = PackStatus::Ready;
                    }
                }
                Event::Failed { id, message } => {
                    if let Some(pack) = self.packs.iter_mut().find(|pack| pack.id == id) {
                        pack.status = PackStatus::Error(message);
                    }
                }
                Event::Preview(samples) => previews.push(samples),
            }
        }
        previews
    }

    pub fn builtin_on(&self, index: usize) -> bool {
        self.builtins.get(index).copied().unwrap_or(true)
    }

    pub fn set_builtin(&mut self, index: usize, on: bool) {
        if let Some(slot) = self.builtins.get_mut(index) {
            *slot = on;
            self.save_shortlist();
        }
    }

    pub fn patch_on(&self, pack: &str, bank: i32, preset: i32) -> bool {
        self.patches
            .iter()
            .any(|patch| patch.pack == pack && patch.bank == bank && patch.preset == preset)
    }

    pub fn set_patch(&mut self, patch: SoundPatch, on: bool) {
        self.patches
            .retain(|have| !same_patch(have, &patch));
        if on {
            self.patches.push(patch);
        }
        self.save_shortlist();
    }

    /// Tick or clear a whole set of visible sounds, then save once.
    pub fn set_visible(&mut self, on: bool, builtins: &[usize], patches: &[SoundPatch]) {
        for index in builtins {
            if let Some(slot) = self.builtins.get_mut(*index) {
                *slot = on;
            }
        }
        if on {
            for patch in patches {
                if !self.patch_on(&patch.pack, patch.bank, patch.preset) {
                    self.patches.push(patch.clone());
                }
            }
        } else {
            self.patches
                .retain(|have| !patches.iter().any(|patch| same_patch(have, patch)));
        }
        self.save_shortlist();
    }

    pub fn shortlist_count(&self) -> usize {
        self.builtins.iter().filter(|on| **on).count() + self.patches.len()
    }

    pub fn downloading(&self) -> bool {
        self.packs
            .iter()
            .any(|pack| matches!(pack.status, PackStatus::Downloading { .. }))
    }

    pub fn listen_builtin(&self, instrument: Instrument, sample_rate: f32) {
        let tx = self.tx.clone();
        thread::spawn(move || {
            let _ = tx.send(Event::Preview(render_builtin(instrument, sample_rate)));
        });
    }

    pub fn listen_preset(&self, pack: &str, item: &ListedPreset, sample_rate: f32) {
        let Some(font) = self
            .shelf
            .lock()
            .ok()
            .and_then(|shelf| shelf.get(pack).cloned())
        else {
            return;
        };
        let bank = item.bank;
        let preset = item.preset;
        let tx = self.tx.clone();
        thread::spawn(move || {
            let _ = tx.send(Event::Preview(render_font(&font, bank, preset, sample_rate)));
        });
    }

    pub fn begin_download(&mut self, id: &str) {
        if self.downloading() {
            return;
        }
        let Some(spec_index) = PACKS.iter().position(|spec| spec.id == id) else {
            return;
        };
        let Some(pack) = self.packs.iter_mut().find(|pack| pack.id == id) else {
            return;
        };
        if matches!(
            pack.status,
            PackStatus::Downloading { .. } | PackStatus::Loading
        ) {
            return;
        }
        let got = Arc::new(AtomicU64::new(0));
        let total = Arc::new(AtomicU64::new(0));
        pack.status = PackStatus::Downloading {
            got: Arc::clone(&got),
            total: Arc::clone(&total),
        };
        pack.presets.clear();
        let tx = self.tx.clone();
        thread::spawn(move || {
            let spec = &PACKS[spec_index];
            let event = match install(spec, &got, &total) {
                Ok((font, presets)) => Event::Ready {
                    id: spec.id.to_string(),
                    font,
                    presets,
                },
                Err(message) => Event::Failed {
                    id: spec.id.to_string(),
                    message,
                },
            };
            let _ = tx.send(event);
        });
    }

    fn refresh_presence(&mut self) {
        for pack in &mut self.packs {
            let exists = sf2_path(pack.id).is_file();
            match &pack.status {
                PackStatus::Missing if exists => pack.status = PackStatus::Cached,
                PackStatus::Cached if !exists => pack.status = PackStatus::Missing,
                PackStatus::Ready if !exists => {
                    pack.status = PackStatus::Missing;
                    pack.presets.clear();
                    if let Ok(mut shelf) = self.shelf.lock() {
                        shelf.remove(pack.id);
                    }
                }
                _ => {}
            }
        }
    }

    fn ensure(&mut self, song: &Song) {
        let mut wanted = Vec::new();
        if self.open {
            for pack in &self.packs {
                wanted.push(pack.id);
            }
        }
        for patch in &self.patches {
            if let Some(pack) = self.packs.iter().find(|pack| pack.id == patch.pack) {
                wanted.push(pack.id);
            }
        }
        for track in song.tracks.iter().chain(
            song.sections
                .iter()
                .flat_map(|section| section.tracks.iter()),
        ) {
            if let Some(patch) = &track.patch {
                if let Some(pack) = self.packs.iter().find(|pack| pack.id == patch.pack) {
                    wanted.push(pack.id);
                }
            }
        }
        wanted.sort_unstable();
        wanted.dedup();
        for id in wanted {
            self.begin_load(id);
        }
    }

    fn begin_load(&mut self, id: &'static str) {
        let Some(pack) = self.packs.iter_mut().find(|pack| pack.id == id) else {
            return;
        };
        if !matches!(pack.status, PackStatus::Cached) {
            return;
        }
        if !sf2_path(id).is_file() {
            pack.status = PackStatus::Missing;
            return;
        }
        pack.status = PackStatus::Loading;
        let tx = self.tx.clone();
        let path = sf2_path(id);
        thread::spawn(move || {
            let event = match load_font(&path) {
                Ok((font, presets)) => Event::Ready {
                    id: id.to_string(),
                    font,
                    presets,
                },
                Err(message) => Event::Failed {
                    id: id.to_string(),
                    message,
                },
            };
            let _ = tx.send(event);
        });
    }

    fn save_shortlist(&self) {
        let file = ShortlistFile {
            builtins: self.builtins.to_vec(),
            patches: self.patches.clone(),
        };
        let Ok(text) = serde_json::to_string_pretty(&file) else {
            return;
        };
        let dir = data_dir();
        let _ = fs::create_dir_all(&dir);
        let _ = fs::write(dir.join("shortlist.json"), text);
    }
}

pub fn pack_name(id: &str) -> &str {
    PACKS
        .iter()
        .find(|spec| spec.id == id)
        .map(|spec| spec.short)
        .unwrap_or("Sound")
}

/// Sampled notes arrive much quieter than the built-in voices. This brings a
/// typical GeneralUser note up beside the piano. The output is still limited
/// by the same soft clip as everything else.
pub const SOUND_GAIN: f32 = 1.5;

pub fn program_synth(synth: &mut Synthesizer, bank: i32, preset: i32) {
    synth.set_master_volume(1.0);
    let drums = bank >= 128;
    let channel = if drums { 9 } else { 0 };
    let bank_cc = if drums { 0 } else { bank.clamp(0, 127) };
    synth.process_midi_message(channel, 0xB0, 0, bank_cc);
    synth.process_midi_message(channel, 0xB0, 7, 127);
    synth.process_midi_message(channel, 0xC0, preset.clamp(0, 127), 0);
}

fn same_patch(a: &SoundPatch, b: &SoundPatch) -> bool {
    a.pack == b.pack && a.bank == b.bank && a.preset == b.preset
}

#[derive(serde::Serialize, serde::Deserialize)]
struct ShortlistFile {
    builtins: Vec<bool>,
    patches: Vec<SoundPatch>,
}

fn data_dir() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
        if !xdg.is_empty() {
            return PathBuf::from(xdg).join("jackdaw");
        }
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join(".local/share/jackdaw")
}

fn sf2_path(id: &str) -> PathBuf {
    data_dir().join("soundfonts").join(format!("{id}.sf2"))
}

fn load_shortlist() -> ([bool; 10], Vec<SoundPatch>) {
    let mut builtins = [true; 10];
    let Ok(text) = fs::read_to_string(data_dir().join("shortlist.json")) else {
        return (builtins, Vec::new());
    };
    let Ok(file) = serde_json::from_str::<ShortlistFile>(&text) else {
        return (builtins, Vec::new());
    };
    for (index, on) in file.builtins.iter().enumerate() {
        if let Some(slot) = builtins.get_mut(index) {
            *slot = *on;
        }
    }
    (builtins, file.patches)
}

fn install(
    spec: &PackSpec,
    got: &AtomicU64,
    total: &AtomicU64,
) -> Result<(Arc<SoundFont>, Vec<ListedPreset>), String> {
    let dir = data_dir().join("soundfonts");
    fs::create_dir_all(&dir).map_err(|err| format!("Could not create the sound folder ({err})."))?;
    let part = dir.join(format!("{}.part", spec.id));
    let dest = dir.join(format!("{}.sf2", spec.id));
    let _ = fs::remove_file(&part);
    let url = match spec.source {
        Source::Sf2(url) | Source::Zip(url) | Source::Deb(url) => url,
    };
    download(url, &part, got, total)?;
    let extracted = match spec.source {
        Source::Sf2(_) => fs::rename(&part, &dest).map_err(|err| err.to_string()),
        Source::Zip(_) => extract_zip(&part, &dest),
        Source::Deb(_) => extract_deb(&part, &dest),
    };
    if !matches!(spec.source, Source::Sf2(_)) {
        let _ = fs::remove_file(&part);
    }
    extracted?;
    match load_font(&dest) {
        Ok(loaded) => Ok(loaded),
        Err(err) => {
            let _ = fs::remove_file(&dest);
            Err(err)
        }
    }
}

fn download(url: &str, dest: &Path, got: &AtomicU64, total: &AtomicU64) -> Result<(), String> {
    let config = ureq::Agent::config_builder()
        .timeout_per_read(Some(Duration::from_secs(60)))
        .build();
    let agent: ureq::Agent = config.into();
    let mut response = agent
        .get(url)
        .header("user-agent", "JackDaw/0.1")
        .call()
        .map_err(|err| format!("Download failed: {err}"))?;
    if !response.status().is_success() {
        return Err(format!("Download failed ({}).", response.status()));
    }
    if let Some(len) = response.body().content_length() {
        total.store(len, Ordering::Relaxed);
    }
    let mut reader = response.body_mut().as_reader();
    let mut file = File::create(dest).map_err(|err| format!("Could not save the download ({err})."))?;
    let mut buf = [0u8; 64 * 1024];
    loop {
        let read = reader
            .read(&mut buf)
            .map_err(|err| format!("Download failed: {err}"))?;
        if read == 0 {
            break;
        }
        file.write_all(&buf[..read])
            .map_err(|err| format!("Could not save the download ({err})."))?;
        got.fetch_add(read as u64, Ordering::Relaxed);
    }
    Ok(())
}

fn extract_zip(zip_path: &Path, dest: &Path) -> Result<(), String> {
    let file = File::open(zip_path).map_err(|err| err.to_string())?;
    let mut archive = zip::ZipArchive::new(file).map_err(|err| format!("Could not open the pack ({err})."))?;
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|err| format!("Could not read the pack ({err})."))?;
        let name = entry
            .name()
            .unwrap_or_default()
            .to_string();
        if !name.to_ascii_lowercase().ends_with(".sf2") || name.contains("__MACOSX") {
            continue;
        }
        let mut out = File::create(dest).map_err(|err| err.to_string())?;
        std::io::copy(&mut entry, &mut out).map_err(|err| format!("Could not unpack the pack ({err})."))?;
        return Ok(());
    }
    Err("The download did not contain a soundfont.".to_string())
}

fn extract_deb(deb: &Path, dest: &Path) -> Result<(), String> {
    let dir = dest.with_extension("unpack");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    let unpacked = unpack_deb_soundfont(deb, &dir);
    let outcome = match unpacked {
        Ok(found) => fs::copy(&found, dest).map(|_| ()).map_err(|err| err.to_string()),
        Err(err) => Err(err),
    };
    let _ = fs::remove_dir_all(&dir);
    outcome
}

/// A Debian package is an `ar` archive. FluidR3 ships as `data.tar.xz`, and the
/// Flatpak runtime has no `dpkg-deb`, so this reads that archive directly.
fn unpack_deb_soundfont(deb: &Path, dir: &Path) -> Result<PathBuf, String> {
    let mut file = File::open(deb).map_err(|err| err.to_string())?;
    let member = data_archive_member(&mut file)?;
    file.seek(SeekFrom::Start(member.offset))
        .map_err(|err| err.to_string())?;
    let compressed = file.take(member.size);
    let decoded = decode_data_archive(&member.name, compressed)?;
    let mut archive = tar::Archive::new(std::io::BufReader::new(decoded));
    let mut best: Option<(u64, PathBuf)> = None;
    let entries = archive
        .entries()
        .map_err(|err| format!("Could not unpack FluidR3 ({err})."))?;
    for (index, entry) in entries.enumerate() {
        let mut entry = entry.map_err(|err| format!("Could not unpack FluidR3 ({err})."))?;
        let path = entry
            .path()
            .map_err(|err| format!("Could not unpack FluidR3 ({err})."))?;
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        if !name.ends_with(".sf2") {
            continue;
        }
        let scratch = dir.join(format!("{index}.sf2"));
        let mut out = File::create(&scratch).map_err(|err| err.to_string())?;
        let copied = std::io::copy(&mut entry, &mut out)
            .map_err(|err| format!("Could not unpack FluidR3 ({err})."))?;
        let replace = copied > best.as_ref().map(|(len, _)| *len).unwrap_or(0);
        if replace {
            if let Some((_, previous)) = best.take() {
                let _ = fs::remove_file(previous);
            }
            best = Some((copied, scratch));
        } else {
            let _ = fs::remove_file(scratch);
        }
    }
    best.map(|(_, path)| path)
        .ok_or_else(|| "The FluidR3 package did not contain a soundfont.".to_string())
}

struct ArchiveMember {
    name: String,
    size: u64,
    offset: u64,
}

fn data_archive_member(file: &mut File) -> Result<ArchiveMember, String> {
    let mut magic = [0u8; 8];
    file.read_exact(&mut magic)
        .map_err(|_| "This download is not a Debian package.".to_string())?;
    if &magic != b"!<arch>\n" {
        return Err("This download is not a Debian package.".to_string());
    }
    loop {
        let mut header = [0u8; 60];
        let mut filled = 0;
        while filled < header.len() {
            match file.read(&mut header[filled..]) {
                Ok(0) if filled == 0 => {
                    return Err("The FluidR3 package did not contain its data archive.".to_string());
                }
                Ok(0) => return Err("This Debian package is damaged.".to_string()),
                Ok(read) => filled += read,
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(err) => return Err(err.to_string()),
            }
        }
        if &header[58..60] != b"`\n" {
            return Err("This Debian package is damaged.".to_string());
        }
        let name = String::from_utf8_lossy(&header[..16])
            .trim()
            .trim_end_matches('/')
            .to_string();
        let size = String::from_utf8_lossy(&header[48..58])
            .trim()
            .parse::<u64>()
            .map_err(|_| "This Debian package is damaged.".to_string())?;
        let offset = file.stream_position().map_err(|err| err.to_string())?;
        if name.starts_with("data.tar") {
            return Ok(ArchiveMember { name, size, offset });
        }
        let step = size + (size % 2);
        file.seek(SeekFrom::Current(step as i64))
            .map_err(|_| "This Debian package is damaged.".to_string())?;
    }
}

fn decode_data_archive<'a>(name: &str, reader: impl Read + 'a) -> Result<Box<dyn Read + 'a>, String> {
    if name.ends_with(".xz") {
        Ok(Box::new(lzma_rust2::XzReader::new(reader, false)))
    } else if name.ends_with(".gz") {
        Ok(Box::new(flate2::read::GzDecoder::new(reader)))
    } else if name.ends_with(".tar") {
        Ok(Box::new(reader))
    } else {
        Err(format!("JackDaw cannot unpack {name}."))
    }
}

fn load_font(path: &Path) -> Result<(Arc<SoundFont>, Vec<ListedPreset>), String> {
    let mut file = File::open(path).map_err(|err| format!("Could not open the sound pack ({err})."))?;
    let font = Arc::new(
        SoundFont::new(&mut file).map_err(|err| format!("Could not read this sound pack ({err})."))?,
    );
    let mut presets = Vec::new();
    for preset in font.get_presets() {
        let name = preset.get_name().trim();
        if name.is_empty() || name.eq_ignore_ascii_case("EOI") {
            continue;
        }
        presets.push(ListedPreset {
            name: name.to_string(),
            bank: preset.get_bank_number(),
            preset: preset.get_patch_number(),
        });
    }
    presets.sort_by(|a, b| {
        (a.bank, a.preset, a.name.as_str()).cmp(&(b.bank, b.preset, b.name.as_str()))
    });
    if presets.is_empty() {
        return Err("This sound pack has no instruments.".to_string());
    }
    Ok((font, presets))
}

struct Hit {
    pitch: u8,
    on: usize,
    off: usize,
}

fn phrase(drums: bool, sample_rate: f32) -> (Vec<Hit>, usize) {
    let specs: &[(u8, f32, f32)] = if drums {
        &[
            (36, 0.0, 0.2),
            (42, 0.24, 0.12),
            (38, 0.48, 0.2),
            (42, 0.72, 0.12),
            (36, 0.96, 0.28),
        ]
    } else {
        &[
            (60, 0.0, 0.42),
            (64, 0.32, 0.42),
            (67, 0.64, 0.5),
            (72, 0.96, 0.7),
        ]
    };
    let total = (1.9 * sample_rate) as usize;
    let hits = specs
        .iter()
        .map(|(pitch, start, duration)| Hit {
            pitch: *pitch,
            on: (start * sample_rate) as usize,
            off: ((start + duration) * sample_rate) as usize,
        })
        .collect();
    (hits, total)
}

pub fn render_builtin(instrument: Instrument, sample_rate: f32) -> Vec<f32> {
    let sr = sample_rate.clamp(16_000.0, 192_000.0);
    let (hits, total) = phrase(instrument.is_drums(), sr);
    let mut voices: Vec<Option<Voice>> = hits.iter().map(|_| None).collect();
    let mut samples = Vec::with_capacity(total);
    for frame in 0..total {
        for (index, hit) in hits.iter().enumerate() {
            if frame == hit.on {
                voices[index] = Some(Voice::trigger(
                    instrument,
                    hit.pitch,
                    100,
                    sr,
                    0,
                    index as u64,
                    Owner::Live,
                    0.0,
                ));
            }
            if frame == hit.off {
                if let Some(voice) = voices[index].as_mut() {
                    voice.release();
                }
            }
        }
        let mut sample = 0.0;
        for voice in voices.iter_mut().flatten() {
            sample += voice.sample(sr);
        }
        samples.push(sample);
    }
    samples
}

fn render_font(font: &Arc<SoundFont>, bank: i32, preset: i32, sample_rate: f32) -> Vec<f32> {
    let sr = sample_rate.clamp(16_000.0, 192_000.0);
    let settings = SynthesizerSettings::new(sr.round() as i32);
    let Ok(mut synth) = Synthesizer::new(font, &settings) else {
        return Vec::new();
    };
    program_synth(&mut synth, bank, preset);
    let channel = if bank >= 128 { 9 } else { 0 };
    let (hits, total) = phrase(bank >= 128, sr);
    let mut samples = Vec::with_capacity(total);
    for frame in 0..total {
        for hit in &hits {
            if frame == hit.on {
                synth.note_on(channel, hit.pitch as i32, 100);
            }
            if frame == hit.off {
                synth.note_off(channel, hit.pitch as i32);
            }
        }
        let mut left = [0.0];
        let mut right = [0.0];
        synth.render(&mut left, &mut right);
        samples.push((left[0] + right[0]) * SOUND_GAIN);
    }
    samples
}

pub fn megabytes(bytes: u64) -> String {
    format!("{:.0} MB", bytes as f64 / 1_048_576.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_builtin_preview_is_a_short_phrase() {
        let samples = render_builtin(Instrument::Piano, 44_100.0);
        assert!(samples.len() > 40_000);
        assert!(samples.iter().any(|sample| sample.abs() > 0.01));
    }

    #[test]
    fn a_deb_unpacks_its_largest_soundfont_without_dpkg() {
        let dir = std::env::temp_dir().join(format!("jackdaw-deb-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let deb = dir.join("pack.deb");
        let dest = dir.join("out.sf2");
        let body = b"RIFF-bigger-sf2";
        write_fake_deb(&deb, "data.tar.xz", &xz_of(tar_with_soundfonts(b"tiny", body)));
        extract_deb(&deb, &dest).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), body);
        write_fake_deb(&deb, "data.tar.gz", &gz_of(tar_with_soundfonts(b"tiny", body)));
        extract_deb(&deb, &dest).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), body);
        let _ = fs::remove_dir_all(&dir);
    }

    fn tar_with_soundfonts(small: &[u8], large: &[u8]) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        append_sf2(&mut builder, "usr/share/sounds/sf2/small.sf2", small);
        append_sf2(&mut builder, "usr/share/sounds/sf2/FluidR3_GM.sf2", large);
        builder.into_inner().unwrap()
    }

    fn append_sf2<W: Write>(builder: &mut tar::Builder<W>, path: &str, body: &[u8]) {
        let mut header = tar::Header::new_gnu();
        header.set_path(path).unwrap();
        header.set_size(body.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder.append(&header, body).unwrap();
    }

    fn xz_of(bytes: Vec<u8>) -> Vec<u8> {
        let mut compressed = Vec::new();
        let mut writer = lzma_rust2::XzWriter::new(&mut compressed, lzma_rust2::XzOptions::with_preset(0)).unwrap();
        writer.write_all(&bytes).unwrap();
        writer.finish().unwrap();
        compressed
    }

    fn gz_of(bytes: Vec<u8>) -> Vec<u8> {
        let mut compressed = Vec::new();
        let mut writer = flate2::write::GzEncoder::new(&mut compressed, flate2::Compression::fast());
        writer.write_all(&bytes).unwrap();
        writer.finish().unwrap();
        compressed
    }

    fn write_fake_deb(path: &Path, data_name: &str, data: &[u8]) {
        let mut deb = File::create(path).unwrap();
        deb.write_all(b"!<arch>\n").unwrap();
        write_ar_member(&mut deb, "debian-binary", b"2.0\n");
        write_ar_member(&mut deb, data_name, data);
    }

    fn write_ar_member(out: &mut File, name: &str, data: &[u8]) {
        let header = format!("{name:<16}{:<12}{:<6}{:<6}{:<8}{:<10}`\n", "0", "0", "0", "100644", data.len());
        assert_eq!(header.len(), 60);
        out.write_all(header.as_bytes()).unwrap();
        out.write_all(data).unwrap();
        if data.len() % 2 == 1 {
            out.write_all(b"\n").unwrap();
        }
    }

    #[test]
    fn families_follow_general_midi() {
        assert_eq!(Family::from_preset(0, 0), Family::Piano);
        assert_eq!(Family::from_preset(0, 33), Family::Bass);
        assert_eq!(Family::from_preset(8, 40), Family::Strings);
        assert_eq!(Family::from_preset(128, 0), Family::Drums);
        assert_eq!(Family::from_builtin(Instrument::Flute), Family::Woodwind);
        assert_eq!(Family::from_builtin(Instrument::Bell), Family::Mallets);
    }
}
