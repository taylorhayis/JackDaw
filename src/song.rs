//! Song data: tracks, notes, quantize, and the JSON file format.

use serde::{Deserialize, Serialize};

pub const BEATS_PER_BAR: f64 = 4.0;
pub const ICON_COUNT: u8 = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Instrument {
    Piano,
    ElectricPiano,
    Organ,
    Marimba,
    Bell,
    Flute,
    Bass,
    Lead,
    Pad,
    Drums,
}

impl Instrument {
    pub const ALL: [Instrument; 10] = [
        Instrument::Piano,
        Instrument::ElectricPiano,
        Instrument::Organ,
        Instrument::Marimba,
        Instrument::Bell,
        Instrument::Flute,
        Instrument::Bass,
        Instrument::Lead,
        Instrument::Pad,
        Instrument::Drums,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Instrument::Piano => "Piano",
            Instrument::ElectricPiano => "Electric piano",
            Instrument::Organ => "Organ",
            Instrument::Marimba => "Marimba",
            Instrument::Bell => "Bell",
            Instrument::Flute => "Flute",
            Instrument::Bass => "Bass",
            Instrument::Lead => "Lead",
            Instrument::Pad => "Pad",
            Instrument::Drums => "Drums",
        }
    }

    pub fn is_drums(self) -> bool {
        matches!(self, Instrument::Drums)
    }

    pub fn index(self) -> usize {
        Instrument::ALL
            .iter()
            .position(|instrument| *instrument == self)
            .unwrap_or(0)
    }

    /// General MIDI program, so an exported file opens on a sensible sound.
    pub fn gm_program(self) -> u8 {
        match self {
            Instrument::Piano => 0,
            Instrument::ElectricPiano => 4,
            Instrument::Organ => 19,
            Instrument::Marimba => 12,
            Instrument::Bell => 14,
            Instrument::Flute => 73,
            Instrument::Bass => 33,
            Instrument::Lead => 80,
            Instrument::Pad => 88,
            Instrument::Drums => 0,
        }
    }

    /// Built-in picture used until someone picks a different one for the track.
    pub fn icon(self) -> u8 {
        match self {
            Instrument::Piano | Instrument::ElectricPiano => 2,
            Instrument::Organ | Instrument::Flute => 0,
            Instrument::Marimba | Instrument::Bell => 5,
            Instrument::Bass => 3,
            Instrument::Lead => 1,
            Instrument::Pad => 8,
            Instrument::Drums => 4,
        }
    }
}

/// Grid sizes in beats. A quarter note is one beat.
pub struct Grid {
    pub name: &'static str,
    pub beats: f64,
}

pub const GRIDS: &[Grid] = &[
    Grid {
        name: "1/4",
        beats: 1.0,
    },
    Grid {
        name: "1/8",
        beats: 0.5,
    },
    Grid {
        name: "1/16",
        beats: 0.25,
    },
    Grid {
        name: "1/32",
        beats: 0.125,
    },
    Grid {
        name: "1/8 triplet",
        beats: 1.0 / 3.0,
    },
    Grid {
        name: "1/16 triplet",
        beats: 1.0 / 6.0,
    },
];

pub fn grid_name(beats: f64) -> &'static str {
    GRIDS
        .iter()
        .min_by(|a, b| {
            (a.beats - beats)
                .abs()
                .partial_cmp(&(b.beats - beats).abs())
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|g| g.name)
        .unwrap_or("1/16")
}

pub fn snap_beat(beat: f64, division: f64) -> f64 {
    if division <= f64::EPSILON {
        return beat.max(0.0);
    }
    ((beat / division).round() * division).max(0.0)
}

/// Repeat the notes inside `start..end` until `length` is filled.
/// Notes are clipped to the slice. `None` means the slice had nothing to repeat.
pub fn loop_region(notes: &[Note], start: f64, end: f64, length: f64) -> Option<Vec<Note>> {
    let span = end - start;
    if span < 0.02 || length <= 0.0 {
        return None;
    }
    let mut pattern = Vec::new();
    for note in notes {
        let note_end = note.end();
        if note_end <= start + 1e-6 || note.start >= end - 1e-6 {
            continue;
        }
        let clip_start = note.start.max(start);
        let clip_end = note_end.min(end);
        let duration = clip_end - clip_start;
        if duration < 0.02 {
            continue;
        }
        pattern.push(Note {
            pitch: note.pitch,
            start: clip_start - start,
            duration,
            velocity: note.velocity,
        });
    }
    if pattern.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    let mut origin = 0.0;
    let mut guard = 0;
    while origin < length - 1e-4 && guard < 4096 {
        for note in &pattern {
            let at = origin + note.start;
            if at >= length - 1e-4 {
                continue;
            }
            let duration = note.duration.min(length - at);
            if duration >= 0.02 {
                out.push(Note {
                    pitch: note.pitch,
                    start: at,
                    duration,
                    velocity: note.velocity,
                });
            }
        }
        origin += span;
        guard += 1;
    }
    Some(out)
}

/// Cut `start..end` out of the notes. A note that crosses an edge is shortened or split.
/// `None` means nothing in that range changed.
pub fn delete_region(notes: &[Note], start: f64, end: f64) -> Option<Vec<Note>> {
    if end - start < 0.02 {
        return None;
    }
    let mut changed = false;
    let mut out = Vec::new();
    for note in notes {
        let note_end = note.end();
        if note_end <= start + 1e-6 || note.start >= end - 1e-6 {
            out.push(note.clone());
            continue;
        }
        changed = true;
        if note.start < start - 1e-6 {
            let duration = start - note.start;
            if duration >= 0.02 {
                out.push(Note {
                    duration,
                    ..note.clone()
                });
            }
        }
        if note_end > end + 1e-6 {
            let duration = note_end - end;
            if duration >= 0.02 {
                out.push(Note {
                    pitch: note.pitch,
                    start: end,
                    duration,
                    velocity: note.velocity,
                });
            }
        }
    }
    changed.then_some(out)
}

/// Slide every note that starts inside `start..end` by `delta`.
/// The whole slice stays inside `0..length`.
pub fn shift_region(notes: &[Note], start: f64, end: f64, delta: f64, length: f64) -> Vec<Note> {
    let span = (end - start).max(0.0);
    let new_start = (start + delta).clamp(0.0, (length - span).max(0.0));
    let applied = new_start - start;
    let mut out = Vec::new();
    for note in notes {
        if note.start + 1e-6 >= start && note.start < end - 1e-6 {
            let mut moved = note.clone();
            moved.start = (note.start + applied).max(0.0);
            if moved.start >= length - 0.02 {
                continue;
            }
            if moved.end() > length {
                moved.duration = length - moved.start;
            }
            if moved.duration >= 0.02 {
                out.push(moved);
            }
        } else {
            out.push(note.clone());
        }
    }
    out
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Note {
    pub pitch: u8,
    pub start: f64,
    pub duration: f64,
    pub velocity: u8,
}

impl Note {
    pub fn new(pitch: u8, start: f64, duration: f64) -> Self {
        Self {
            pitch,
            start,
            duration,
            velocity: 100,
        }
    }

    pub fn end(&self) -> f64 {
        self.start + self.duration
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Section {
    pub name: String,
    #[serde(default)]
    pub color: u8,
    #[serde(default)]
    pub icon: u8,
    #[serde(default = "default_section_bars")]
    pub bars: u32,
    /// Tracks that belong to this section alone: instrument, name, and notes.
    #[serde(default)]
    pub tracks: Vec<Track>,
    /// Older songs kept notes here and shared one track setup across sections.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<Vec<Note>>,
}

impl Section {
    pub fn new(name: impl Into<String>, bars: u32, tracks: usize, color: u8) -> Self {
        Self {
            name: name.into(),
            color: color % 8,
            icon: 0,
            bars: bars.clamp(1, 64),
            tracks: (0..tracks)
                .map(|index| {
                    let instrument = Instrument::ALL[index % Instrument::ALL.len()];
                    Track::new(instrument.name(), instrument, index as u8)
                })
                .collect(),
            notes: Vec::new(),
        }
    }

    pub fn length_beats(&self) -> f64 {
        self.bars.clamp(1, 64) as f64 * BEATS_PER_BAR
    }
}

fn default_section_bars() -> u32 {
    4
}

fn default_room() -> f32 {
    0.45
}

fn default_echo_time() -> f32 {
    0.43
}

fn default_echo_repeats() -> f32 {
    0.4
}

/// Effects on one track. Amounts at zero leave the sound alone.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct TrackFx {
    #[serde(default)]
    pub reverb: f32,
    #[serde(default = "default_room")]
    pub room: f32,
    #[serde(default)]
    pub echo: f32,
    /// 0..1 maps to a quarter-beat through two beats.
    #[serde(default = "default_echo_time")]
    pub echo_time: f32,
    #[serde(default = "default_echo_repeats")]
    pub echo_repeats: f32,
    #[serde(default)]
    pub drive: f32,
    #[serde(default)]
    pub chorus: f32,
}

impl Default for TrackFx {
    fn default() -> Self {
        Self {
            reverb: 0.0,
            room: default_room(),
            echo: 0.0,
            echo_time: default_echo_time(),
            echo_repeats: default_echo_repeats(),
            drive: 0.0,
            chorus: 0.0,
        }
    }
}

impl TrackFx {
    pub fn sanitize(&mut self) {
        self.reverb = self.reverb.clamp(0.0, 1.0);
        self.room = self.room.clamp(0.0, 1.0);
        self.echo = self.echo.clamp(0.0, 1.0);
        self.echo_time = self.echo_time.clamp(0.0, 1.0);
        self.echo_repeats = self.echo_repeats.clamp(0.0, 1.0);
        self.drive = self.drive.clamp(0.0, 1.0);
        self.chorus = self.chorus.clamp(0.0, 1.0);
    }

    pub fn is_active(&self) -> bool {
        self.reverb > 0.01 || self.echo > 0.01 || self.drive > 0.01 || self.chorus > 0.01
    }

    pub fn echo_beats(&self) -> f32 {
        0.25 + self.echo_time.clamp(0.0, 1.0) * 1.75
    }

    pub fn echo_time_label(&self) -> String {
        let beats = self.echo_beats();
        if (beats - 0.25).abs() < 0.06 {
            "1/16 note".to_string()
        } else if (beats - 0.5).abs() < 0.08 {
            "1/8 note".to_string()
        } else if (beats - 1.0).abs() < 0.1 {
            "1 beat".to_string()
        } else if (beats - 1.5).abs() < 0.1 {
            "1.5 beats".to_string()
        } else if (beats - 2.0).abs() < 0.1 {
            "2 beats".to_string()
        } else {
            format!("{beats:.2} beats")
        }
    }
}

/// A preset inside a downloaded SoundFont pack.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SoundPatch {
    pub pack: String,
    pub bank: i32,
    pub preset: i32,
    pub name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Track {
    pub name: String,
    pub instrument: Instrument,
    pub volume: f32,
    pub muted: bool,
    pub solo: bool,
    pub color: u8,
    /// Picture shown on the track row. See the icon set in the window.
    #[serde(default)]
    pub icon: u8,
    #[serde(default)]
    pub fx: TrackFx,
    /// A SoundFont preset, when this track is not using a built-in sound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub patch: Option<SoundPatch>,
    pub notes: Vec<Note>,
}

impl Track {
    pub fn new(name: impl Into<String>, instrument: Instrument, color: u8) -> Self {
        Self {
            name: name.into(),
            instrument,
            volume: 0.85,
            muted: false,
            solo: false,
            color,
            icon: instrument.icon(),
            fx: TrackFx::default(),
            patch: None,
            notes: Vec::new(),
        }
    }

    pub fn uses_drums(&self) -> bool {
        match &self.patch {
            Some(patch) => patch.bank >= 128,
            None => self.instrument.is_drums(),
        }
    }

    pub fn sound_name(&self) -> String {
        match &self.patch {
            Some(patch) => patch.name.clone(),
            None => self.instrument.name().to_string(),
        }
    }

    /// Switch sounds. A name or icon that still matches the previous instrument
    /// follows the new one. Anything the user changed stays as they left it.
    pub fn set_instrument(&mut self, instrument: Instrument) {
        if self.instrument == instrument {
            return;
        }
        if self.name == self.instrument.name() {
            self.name = instrument.name().to_string();
        }
        if self.icon == self.instrument.icon() {
            self.icon = instrument.icon();
        }
        self.instrument = instrument;
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Song {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default = "default_title")]
    pub title: String,
    #[serde(default = "default_bpm")]
    pub bpm: f32,
    #[serde(default = "default_true")]
    pub loop_enabled: bool,
    #[serde(default = "default_loop_bars")]
    pub loop_bars: u32,
    #[serde(default = "default_true")]
    pub metronome: bool,
    #[serde(default = "default_true")]
    pub count_in: bool,
    #[serde(default = "default_true")]
    pub quantize_record: bool,
    #[serde(default = "default_division")]
    pub quantize_division: f64,
    #[serde(default = "default_true")]
    pub snap_edits: bool,
    #[serde(default = "default_master")]
    pub master: f32,
    #[serde(default)]
    pub armed: usize,
    /// Which section the window is editing.
    #[serde(default)]
    pub section: usize,
    #[serde(default)]
    pub sections: Vec<Section>,
    pub tracks: Vec<Track>,
}

fn default_version() -> u32 {
    1
}
fn default_title() -> String {
    "Untitled".to_string()
}
fn default_bpm() -> f32 {
    96.0
}
fn default_true() -> bool {
    true
}
fn default_loop_bars() -> u32 {
    8
}
fn default_division() -> f64 {
    0.25
}
fn default_master() -> f32 {
    0.8
}

impl Default for Song {
    fn default() -> Self {
        Self::example()
    }
}

impl Song {
    pub fn blank() -> Self {
        let mut song = Self {
            version: 1,
            title: "Untitled".to_string(),
            bpm: 96.0,
            loop_enabled: true,
            loop_bars: 8,
            metronome: true,
            count_in: true,
            quantize_record: true,
            quantize_division: 0.25,
            snap_edits: true,
            master: 0.8,
            armed: 0,
            section: 0,
            sections: Vec::new(),
            tracks: vec![
                Track::new("Piano", Instrument::Piano, 0),
                Track::new("Bass", Instrument::Bass, 1),
                Track::new("Drums", Instrument::Drums, 2),
                Track::new("Melody", Instrument::Lead, 3),
            ],
        };
        song.armed = 3;
        song.sections.push(Section::new(
            "Section 1",
            song.loop_bars,
            song.tracks.len(),
            0,
        ));
        song.store_current();
        song
    }

    /// Colour after the last section, walking the picker so a new section is not a copy of the one before it.
    pub fn next_section_color(&self) -> u8 {
        self.sections
            .last()
            .map(|section| (section.color + 1) % 8)
            .unwrap_or(0)
    }

    /// Smallest "Section N" that is not already used.
    pub fn next_section_name(&self) -> String {
        for number in 1..100 {
            let name = format!("Section {number}");
            if !self.sections.iter().any(|section| section.name == name) {
                return name;
            }
        }
        format!("Section {}", self.sections.len() + 1)
    }

    /// A short original groove so Play makes music before anything is recorded.
    pub fn example() -> Self {
        let mut song = Self::blank();
        song.title = "First song".to_string();
        song.loop_bars = 4;
        song.bpm = 96.0;
        song.armed = 3;

        // C  Am  F  G, one bar each.
        let chords: [(u8, &[u8]); 4] = [
            (0, &[60, 64, 67]),
            (4, &[57, 60, 64]),
            (8, &[53, 57, 60]),
            (12, &[55, 59, 62]),
        ];
        for (start, notes) in chords {
            for pitch in notes {
                song.tracks[0].notes.push(Note::new(*pitch, start as f64, 4.0));
            }
        }

        let bass = [36u8, 33, 29, 31];
        for (bar, pitch) in bass.iter().enumerate() {
            for beat in 0..4 {
                song.tracks[1].notes.push(Note::new(
                    *pitch,
                    (bar * 4 + beat) as f64,
                    0.9,
                ));
            }
        }

        for bar in 0..4 {
            let origin = (bar * 4) as f64;
            song.tracks[2].notes.push(Note::new(36, origin, 0.25));
            song.tracks[2].notes.push(Note::new(36, origin + 2.0, 0.25));
            song.tracks[2].notes.push(Note::new(38, origin + 1.0, 0.25));
            song.tracks[2].notes.push(Note::new(38, origin + 3.0, 0.25));
            let mut hat = 0.0;
            while hat < 4.0 - f64::EPSILON {
                song.tracks[2].notes.push(Note::new(42, origin + hat, 0.2));
                hat += 0.5;
            }
        }

        song.tracks[0].volume = 0.7;
        song.tracks[1].volume = 0.8;
        song.tracks[2].volume = 0.75;
        song.store_current();
        if let Some(section) = song.sections.first_mut() {
            section.bars = song.loop_bars;
        }
        song
    }

    pub fn loop_end_beats(&self) -> f64 {
        self.loop_bars.clamp(1, 64) as f64 * BEATS_PER_BAR
    }

    pub fn section_start(&self, index: usize) -> f64 {
        self.sections
            .iter()
            .take(index)
            .map(Section::length_beats)
            .sum()
    }

    pub fn section_at(&self, beat: f64) -> usize {
        let mut origin = 0.0;
        for (index, section) in self.sections.iter().enumerate() {
            let end = origin + section.length_beats();
            if beat < end || index + 1 == self.sections.len() {
                return index;
            }
            origin = end;
        }
        0
    }

    pub fn total_bars(&self) -> u32 {
        self.sections.iter().map(|section| section.bars.clamp(1, 64)).sum::<u32>().max(1)
    }

    /// Copy the open section's tracks, including each instrument, back into that section.
    pub fn store_current(&mut self) {
        self.ensure_sections();
        if self.sections.is_empty() {
            return;
        }
        self.section = self.section.min(self.sections.len() - 1);
        self.sections[self.section].tracks = self.tracks.clone();
        self.sections[self.section].notes.clear();
    }

    /// Show the open section's own tracks.
    pub fn load_current(&mut self) {
        self.ensure_sections();
        if self.sections.is_empty() {
            return;
        }
        self.section = self.section.min(self.sections.len() - 1);
        self.tracks = self.sections[self.section].tracks.clone();
        if self.tracks.is_empty() {
            self.tracks.push(Track::new("Piano", Instrument::Piano, 0));
            self.sections[self.section].tracks = self.tracks.clone();
        }
        if self.armed >= self.tracks.len() {
            self.armed = self.tracks.len() - 1;
        }
        self.loop_bars = self.sections[self.section].bars.clamp(1, 64);
    }

    /// The open section only, for play and record that must not run into the next one.
    pub fn for_section(&self) -> Song {
        let mut song = self.clone();
        if let Some(section) = self.sections.get(self.section) {
            song.loop_bars = section.bars.clamp(1, 64);
            if !section.tracks.is_empty() {
                song.tracks = section.tracks.clone();
            }
        }
        song
    }

    /// One timeline, in section order, for playing the whole song.
    /// Each section keeps its own instruments, so a track here is one section's track.
    pub fn arranged(&self) -> Song {
        let mut song = self.clone();
        song.tracks.clear();
        let mut origin = 0.0;
        let mut armed = 0usize;
        for (index, section) in self.sections.iter().enumerate() {
            if index == self.section {
                let count = section.tracks.len();
                if count > 0 {
                    armed = song.tracks.len() + self.armed.min(count - 1);
                }
            }
            let any_solo = section.tracks.iter().any(|track| track.solo);
            for track in &section.tracks {
                let mut engine_track = track.clone();
                let audible = !track.muted && (!any_solo || track.solo);
                engine_track.muted = !audible;
                engine_track.solo = false;
                for note in &mut engine_track.notes {
                    note.start += origin;
                }
                song.tracks.push(engine_track);
            }
            origin += section.length_beats();
        }
        if song.tracks.is_empty() {
            song.tracks = self.tracks.clone();
        }
        song.armed = armed.min(song.tracks.len().saturating_sub(1));
        song.loop_bars = self.total_bars();
        song
    }

    /// `start` is a beat on the whole song. Section recording uses `place_in_section` instead.
    #[allow(dead_code)]
    pub fn place_recorded(&mut self, track: usize, pitch: u8, start: f64, duration: f64, velocity: u8) {
        self.ensure_sections();
        if self.sections.is_empty() || track >= self.tracks.len() {
            return;
        }
        let index = self.section_at(start);
        let origin = self.section_start(index);
        let length = self.sections[index].length_beats();
        let mut local = (start - origin).max(0.0);
        if local >= length {
            local = (length - 0.05).max(0.0);
        }
        self.write_section_note(index, track, pitch, local, duration, velocity);
    }

    /// A take recorded while working in one section. `start` is already inside that section.
    pub fn place_in_section(&mut self, track: usize, pitch: u8, start: f64, duration: f64, velocity: u8) {
        self.ensure_sections();
        if self.sections.is_empty() || track >= self.tracks.len() {
            return;
        }
        let index = self.section.min(self.sections.len() - 1);
        let length = self.sections[index].length_beats();
        if start >= length {
            return;
        }
        self.write_section_note(index, track, pitch, start.max(0.0), duration, velocity);
    }

    fn write_section_note(
        &mut self,
        index: usize,
        track: usize,
        pitch: u8,
        start: f64,
        duration: f64,
        velocity: u8,
    ) {
        let length = self.sections[index].length_beats();
        let room = (length - start).max(0.05);
        let note = Note {
            pitch,
            start,
            duration: duration.min(room).clamp(0.05, 64.0),
            velocity: velocity.clamp(1, 127),
        };
        if let Some(slot) = self.sections[index].tracks.get_mut(track) {
            slot.notes.push(note.clone());
        }
        if index == self.section {
            if let Some(slot) = self.tracks.get_mut(track) {
                slot.notes.push(note);
            }
        }
    }

    pub fn move_section(&mut self, from: usize, onto: usize, after: bool) -> bool {
        self.store_current();
        let len = self.sections.len();
        if from >= len || onto >= len {
            return false;
        }
        let mut dest = onto + usize::from(after);
        if dest > len {
            dest = len;
        }
        if from < dest {
            dest -= 1;
        }
        if dest == from {
            return false;
        }
        let current = self.section;
        let section = self.sections.remove(from);
        self.sections.insert(dest, section);
        self.section = remap_index(current, from, dest);
        self.load_current();
        true
    }

    fn ensure_sections(&mut self) {
        if self.tracks.is_empty() {
            return;
        }
        if self.sections.is_empty() {
            self.sections.push(Section {
                name: "Section 1".to_string(),
                color: 0,
                icon: 0,
                bars: self.loop_bars.clamp(1, 64),
                tracks: self.tracks.clone(),
                notes: Vec::new(),
            });
            self.section = 0;
        }
        let template = self.tracks.clone();
        for section in &mut self.sections {
            section.bars = section.bars.clamp(1, 64);
            section.color %= 8;
            section.icon %= ICON_COUNT;
            section.name = section.name.trim().chars().take(32).collect();
            if section.tracks.is_empty() {
                section.tracks = tracks_from_legacy(&template, &section.notes);
                section.notes.clear();
            }
            for track in &mut section.tracks {
                track.volume = track.volume.clamp(0.0, 1.0);
                track.fx.sanitize();
                track.color %= 8;
                track.icon %= ICON_COUNT;
                track.notes.retain(|note| note.duration > 0.0 && note.pitch < 128);
                for note in &mut track.notes {
                    note.start = note.start.max(0.0);
                    note.duration = note.duration.clamp(0.05, 64.0);
                    note.velocity = note.velocity.clamp(1, 127);
                }
            }
        }
        let mut used: Vec<String> = self
            .sections
            .iter()
            .map(|section| section.name.clone())
            .filter(|name| !name.is_empty())
            .collect();
        for section in &mut self.sections {
            if !section.name.is_empty() {
                continue;
            }
            let mut number = 1u32;
            loop {
                let candidate = format!("Section {number}");
                if !used.iter().any(|name| name == &candidate) {
                    section.name = candidate.clone();
                    used.push(candidate);
                    break;
                }
                number += 1;
            }
        }
        if self.section >= self.sections.len() {
            self.section = 0;
        }
    }

    pub fn any_solo(&self) -> bool {
        self.tracks.iter().any(|t| t.solo)
    }

    pub fn audible(&self, index: usize) -> bool {
        let Some(track) = self.tracks.get(index) else {
            return false;
        };
        if track.muted {
            return false;
        }
        !self.any_solo() || track.solo
    }

    pub fn last_beat(&self) -> f64 {
        let notes = self
            .tracks
            .iter()
            .flat_map(|t| t.notes.iter().map(|n| n.end()))
            .fold(0.0, f64::max);
        notes.max(self.loop_end_beats()).max(4.0)
    }

    pub fn quantize_track(&mut self, index: usize) {
        let division = self.quantize_division;
        if let Some(track) = self.tracks.get_mut(index) {
            for note in &mut track.notes {
                let end = snap_beat(note.end(), division).max(note.start);
                note.start = snap_beat(note.start, division);
                note.duration = (end - note.start).max(division.min(0.25)).max(0.05);
                if note.duration < division {
                    note.duration = division;
                }
            }
        }
    }

    pub fn sanitize(&mut self) {
        self.version = 1;
        self.bpm = self.bpm.clamp(40.0, 240.0);
        self.loop_bars = self.loop_bars.clamp(1, 64);
        self.master = self.master.clamp(0.0, 1.0);
        if self.quantize_division <= 0.0 {
            self.quantize_division = 0.25;
        }
        if self.tracks.is_empty() {
            let armed = self.armed;
            *self = Self::blank();
            self.armed = armed;
            return;
        }
        for track in &mut self.tracks {
            track.volume = track.volume.clamp(0.0, 1.0);
            track.fx.sanitize();
            track.color %= 8;
            track.icon %= ICON_COUNT;
            track.notes.retain(|n| n.duration > 0.0 && n.pitch < 128);
            for note in &mut track.notes {
                note.start = note.start.max(0.0);
                note.duration = note.duration.clamp(0.05, 64.0);
                note.velocity = note.velocity.clamp(1, 127);
            }
        }
        if self.armed >= self.tracks.len() {
            self.armed = 0;
        }
        self.store_current();
        self.load_current();
    }

    pub fn to_json(&self) -> Result<String, String> {
        let mut song = self.clone();
        song.store_current();
        serde_json::to_string_pretty(&song).map_err(|e| e.to_string())
    }

    pub fn from_json(text: &str) -> Result<Self, String> {
        let mut song: Song = serde_json::from_str(text).map_err(|e| e.to_string())?;
        song.sanitize();
        Ok(song)
    }

    /// Standard MIDI file of the whole song, one part after another.
    pub fn to_midi(&self) -> Vec<u8> {
        const PPQ: u32 = 480;
        let mut parts = Vec::new();
        let mut origin = 0.0;
        let sections = if self.sections.is_empty() {
            Vec::new()
        } else {
            self.sections.clone()
        };
        if sections.is_empty() {
            push_midi_part(&mut parts, "", &self.tracks, 0.0);
        } else {
            for section in &sections {
                let any_solo = section.tracks.iter().any(|track| track.solo);
                let audible: Vec<Track> = section
                    .tracks
                    .iter()
                    .filter(|track| !track.muted && (!any_solo || track.solo))
                    .cloned()
                    .collect();
                push_midi_part(&mut parts, &section.name, &audible, origin);
                origin += section.length_beats();
            }
        }
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"MThd");
        bytes.extend_from_slice(&6u32.to_be_bytes());
        bytes.extend_from_slice(&1u16.to_be_bytes());
        bytes.extend_from_slice(&((parts.len() + 1) as u16).to_be_bytes());
        bytes.extend_from_slice(&(PPQ as u16).to_be_bytes());
        bytes.extend(midi_track(&tempo_events(self.bpm)));
        for part in parts {
            bytes.extend(midi_track(&part));
        }
        bytes
    }
}

struct MidiPart {
    name: String,
    channel: u8,
    drums: bool,
    program: u8,
    volume: u8,
    notes: Vec<Note>,
}

fn push_midi_part(parts: &mut Vec<Vec<u8>>, section: &str, tracks: &[Track], origin: f64) {
    let mut melodic = 0usize;
    for track in tracks {
        if track.notes.is_empty() {
            continue;
        }
        let drums = track.uses_drums();
        let channel = if drums {
            9
        } else {
            let slot = melodic % 15;
            melodic += 1;
            if slot >= 9 { slot as u8 + 1 } else { slot as u8 }
        };
        let name = if section.is_empty() {
            track.name.clone()
        } else {
            format!("{section} — {}", track.name)
        };
        let mut notes = track.notes.clone();
        for note in &mut notes {
            note.start += origin;
        }
        parts.push(part_events(&MidiPart {
            name,
            channel,
            drums,
            program: track
                .patch
                .as_ref()
                .filter(|patch| patch.bank < 128)
                .map(|patch| patch.preset.clamp(0, 127) as u8)
                .unwrap_or_else(|| track.instrument.gm_program()),
            volume: (track.volume.clamp(0.0, 1.0) * 127.0).round() as u8,
            notes,
        }));
    }
}

fn tempo_events(bpm: f32) -> Vec<u8> {
    let us = (60_000_000.0 / bpm.clamp(40.0, 240.0)).round() as u32;
    let mut events = Vec::new();
    write_vlq(&mut events, 0);
    events.extend_from_slice(&[0xFF, 0x51, 0x03]);
    events.push(((us >> 16) & 0xFF) as u8);
    events.push(((us >> 8) & 0xFF) as u8);
    events.push((us & 0xFF) as u8);
    write_vlq(&mut events, 0);
    events.extend_from_slice(&[0xFF, 0x2F, 0x00]);
    events
}

fn part_events(part: &MidiPart) -> Vec<u8> {
    let mut timed = Vec::new();
    let name = midi_text(&part.name);
    timed.push((0u32, 0u8, meta(0x03, &name)));
    if !part.drums {
        timed.push((0, 1, vec![0xC0 | part.channel, part.program]));
    }
    timed.push((0, 2, vec![0xB0 | part.channel, 7, part.volume]));
    for note in &part.notes {
        let start = beat_to_tick(note.start);
        let end = beat_to_tick(note.end()).max(start.saturating_add(1));
        let pitch = note.pitch.min(127);
        let velocity = note.velocity.clamp(1, 127);
        timed.push((start, 4, vec![0x90 | part.channel, pitch, velocity]));
        timed.push((end, 3, vec![0x80 | part.channel, pitch, 0]));
    }
    timed.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut events = Vec::new();
    let mut cursor = 0u32;
    for (tick, _, data) in timed {
        write_vlq(&mut events, tick.saturating_sub(cursor));
        cursor = tick;
        events.extend(data);
    }
    write_vlq(&mut events, 0);
    events.extend_from_slice(&[0xFF, 0x2F, 0x00]);
    events
}

fn beat_to_tick(beat: f64) -> u32 {
    (beat.max(0.0) * 480.0).round() as u32
}

fn meta(kind: u8, data: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0xFF, kind];
    write_vlq(&mut bytes, data.len() as u32);
    bytes.extend_from_slice(data);
    bytes
}

fn midi_text(text: &str) -> Vec<u8> {
    text.chars()
        .filter(|ch| *ch != '\0')
        .map(|ch| if ch.is_ascii() { ch as u8 } else { b'?' })
        .take(80)
        .collect()
}

fn midi_track(events: &[u8]) -> Vec<u8> {
    let mut chunk = Vec::new();
    chunk.extend_from_slice(b"MTrk");
    chunk.extend_from_slice(&(events.len() as u32).to_be_bytes());
    chunk.extend_from_slice(events);
    chunk
}

fn write_vlq(out: &mut Vec<u8>, mut value: u32) {
    let mut buf = [0u8; 4];
    let mut n = 0;
    buf[n] = (value & 0x7F) as u8;
    n += 1;
    value >>= 7;
    while value > 0 && n < 4 {
        buf[n] = ((value & 0x7F) as u8) | 0x80;
        n += 1;
        value >>= 7;
    }
    while n > 0 {
        n -= 1;
        out.push(buf[n]);
    }
}

pub fn note_name(pitch: u8) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    let octave = pitch as i32 / 12 - 1;
    format!("{}{}", NAMES[pitch as usize % 12], octave)
}

pub fn is_black_key(pitch: u8) -> bool {
    matches!(pitch % 12, 1 | 3 | 6 | 8 | 10)
}

/// Drum pitches the piano roll and pads expose, in display order.
pub const DRUM_ROWS: &[(u8, &str)] = &[
    (36, "Kick"),
    (38, "Snare"),
    (39, "Clap"),
    (42, "Hat"),
    (46, "Open hat"),
    (41, "Tom"),
    (51, "Ride"),
    (49, "Crash"),
];

fn tracks_from_legacy(template: &[Track], notes: &[Vec<Note>]) -> Vec<Track> {
    let mut tracks = template.to_vec();
    if notes.is_empty() {
        return tracks;
    }
    for track in &mut tracks {
        track.notes.clear();
    }
    for (index, notes) in notes.iter().enumerate() {
        if index >= tracks.len() {
            let instrument = Instrument::ALL[index % Instrument::ALL.len()];
            tracks.push(Track::new(instrument.name(), instrument, index as u8));
        }
        tracks[index].notes = notes.clone();
    }
    tracks
}

fn remap_index(current: usize, from: usize, dest: usize) -> usize {
    if current == from {
        dest
    } else if from < current && dest >= current {
        current - 1
    } else if from > current && dest <= current {
        current + 1
    } else {
        current
    }
}

pub fn bar_beat_text(beat: f64) -> String {
    let beat = beat.max(0.0);
    let bar = (beat / BEATS_PER_BAR).floor() as i32 + 1;
    let in_bar = (beat % BEATS_PER_BAR).floor() as i32 + 1;
    format!("{bar}.{in_bar}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_section_takes_the_next_colour_and_number() {
        let song = Song::blank();
        assert_eq!(song.sections[0].name, "Section 1");
        assert_eq!(song.sections[0].color, 0);
        assert_eq!(song.next_section_name(), "Section 2");
        assert_eq!(song.next_section_color(), 1);
        let mut named = Song::blank();
        named.sections[0].name = "Intro".to_string();
        named.sections[0].color = 3;
        assert_eq!(named.next_section_name(), "Section 1");
        assert_eq!(named.next_section_color(), 4);
        assert_eq!(Song::example().sections[0].name, "Section 1");
    }

    #[test]
    fn a_slice_loops_for_the_whole_section() {
        let notes = vec![Note::new(60, 0.0, 0.5), Note::new(64, 2.0, 0.5)];
        let looped = loop_region(&notes, 0.0, 1.0, 4.0).unwrap();
        assert_eq!(looped.len(), 4);
        for (index, note) in looped.iter().enumerate() {
            assert!((note.start - index as f64).abs() < 1e-6);
            assert_eq!(note.pitch, 60);
            assert!((note.duration - 0.5).abs() < 1e-6);
        }
        assert!(loop_region(&notes, 3.0, 4.0, 8.0).is_none());
    }

    #[test]
    fn deleting_a_slice_keeps_the_notes_outside_it() {
        let notes = vec![
            Note::new(60, 0.0, 1.0),
            Note::new(62, 1.0, 1.0),
            Note::new(64, 1.5, 2.0),
        ];
        let cut = delete_region(&notes, 2.0, 3.0).unwrap();
        assert_eq!(cut.len(), 4);
        assert!((cut[0].start - 0.0).abs() < 1e-6);
        assert!((cut[1].start - 1.0).abs() < 1e-6);
        assert!((cut[2].start - 1.5).abs() < 1e-6);
        assert!((cut[2].duration - 0.5).abs() < 1e-6);
        assert!((cut[3].start - 3.0).abs() < 1e-6);
        assert!((cut[3].duration - 0.5).abs() < 1e-6);
        assert!(delete_region(&notes, 8.0, 9.0).is_none());
    }

    #[test]
    fn moving_a_slice_slides_the_notes_that_start_inside_it() {
        let notes = vec![Note::new(60, 0.0, 0.5), Note::new(62, 1.0, 0.5)];
        let moved = shift_region(&notes, 1.0, 2.0, 2.0, 8.0);
        assert!((moved[0].start - 0.0).abs() < 1e-6);
        assert!((moved[1].start - 3.0).abs() < 1e-6);
        let clamped = shift_region(&notes, 1.0, 2.0, 20.0, 4.0);
        assert!((clamped[1].start - 3.0).abs() < 1e-6);
    }

    #[test]
    fn snap_rounds_to_eighths() {
        assert!((snap_beat(0.2, 0.5) - 0.0).abs() < 1e-9);
        assert!((snap_beat(0.3, 0.5) - 0.5).abs() < 1e-9);
        assert!((snap_beat(1.24, 0.25) - 1.25).abs() < 1e-9);
    }

    #[test]
    fn json_roundtrip_keeps_notes() {
        let song = Song::example();
        let loaded = Song::from_json(&song.to_json().unwrap()).unwrap();
        assert_eq!(loaded.tracks.len(), 4);
        assert!(!loaded.tracks[2].notes.is_empty());
        assert_eq!(loaded.tracks[3].instrument, Instrument::Lead);
        assert!((loaded.bpm - 96.0).abs() < f32::EPSILON);
    }

    #[test]
    fn midi_export_is_a_standard_file_with_the_notes() {
        let mut song = Song::blank();
        song.bpm = 120.0;
        song.tracks[0].notes.push(Note::new(60, 0.0, 1.0));
        song.tracks[2].notes.push(Note::new(36, 1.0, 0.25));
        song.store_current();
        let midi = song.to_midi();
        assert!(midi.starts_with(b"MThd"));
        assert!(midi.windows(4).any(|chunk| chunk == b"MTrk"));
        assert!(midi.contains(&60));
        assert!(midi.contains(&36));
    }

    #[test]
    fn an_old_song_without_sections_still_opens() {
        let mut song = Song::example();
        song.sections.clear();
        let loaded = Song::from_json(&serde_json::to_string(&song).unwrap()).unwrap();
        assert_eq!(loaded.sections.len(), 1);
        assert!(!loaded.tracks[2].notes.is_empty());
        assert_eq!(
            loaded.sections[0].tracks[2].notes.len(),
            loaded.tracks[2].notes.len()
        );
    }

    #[test]
    fn a_cloned_section_keeps_its_drums() {
        let mut song = Song::example();
        let drums = song.sections[0].tracks[2].notes.len();
        assert!(drums > 0);
        let mut copy = song.sections[0].clone();
        copy.name = "Chorus".to_string();
        copy.bars = 8;
        song.sections.push(copy);
        song.sections[1].tracks[0].notes.clear();
        assert_eq!(song.sections[1].tracks[2].notes.len(), drums);
        assert!(!song.sections[0].tracks[0].notes.is_empty());
        let flat = song.arranged();
        assert_eq!(flat.loop_bars, 12);
        assert_eq!(flat.tracks.len(), 8);
        assert_eq!(flat.tracks[2].notes.len(), drums);
        assert_eq!(flat.tracks[6].notes.len(), drums);
        let first = song.sections[0].length_beats();
        assert!(flat.tracks[2]
            .notes
            .iter()
            .all(|note| note.start < first - 0.001));
        assert!(flat.tracks[6]
            .notes
            .iter()
            .all(|note| note.start >= first - 0.001));
    }

    #[test]
    fn an_old_section_keeps_notes_and_the_shared_instrument() {
        let mut song = Song::example();
        let drums = song.sections[0].tracks[2].notes.clone();
        let mut chorus = song.sections[0].clone();
        chorus.name = "Chorus".to_string();
        chorus.notes = chorus.tracks.iter().map(|track| track.notes.clone()).collect();
        chorus.tracks.clear();
        song.sections.push(chorus);
        song.sanitize();
        assert_eq!(song.sections[1].tracks[2].notes.len(), drums.len());
        assert_eq!(song.sections[1].tracks[2].instrument, Instrument::Drums);
        assert!(song.sections[1].notes.is_empty());
        song.sections[1].tracks[3].set_instrument(Instrument::Flute);
        song.store_current();
        assert_eq!(song.sections[0].tracks[3].instrument, Instrument::Lead);
    }

    #[test]
    fn a_section_keeps_its_own_instrument() {
        let mut song = Song::example();
        let mut copy = song.sections[0].clone();
        copy.name = "Chorus".to_string();
        copy.tracks[3].set_instrument(Instrument::Flute);
        song.sections.push(copy);
        assert_eq!(song.sections[0].tracks[3].instrument, Instrument::Lead);
        assert_eq!(song.sections[1].tracks[3].instrument, Instrument::Flute);
        let flat = song.arranged();
        assert_eq!(flat.tracks[3].instrument, Instrument::Lead);
        assert_eq!(flat.tracks[7].instrument, Instrument::Flute);
        let scoped = song.for_section();
        assert_eq!(scoped.loop_bars, 4);
        assert_eq!(scoped.tracks.len(), 4);
        assert_eq!(scoped.tracks[3].instrument, Instrument::Lead);
    }

    #[test]
    fn a_recorded_note_lands_in_the_section_under_the_playhead() {
        let mut song = Song::blank();
        song.sections.push(Section::new("Chorus", 4, song.tracks.len(), 2));
        song.place_recorded(0, 60, 32.5, 1.5, 90);
        assert!(song.tracks[0].notes.is_empty());
        let note = &song.sections[1].tracks[0].notes[0];
        assert!((note.start - 0.5).abs() < 1e-6);
        assert!((note.duration - 1.5).abs() < 1e-6);
    }

    #[test]
    fn a_custom_name_or_icon_survives_an_instrument_change() {
        let mut plain = Track::new("Piano", Instrument::Piano, 0);
        plain.set_instrument(Instrument::Bass);
        assert_eq!(plain.name, "Bass");
        assert_eq!(plain.icon, Instrument::Bass.icon());
        assert_eq!(plain.instrument, Instrument::Bass);

        let mut named = Track::new("Melody", Instrument::Lead, 3);
        let lead_icon = named.icon;
        named.set_instrument(Instrument::Flute);
        assert_eq!(named.name, "Melody");
        assert_eq!(named.icon, Instrument::Flute.icon());
        assert_ne!(named.icon, lead_icon);

        let mut pictured = Track::new("Drums", Instrument::Drums, 2);
        pictured.icon = 7;
        pictured.set_instrument(Instrument::Piano);
        assert_eq!(pictured.name, "Piano");
        assert_eq!(pictured.icon, 7);
    }

    #[test]
    fn quantize_moves_late_notes_onto_the_grid() {
        let mut song = Song::blank();
        song.quantize_division = 1.0;
        song.tracks[0].notes.push(Note::new(60, 0.45, 0.8));
        song.quantize_track(0);
        let note = &song.tracks[0].notes[0];
        assert!((note.start - 0.0).abs() < 1e-9 || (note.start - 1.0).abs() < 1e-9);
        assert!(note.duration >= 0.25);
    }
}
