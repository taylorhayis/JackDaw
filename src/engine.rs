//! Audio thread: playback, live MIDI, overdub, sustain and the metronome.
//!
//! The GUI owns the song the user edits. It sends a copy here whenever something
//! changes. Recorded notes travel back the other way and are merged on the GUI
//! thread, so the audio callback never waits on the interface.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SizedSample};
use rustysynth::{SoundFont, Synthesizer, SynthesizerSettings};

use crate::library::{program_synth, FontShelf, SOUND_GAIN};
use crate::song::{snap_beat, Note, Song, SoundPatch, TrackFx};
use crate::synth::{metronome_sample, FxRack, Mixer, Owner, Voice};

#[derive(Clone, Debug)]
pub enum MidiEvent {
    NoteOn { pitch: u8, velocity: u8 },
    NoteOff { pitch: u8 },
    /// Hold pedal, or the right shift key.
    Pedal(bool),
    /// The on-screen Sustain button.
    SustainButton(bool),
}

#[derive(Clone, Debug)]
pub enum Command {
    SetSong(Song),
    Play,
    Stop,
    Record { count_in: bool },
    Seek(f64),
    Midi(MidiEvent),
    /// A short phrase from the instrument browser.
    Preview(Vec<f32>),
}

#[derive(Clone, Debug)]
pub struct FinishedNote {
    pub track: usize,
    pub pitch: u8,
    pub velocity: u8,
    pub start: f64,
    pub duration: f64,
}

struct LiveNote {
    pitch: u8,
    velocity: u8,
    track: usize,
    /// Set while a take is being recorded. `None` means the key is only being auditioned.
    start: Option<f64>,
}

struct SfSlot {
    synth: Synthesizer,
    pack: String,
    bank: i32,
    preset: i32,
}

struct SeqSf {
    id: u64,
    track: usize,
    pitch: u8,
}

pub struct NoteLights {
    counts: [AtomicU8; 128],
}

impl NoteLights {
    pub fn new() -> Self {
        Self {
            counts: std::array::from_fn(|_| AtomicU8::new(0)),
        }
    }

    pub fn on(&self, pitch: u8) {
        self.counts[pitch as usize].fetch_add(1, Ordering::Relaxed);
    }

    pub fn off(&self, pitch: u8) {
        let _ = self.counts[pitch as usize].try_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
            Some(v.saturating_sub(1))
        });
    }

    pub fn lit(&self, pitch: u8) -> bool {
        self.counts[pitch as usize].load(Ordering::Relaxed) > 0
    }

    fn off_many(&self, pitches: &[u8]) {
        for pitch in pitches {
            self.off(*pitch);
        }
    }
}

/// Shared mailbox so the window and MIDI can keep sending after the audio
/// stream is closed and opened on another device.
pub struct CommandBus {
    tx: Mutex<Sender<Command>>,
}

impl CommandBus {
    fn new(tx: Sender<Command>) -> Arc<Self> {
        Arc::new(Self { tx: Mutex::new(tx) })
    }

    pub fn send(&self, command: Command) {
        if let Ok(tx) = self.tx.lock() {
            let _ = tx.send(command);
        }
    }

    fn replace(&self, tx: Sender<Command>) {
        if let Ok(mut slot) = self.tx.lock() {
            *slot = tx;
        }
    }
}

pub struct Engine {
    bus: Arc<CommandBus>,
    note_tx: Sender<FinishedNote>,
    note_rx: Receiver<FinishedNote>,
    position: Arc<AtomicU64>,
    playing: Arc<AtomicBool>,
    recording: Arc<AtomicBool>,
    counting: Arc<AtomicBool>,
    pub lights: Arc<NoteLights>,
    /// `None` follows JackDaw's automatic pick. `Some` is the device chosen in Settings.
    pub output_choice: Option<String>,
    pub device_name: String,
    pub error: Option<String>,
    sample_rate: f32,
    shelf: FontShelf,
    _stream: Option<cpal::Stream>,
}

impl Engine {
    pub fn new() -> Self {
        let (note_tx, note_rx) = mpsc::channel();
        let (dummy_tx, _) = mpsc::channel();
        let mut engine = Self {
            bus: CommandBus::new(dummy_tx),
            note_tx,
            note_rx,
            position: Arc::new(AtomicU64::new(0)),
            playing: Arc::new(AtomicBool::new(false)),
            recording: Arc::new(AtomicBool::new(false)),
            counting: Arc::new(AtomicBool::new(false)),
            lights: Arc::new(NoteLights::new()),
            output_choice: None,
            device_name: "No audio device".to_string(),
            error: None,
            sample_rate: 44_100.0,
            shelf: crate::library::empty_shelf(),
            _stream: None,
        };
        if let Err(err) = engine.open_stream(None) {
            eprintln!("jackdaw: {err}");
        } else {
            eprintln!("jackdaw: audio output {}", engine.device_name);
        }
        engine
    }

    pub fn send(&self, command: Command) {
        self.bus.send(command);
    }

    pub fn bus(&self) -> Arc<CommandBus> {
        Arc::clone(&self.bus)
    }

    pub fn shelf(&self) -> FontShelf {
        Arc::clone(&self.shelf)
    }

    pub fn sample_rate(&self) -> f32 {
        self.sample_rate
    }

    /// Switch speakers. On failure the previous device is opened again and the error is kept.
    pub fn reopen_output(&mut self, choice: Option<String>) {
        if self.output_choice == choice && self._stream.is_some() && self.error.is_none() {
            return;
        }
        let previous = self.output_choice.clone();
        if self.open_stream(choice.as_deref()).is_ok() {
            self.output_choice = choice;
            return;
        }
        let err = self.error.clone();
        let _ = self.open_stream(previous.as_deref());
        self.output_choice = previous;
        self.error = err;
    }

    fn open_stream(&mut self, preferred: Option<&str>) -> Result<(), String> {
        self._stream = None;
        let (cmd_tx, cmd_rx) = mpsc::channel();
        self.bus.replace(cmd_tx);
        match start_stream(
            cmd_rx,
            self.note_tx.clone(),
            Arc::clone(&self.position),
            Arc::clone(&self.playing),
            Arc::clone(&self.recording),
            Arc::clone(&self.counting),
            Arc::clone(&self.lights),
            Arc::clone(&self.shelf),
            preferred,
        ) {
            Ok((name, stream, sample_rate)) => {
                self.device_name = name;
                self.sample_rate = sample_rate;
                self.error = None;
                self._stream = Some(stream);
                Ok(())
            }
            Err(err) => {
                self.error = Some(err.clone());
                Err(err)
            }
        }
    }

    pub fn poll_notes(&self) -> Vec<FinishedNote> {
        let mut notes = Vec::new();
        while let Ok(note) = self.note_rx.try_recv() {
            notes.push(note);
        }
        notes
    }

    pub fn position(&self) -> f64 {
        f64::from_bits(self.position.load(Ordering::Relaxed))
    }

    pub fn playing(&self) -> bool {
        self.playing.load(Ordering::Relaxed)
    }

    pub fn recording(&self) -> bool {
        self.recording.load(Ordering::Relaxed)
    }

    pub fn counting(&self) -> bool {
        self.counting.load(Ordering::Relaxed)
    }
}

pub fn output_device_names() -> Vec<String> {
    let host = cpal::default_host();
    host.output_devices()
        .map(|devices| devices.map(|device| device_label(&device)).collect())
        .unwrap_or_default()
}

fn start_stream(
    cmd_rx: Receiver<Command>,
    note_tx: Sender<FinishedNote>,
    position: Arc<AtomicU64>,
    playing: Arc<AtomicBool>,
    recording: Arc<AtomicBool>,
    counting: Arc<AtomicBool>,
    lights: Arc<NoteLights>,
    shelf: FontShelf,
    preferred: Option<&str>,
) -> Result<(String, cpal::Stream, f32), String> {
    let host = cpal::default_host();
    let (device, config, name) = pick_device(&host, preferred)?;
    let sample_rate = config.sample_rate() as f32;
    let channels = config.channels() as usize;
    let stream_config = config.config();
    let mut state = AudioState::new(cmd_rx, note_tx, lights, shelf, sample_rate);
    state.position_out = Arc::clone(&position);
    state.playing_out = Arc::clone(&playing);
    state.recording_out = Arc::clone(&recording);
    state.counting_out = Arc::clone(&counting);

    let err_fn = |err| eprintln!("jackdaw audio: {err}");
    let stream = match config.sample_format() {
        cpal::SampleFormat::F32 => {
            build_stream::<f32>(&device, stream_config, channels, state, err_fn)
        }
        cpal::SampleFormat::I16 => {
            build_stream::<i16>(&device, stream_config, channels, state, err_fn)
        }
        cpal::SampleFormat::U16 => {
            build_stream::<u16>(&device, stream_config, channels, state, err_fn)
        }
        other => {
            return Err(format!(
                "This audio device uses {other}, which JackDaw cannot play yet."
            ));
        }
    }
    .map_err(|err| format!("Could not open audio: {err}"))?;

    stream
        .play()
        .map_err(|err| format!("Could not start audio: {err}"))?;
    Ok((name, stream, sample_rate))
}

fn build_stream<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    channels: usize,
    mut state: AudioState,
    err_fn: impl FnMut(cpal::Error) + Send + 'static,
) -> Result<cpal::Stream, cpal::Error>
where
    T: Sample + SizedSample + FromSample<f32>,
{
    device.build_output_stream(
        config,
        move |data: &mut [T], _| {
            state.drain();
            for frame in data.chunks_mut(channels.max(1)) {
                let sample = state.next_sample().clamp(-1.0, 1.0);
                let converted = T::from_sample(sample);
                for channel in frame.iter_mut() {
                    *channel = converted;
                }
            }
            state.publish();
        },
        err_fn,
        Some(Duration::from_millis(8)),
    )
}

fn device_label(device: &cpal::Device) -> String {
    device
        .description()
        .map(|info| info.name().to_string())
        .unwrap_or_else(|_| "Audio".to_string())
}

fn pick_device(
    host: &cpal::Host,
    preferred: Option<&str>,
) -> Result<(cpal::Device, cpal::SupportedStreamConfig, String), String> {
    let devices = host
        .output_devices()
        .map_err(|err| format!("Could not list audio devices: {err}"))?
        .collect::<Vec<_>>();
    if devices.is_empty() {
        return Err("No audio output device was found.".to_string());
    }
    if let Some(want) = preferred {
        let names = devices.iter().map(device_label).collect::<Vec<_>>();
        let Some(index) = names.iter().position(|name| name == want) else {
            return Err(format!("Could not find the output \"{want}\"."));
        };
        let device = devices.into_iter().nth(index).unwrap();
        let name = device_label(&device);
        let config = device
            .default_output_config()
            .map_err(|err| format!("Could not configure {name}: {err}"))?;
        return Ok((device, config, name));
    }
    let override_name = std::env::var("JACKDAW_AUDIO_DEVICE").ok();
    let mut best: Option<usize> = None;
    let mut best_score = i32::MIN;
    let mut names = Vec::new();
    for (index, device) in devices.iter().enumerate() {
        let name = device_label(device);
        names.push(name.clone());
        let lower = name.to_lowercase();
        if let Some(want) = &override_name {
            if lower.contains(&want.to_lowercase()) && best.is_none() {
                best = Some(index);
                best_score = i32::MAX;
            }
            continue;
        }
        let mut score = 10;
        if lower.contains("pipewire") {
            score += 100;
        }
        if lower.contains("pulse") {
            score += 80;
        }
        if lower.contains("default") {
            score += 40;
        }
        if lower.contains("generic") || lower.contains("analog") || lower.contains("speaker") {
            score += 30;
        }
        if lower.contains("hdmi") {
            score -= 50;
        }
        if score > best_score {
            best_score = score;
            best = Some(index);
        }
    }
    let Some(index) = best else {
        return Err(format!(
            "JACKDAW_AUDIO_DEVICE did not match any output. Devices: {}",
            names.join(", ")
        ));
    };
    let device = devices.into_iter().nth(index).unwrap();
    let name = device_label(&device);
    let config = device
        .default_output_config()
        .map_err(|err| format!("Could not configure {name}: {err}"))?;
    Ok((device, config, name))
}

struct AudioState {
    cmd_rx: Receiver<Command>,
    note_tx: Sender<FinishedNote>,
    lights: Arc<NoteLights>,
    song: Song,
    mixer: Mixer,
    fx: FxRack,
    sr: f32,
    position: f64,
    playing: bool,
    recording: bool,
    counting: bool,
    count_pos: f64,
    pedal: bool,
    button_sustain: bool,
    sustained: Vec<u8>,
    live: Vec<LiveNote>,
    smooth_gain: Vec<f32>,
    metro_env: f32,
    metro_phase: f32,
    metro_freq: f32,
    position_out: Arc<AtomicU64>,
    playing_out: Arc<AtomicBool>,
    recording_out: Arc<AtomicBool>,
    counting_out: Arc<AtomicBool>,
    shelf: FontShelf,
    fonts: HashMap<String, Arc<SoundFont>>,
    sf: Vec<Option<SfSlot>>,
    seq_sf: Vec<SeqSf>,
    live_sf: Vec<(u8, usize)>,
    preview: Vec<f32>,
    preview_at: usize,
}

impl AudioState {
    fn new(
        cmd_rx: Receiver<Command>,
        note_tx: Sender<FinishedNote>,
        lights: Arc<NoteLights>,
        shelf: FontShelf,
        sr: f32,
    ) -> Self {
        Self {
            cmd_rx,
            note_tx,
            lights,
            song: Song::blank(),
            mixer: Mixer::new(),
            fx: FxRack::new(),
            sr,
            position: 0.0,
            playing: false,
            recording: false,
            counting: false,
            count_pos: 0.0,
            pedal: false,
            button_sustain: false,
            sustained: Vec::new(),
            live: Vec::new(),
            smooth_gain: vec![0.8; 8],
            metro_env: 0.0,
            metro_phase: 0.0,
            metro_freq: 1200.0,
            position_out: Arc::new(AtomicU64::new(0)),
            playing_out: Arc::new(AtomicBool::new(false)),
            recording_out: Arc::new(AtomicBool::new(false)),
            counting_out: Arc::new(AtomicBool::new(false)),
            shelf,
            fonts: HashMap::new(),
            sf: Vec::new(),
            seq_sf: Vec::new(),
            live_sf: Vec::new(),
            preview: Vec::new(),
            preview_at: 0,
        }
    }

    fn drain(&mut self) {
        loop {
            match self.cmd_rx.try_recv() {
                Ok(Command::SetSong(song)) => self.apply_song(song),
                Ok(Command::Play) => self.play(),
                Ok(Command::Stop) => self.stop(),
                Ok(Command::Record { count_in }) => self.record(count_in),
                Ok(Command::Seek(beat)) => self.seek(beat),
                Ok(Command::Midi(event)) => self.on_midi(event),
                Ok(Command::Preview(samples)) => {
                    self.preview = samples;
                    self.preview_at = 0;
                }
                Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => break,
            }
        }
        self.pull_fonts();
        self.sync_synths();
    }

    fn publish(&self) {
        self.position_out
            .store(self.position.to_bits(), Ordering::Relaxed);
        self.playing_out.store(self.playing, Ordering::Relaxed);
        self.recording_out
            .store(self.recording, Ordering::Relaxed);
        self.counting_out.store(self.counting, Ordering::Relaxed);
    }

    fn apply_song(&mut self, song: Song) {
        self.song = song;
        let song = self.song.clone();
        let released = self.mixer.retarget_seq(|id| {
            find_note(&song, id).map(|note| note.end())
        });
        self.lights.off_many(&released);
        self.retarget_sf();
        if self.smooth_gain.len() < self.song.tracks.len() {
            self.smooth_gain.resize(self.song.tracks.len(), 0.8);
        }
    }

    fn play(&mut self) {
        if self.counting {
            return;
        }
        self.rewind_if_at_end();
        self.recording = false;
        self.finish_takes();
        self.playing = true;
        self.click_if_on_downbeat();
        self.trigger_spanning();
    }

    fn stop(&mut self) {
        self.playing = false;
        self.recording = false;
        self.counting = false;
        self.finish_takes();
        self.release_arranged();
    }

    fn record(&mut self, count_in: bool) {
        if self.recording {
            self.recording = false;
            self.finish_takes();
            return;
        }
        if count_in && !self.playing {
            self.counting = true;
            self.count_pos = 0.0;
            self.playing = false;
            self.recording = false;
            self.click(true);
            return;
        }
        self.begin_recording();
    }

    fn begin_recording(&mut self) {
        self.rewind_if_at_end();
        self.counting = false;
        self.playing = true;
        self.recording = true;
        self.click_if_on_downbeat();
        self.trigger_spanning();
        for note in &mut self.live {
            if note.start.is_none() {
                note.start = Some(self.position);
            }
        }
    }

    fn seek(&mut self, beat: f64) {
        self.release_arranged();
        self.position = beat.max(0.0);
        if self.song.loop_enabled {
            let end = self.loop_end();
            if end > 0.0 {
                self.position %= end;
            }
        }
        if self.playing {
            self.trigger_spanning();
        }
    }

    fn on_midi(&mut self, event: MidiEvent) {
        match event {
            MidiEvent::NoteOn { pitch, velocity } => self.note_on(pitch, velocity),
            MidiEvent::NoteOff { pitch } => self.note_off(pitch),
            MidiEvent::Pedal(down) => {
                self.pedal = down;
                self.refresh_sustain();
            }
            MidiEvent::SustainButton(down) => {
                self.button_sustain = down;
                self.refresh_sustain();
            }
        }
    }

    fn holding(&self) -> bool {
        self.pedal || self.button_sustain
    }

    fn note_on(&mut self, pitch: u8, velocity: u8) {
        // A second note-on while the key is already down used to finish the
        // take at once, so the recording was a tap no matter how long it was held.
        if let Some(index) = self.live.iter().position(|note| note.pitch == pitch) {
            if self.recording && self.live[index].start.is_none() {
                self.live[index].start = Some(self.position);
            }
            let track = self.live[index].track;
            if !self.live_held(pitch) {
                self.spawn_live(pitch, velocity, track);
                self.lights.on(pitch);
            }
            return;
        }
        let track = self.armed();
        self.spawn_live(pitch, velocity, track);
        self.lights.on(pitch);
        let start = if self.recording { Some(self.position) } else { None };
        self.live.push(LiveNote {
            pitch,
            velocity,
            track,
            start,
        });
    }

    fn spawn_live(&mut self, pitch: u8, velocity: u8, track: usize) {
        let Some(instrument) = self.song.tracks.get(track).map(|t| t.instrument) else {
            return;
        };
        if self.song.tracks[track].patch.is_some() {
            if self.sf.get(track).and_then(|slot| slot.as_ref()).is_some() {
                self.sf_note_on(track, pitch, velocity.max(1));
                self.live_sf.push((pitch, track));
            }
            return;
        }
        let voice = Voice::trigger(
            instrument,
            pitch,
            velocity.max(1),
            self.sr,
            track,
            0,
            Owner::Live,
            0.0,
        );
        if let Some(replaced) = self.mixer.trigger(voice) {
            self.lights.off(replaced);
        }
    }

    fn note_off(&mut self, pitch: u8) {
        if self.holding() {
            if !self.sustained.contains(&pitch) {
                self.sustained.push(pitch);
            }
            return;
        }
        self.end_live(pitch, true);
    }

    fn refresh_sustain(&mut self) {
        if self.holding() {
            return;
        }
        let pitches = std::mem::take(&mut self.sustained);
        for pitch in pitches {
            self.end_live(pitch, true);
        }
    }

    fn end_live(&mut self, pitch: u8, release_voice: bool) {
        if let Some(index) = self.live.iter().position(|note| note.pitch == pitch) {
            let note = self.live.remove(index);
            if release_voice {
                let sf_tracks: Vec<usize> = self
                    .live_sf
                    .iter()
                    .filter(|(held, _)| *held == pitch)
                    .map(|(_, track)| *track)
                    .collect();
                if !sf_tracks.is_empty() {
                    self.live_sf.retain(|(held, _)| *held != pitch);
                    for track in sf_tracks {
                        self.sf_note_off(track, pitch);
                    }
                    self.lights.off(pitch);
                } else if self.mixer.release_live_pitch(pitch) {
                    self.lights.off(pitch);
                }
            }
            if let Some(start) = note.start {
                if self.recording {
                    self.emit(note.track, note.velocity, pitch, start, self.position);
                }
            }
        }
        self.sustained.retain(|p| *p != pitch);
    }

    fn finish_takes(&mut self) {
        let pending: Vec<_> = self
            .live
            .iter_mut()
            .filter_map(|note| {
                note.start
                    .take()
                    .map(|start| (note.track, note.pitch, note.velocity, start))
            })
            .collect();
        for (track, pitch, velocity, start) in pending {
            self.emit(track, velocity, pitch, start, self.position);
        }
    }

    fn split_takes_at_loop(&mut self, loop_end: f64) {
        let pending: Vec<_> = self
            .live
            .iter()
            .filter_map(|note| {
                note.start
                    .map(|start| (note.track, note.pitch, note.velocity, start))
            })
            .collect();
        for note in &mut self.live {
            if note.start.is_some() {
                note.start = Some(0.0);
            }
        }
        for (track, pitch, velocity, start) in pending {
            self.emit(track, velocity, pitch, start, loop_end);
        }
    }

    fn emit(&self, track: usize, velocity: u8, pitch: u8, mut start: f64, mut end: f64) {
        if end < start {
            end = self.loop_end().max(start);
        }
        let division = self.song.quantize_division;
        let mut duration = end - start;
        if self.song.quantize_record {
            start = snap_beat(start, division);
            duration = (end - start).max(0.05);
        }
        duration = duration.clamp(0.05, 64.0);
        let _ = self.note_tx.send(FinishedNote {
            track,
            pitch,
            velocity,
            start,
            duration,
        });
    }

    fn armed(&self) -> usize {
        let len = self.song.tracks.len();
        if len == 0 {
            0
        } else {
            self.song.armed.min(len - 1)
        }
    }

    fn loop_end(&self) -> f64 {
        self.song.loop_end_beats()
    }

    /// A finished take sits on the end bar. The next play or record starts over.
    fn rewind_if_at_end(&mut self) {
        if self.song.loop_enabled {
            return;
        }
        let end = self.loop_end();
        if end > 0.0 && self.position >= end - 1e-6 {
            self.position = 0.0;
        }
    }

    fn step(&self) -> f64 {
        (self.song.bpm.clamp(40.0, 240.0) as f64 / 60.0) / self.sr as f64
    }

    fn next_sample(&mut self) -> f32 {
        if self.counting {
            self.advance_count_in();
        } else if self.playing {
            self.advance_song();
        }
        self.mix()
    }

    fn advance_count_in(&mut self) {
        let prev = self.count_pos;
        self.count_pos += self.step();
        self.metro_between(prev, self.count_pos, true);
        if self.count_pos >= 4.0 {
            self.position = 0.0;
            self.begin_recording();
        }
    }

    fn advance_song(&mut self) {
        let prev = self.position;
        let step = self.step();
        let end = self.loop_end();
        self.position += step;
        if end > 0.0 && self.position >= end {
            self.handle_range(prev, end);
            self.metro_between(prev, end, false);
            if self.song.loop_enabled {
                if self.recording {
                    self.split_takes_at_loop(end);
                }
                self.release_arranged();
                self.position -= end;
                if self.position >= end {
                    self.position %= end;
                }
                self.handle_range(0.0, self.position);
                self.metro_between(0.0, self.position, false);
            } else {
                self.position = end;
                self.stop();
            }
            return;
        }
        self.handle_range(prev, self.position);
        self.metro_between(prev, self.position, false);
    }

    fn handle_range(&mut self, from: f64, to: f64) {
        if to <= from {
            return;
        }
        let tracks = self.song.tracks.len();
        for track_index in 0..tracks {
            if !self.song.audible(track_index) {
                continue;
            }
            let notes = self.song.tracks[track_index].notes.len();
            for note_index in 0..notes {
                let start = self.song.tracks[track_index].notes[note_index].start;
                let end = start + self.song.tracks[track_index].notes[note_index].duration;
                let pitch = self.song.tracks[track_index].notes[note_index].pitch;
                let velocity = self.song.tracks[track_index].notes[note_index].velocity;
                let id = note_id(track_index, pitch, start);
                if start >= from && start < to {
                    self.seq_on(track_index, pitch, velocity, end, id);
                }
                if end >= from && end < to {
                    if self.song.tracks[track_index].patch.is_some() {
                        if let Some(off) = self.sf_release_id(id) {
                            self.lights.off(off);
                        }
                    } else if let Some(off) = self.mixer.release_id(id) {
                        self.lights.off(off);
                    }
                }
            }
        }
    }

    fn trigger_spanning(&mut self) {
        let position = self.position;
        let tracks = self.song.tracks.len();
        for track_index in 0..tracks {
            if !self.song.audible(track_index) {
                continue;
            }
            if self.song.tracks[track_index].uses_drums() {
                continue;
            }
            let notes = self.song.tracks[track_index].notes.len();
            for note_index in 0..notes {
                let start = self.song.tracks[track_index].notes[note_index].start;
                let end = start + self.song.tracks[track_index].notes[note_index].duration;
                if position < start || position >= end {
                    continue;
                }
                let pitch = self.song.tracks[track_index].notes[note_index].pitch;
                let velocity = self.song.tracks[track_index].notes[note_index].velocity;
                let id = note_id(track_index, pitch, start);
                self.seq_on(track_index, pitch, velocity, end, id);
            }
        }
    }

    fn seq_on(&mut self, track: usize, pitch: u8, velocity: u8, end: f64, id: u64) {
        let Some(instrument) = self.song.tracks.get(track).map(|t| t.instrument) else {
            return;
        };
        if self.song.tracks[track].patch.is_some() {
            if self.sf.get(track).and_then(|slot| slot.as_ref()).is_none() {
                return;
            }
            if let Some(old) = self.sf_release_id(id) {
                self.lights.off(old);
            }
            self.sf_note_on(track, pitch, velocity.max(1));
            self.seq_sf.push(SeqSf { id, track, pitch });
            self.lights.on(pitch);
            return;
        }
        // Drop a previous voice with this id so a loop does not stack copies.
        if let Some(old) = self.mixer.release_id(id) {
            self.lights.off(old);
        }
        let voice = Voice::trigger(
            instrument,
            pitch,
            velocity,
            self.sr,
            track,
            id,
            Owner::Seq,
            end,
        );
        if let Some(replaced) = self.mixer.trigger(voice) {
            self.lights.off(replaced);
        }
        self.lights.on(pitch);
    }

    fn click_if_on_downbeat(&mut self) {
        if !self.song.metronome {
            return;
        }
        let frac = self.position.fract();
        if frac < 0.03 || frac > 0.97 {
            let beat = self.position.round() as i64;
            self.click(beat.rem_euclid(4) == 0);
        }
    }

    fn metro_between(&mut self, start: f64, end: f64, _force: bool) {
        if !self.song.metronome && !self.counting {
            return;
        }
        // Click each integer beat that this window crosses, but not the beat we
        // already clicked at the left edge.
        let mut beat = start.floor() as i64;
        if (beat as f64) <= start {
            beat += 1;
        }
        while (beat as f64) <= end + 1e-9 {
            self.click(beat.rem_euclid(4) == 0);
            beat += 1;
        }
    }

    fn click(&mut self, accent: bool) {
        self.metro_env = if accent { 0.85 } else { 0.42 };
        self.metro_freq = if accent { 1760.0 } else { 1174.0 };
        self.metro_phase = 0.0;
    }

    fn mix(&mut self) -> f32 {
        let master = self.song.master.clamp(0.0, 1.0);
        self.update_gains();
        let n = self.song.tracks.len().min(192);
        let mut settings = [TrackFx::default(); 192];
        let mut gains = [0.0f32; 192];
        let mut buses = [0.0f32; 192];
        for index in 0..n {
            settings[index] = self.song.tracks[index].fx;
            gains[index] = self.smooth_gain.get(index).copied().unwrap_or(0.0);
        }
        let sr = self.sr;
        let bpm = self.song.bpm;
        self.mixer.render_tracks(sr, &mut buses[..n]);
        for index in 0..n {
            if let Some(Some(slot)) = self.sf.get_mut(index) {
                let mut left = [0.0];
                let mut right = [0.0];
                slot.synth.render(&mut left, &mut right);
                buses[index] += (left[0] + right[0]) * SOUND_GAIN;
            }
        }
        let mut sample = 0.0;
        for index in 0..n {
            sample += self
                .fx
                .process(index, buses[index] * gains[index], sr, &settings[index], bpm);
        }
        if self.preview_at < self.preview.len() {
            sample += self.preview[self.preview_at];
            self.preview_at += 1;
        }
        let click = metronome_sample(
            &mut self.metro_env,
            &mut self.metro_phase,
            self.metro_freq,
            sr,
        );
        ((sample + click) * master * 1.15).tanh()
    }

    fn live_held(&self, pitch: u8) -> bool {
        self.mixer.live_held(pitch) || self.live_sf.iter().any(|(held, _)| *held == pitch)
    }

    fn release_arranged(&mut self) {
        let mut released = self.mixer.release_all_seq();
        released.extend(self.release_sf_seq());
        self.lights.off_many(&released);
    }

    fn release_sf_seq(&mut self) -> Vec<u8> {
        let notes = std::mem::take(&mut self.seq_sf);
        let mut pitches = Vec::with_capacity(notes.len());
        for note in notes {
            self.sf_note_off(note.track, note.pitch);
            pitches.push(note.pitch);
        }
        pitches
    }

    fn retarget_sf(&mut self) {
        let stale: Vec<u64> = self
            .seq_sf
            .iter()
            .filter(|note| find_note(&self.song, note.id).is_none())
            .map(|note| note.id)
            .collect();
        let mut pitches = Vec::new();
        for id in stale {
            if let Some(pitch) = self.sf_release_id(id) {
                pitches.push(pitch);
            }
        }
        self.lights.off_many(&pitches);
    }

    fn sf_release_id(&mut self, id: u64) -> Option<u8> {
        let index = self.seq_sf.iter().position(|note| note.id == id)?;
        let note = self.seq_sf.remove(index);
        self.sf_note_off(note.track, note.pitch);
        Some(note.pitch)
    }

    fn sf_note_on(&mut self, track: usize, pitch: u8, velocity: u8) {
        let Some(slot) = self.sf.get_mut(track).and_then(|slot| slot.as_mut()) else {
            return;
        };
        let channel = if slot.bank >= 128 { 9 } else { 0 };
        slot.synth.note_on(channel, pitch as i32, velocity as i32);
    }

    fn sf_note_off(&mut self, track: usize, pitch: u8) {
        let Some(slot) = self.sf.get_mut(track).and_then(|slot| slot.as_mut()) else {
            return;
        };
        let channel = if slot.bank >= 128 { 9 } else { 0 };
        slot.synth.note_off(channel, pitch as i32);
    }

    fn sf_silence_track(&mut self, track: usize) {
        if let Some(slot) = self.sf.get_mut(track).and_then(|slot| slot.as_mut()) {
            slot.synth.note_off_all(true);
        }
        let mut pitches = Vec::new();
        self.seq_sf.retain(|note| {
            if note.track == track {
                pitches.push(note.pitch);
                false
            } else {
                true
            }
        });
        self.live_sf.retain(|(pitch, held_track)| {
            if *held_track == track {
                pitches.push(*pitch);
                false
            } else {
                true
            }
        });
        self.lights.off_many(&pitches);
    }

    fn pull_fonts(&mut self) {
        let Ok(shelf) = self.shelf.try_lock() else {
            return;
        };
        let mut changed = Vec::new();
        for (id, font) in shelf.iter() {
            let stale = match self.fonts.get(id) {
                Some(have) => !Arc::ptr_eq(have, font),
                None => true,
            };
            if stale {
                changed.push(id.clone());
                self.fonts.insert(id.clone(), Arc::clone(font));
            }
        }
        drop(shelf);
        if changed.is_empty() {
            return;
        }
        let tracks = self.song.tracks.len().min(self.sf.len());
        for track in 0..tracks {
            let uses = self.song.tracks[track]
                .patch
                .as_ref()
                .map(|patch| changed.iter().any(|id| id == &patch.pack))
                .unwrap_or(false);
            if uses {
                self.sf_silence_track(track);
                self.sf[track] = None;
            }
        }
    }

    fn sync_synths(&mut self) {
        let count = self.song.tracks.len();
        while self.sf.len() > count {
            let track = self.sf.len() - 1;
            self.sf_silence_track(track);
            self.sf.pop();
        }
        self.sf.resize_with(count, || None);
        for index in 0..count {
            let Some(patch) = self.song.tracks[index].patch.clone() else {
                if self.sf[index].is_some() {
                    self.sf_silence_track(index);
                    self.sf[index] = None;
                }
                continue;
            };
            if slot_matches(self.sf[index].as_ref(), &patch) {
                continue;
            }
            if self.sf[index].is_some() {
                self.sf_silence_track(index);
                self.sf[index] = None;
            }
            let Some(font) = self.fonts.get(&patch.pack).cloned() else {
                continue;
            };
            if let Some(slot) = build_slot(&font, self.sr, &patch) {
                self.sf[index] = Some(slot);
                self.retrigger_track(index);
            }
        }
    }

    fn retrigger_track(&mut self, track: usize) {
        let held: Vec<(u8, u8)> = self
            .live
            .iter()
            .filter(|note| note.track == track)
            .map(|note| (note.pitch, note.velocity))
            .collect();
        for (pitch, velocity) in held {
            self.sf_note_on(track, pitch, velocity.max(1));
            if !self
                .live_sf
                .iter()
                .any(|(held, held_track)| *held == pitch && *held_track == track)
            {
                self.live_sf.push((pitch, track));
            }
        }
        if !self.playing {
            return;
        }
        let drums = self
            .song
            .tracks
            .get(track)
            .map(|item| item.uses_drums())
            .unwrap_or(false);
        if drums {
            return;
        }
        let position = self.position;
        let notes: Vec<(u8, u8, f64, u64)> = self
            .song
            .tracks
            .get(track)
            .map(|item| {
                item.notes
                    .iter()
                    .filter(|note| position >= note.start && position < note.end())
                    .map(|note| {
                        (
                            note.pitch,
                            note.velocity,
                            note.end(),
                            note_id(track, note.pitch, note.start),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        for (pitch, velocity, end, id) in notes {
            self.seq_on(track, pitch, velocity, end, id);
        }
    }

    fn update_gains(&mut self) {
        let any_solo = self.song.any_solo();
        if self.smooth_gain.len() < self.song.tracks.len() {
            self.smooth_gain.resize(self.song.tracks.len(), 0.0);
        }
        for (index, track) in self.song.tracks.iter().enumerate() {
            let audible = !track.muted && (!any_solo || track.solo);
            let target = if audible {
                track.volume.clamp(0.0, 1.0)
            } else {
                0.0
            };
            let current = self.smooth_gain[index];
            self.smooth_gain[index] = current + (target - current) * 0.002;
        }
    }
}

/// Render the whole song once, with effect tails, as 16-bit stereo WAV.
pub fn render_wav(song: &Song, shelf: &FontShelf) -> Vec<u8> {
    let rate = 44_100u32;
    let samples = render_samples(song, rate, shelf);
    wav_pcm16_stereo(&samples, rate)
}

fn render_samples(song: &Song, rate: u32, shelf: &FontShelf) -> Vec<f32> {
    let (_cmd_tx, cmd_rx) = mpsc::channel();
    let (note_tx, _note_rx) = mpsc::channel();
    let mut state = AudioState::new(
        cmd_rx,
        note_tx,
        Arc::new(NoteLights::new()),
        Arc::clone(shelf),
        rate as f32,
    );
    let mut song = song.arranged();
    song.loop_enabled = false;
    song.metronome = false;
    song.count_in = false;
    state.apply_song(song);
    state.pull_fonts();
    state.sync_synths();
    state.play();
    let beats = state.loop_end().max(0.0);
    let bpm = state.song.bpm.clamp(40.0, 240.0) as f64;
    let song_samples = (beats * 60.0 / bpm * rate as f64) as usize + rate as usize;
    let tail = rate as usize * 3;
    let total = (song_samples + tail).min(rate as usize * 60 * 20);
    let mut samples = Vec::with_capacity(total);
    for _ in 0..total {
        samples.push(state.next_sample());
    }
    samples
}

fn wav_pcm16_stereo(mono: &[f32], rate: u32) -> Vec<u8> {
    let mut data = Vec::with_capacity(mono.len() * 4);
    for sample in mono {
        let value = (sample.clamp(-1.0, 1.0) * 32_767.0).round() as i16;
        let bytes = value.to_le_bytes();
        data.extend_from_slice(&bytes);
        data.extend_from_slice(&bytes);
    }
    let data_len = data.len() as u32;
    let mut out = Vec::with_capacity(44 + data.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 4).to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    out.extend(data);
    out
}

fn slot_matches(slot: Option<&SfSlot>, patch: &SoundPatch) -> bool {
    slot.map(|slot| {
        slot.pack == patch.pack && slot.bank == patch.bank && slot.preset == patch.preset
    })
    .unwrap_or(false)
}

fn build_slot(font: &Arc<SoundFont>, sample_rate: f32, patch: &SoundPatch) -> Option<SfSlot> {
    let settings = SynthesizerSettings::new(sample_rate.round() as i32);
    let mut synth = Synthesizer::new(font, &settings).ok()?;
    program_synth(&mut synth, patch.bank, patch.preset);
    Some(SfSlot {
        synth,
        pack: patch.pack.clone(),
        bank: patch.bank,
        preset: patch.preset,
    })
}

fn note_id(track: usize, pitch: u8, start: f64) -> u64 {
    let start_ms = (start.max(0.0) * 1000.0).round() as u64 & 0xFF_FFFF_FFFF;
    ((track as u64) << 48) | ((pitch as u64) << 40) | start_ms
}

fn find_note(song: &Song, id: u64) -> Option<&Note> {
    let track = (id >> 48) as usize;
    let pitch = ((id >> 40) & 0xFF) as u8;
    let start_ms = id & 0xFF_FFFF_FFFF;
    song.tracks.get(track)?.notes.iter().find(|note| {
        note.pitch == pitch && (note.start.max(0.0) * 1000.0).round() as u64 == start_ms
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn harness() -> (AudioState, Receiver<FinishedNote>) {
        let (_cmd_tx, cmd_rx) = mpsc::channel();
        let (note_tx, note_rx) = mpsc::channel();
        let mut state = AudioState::new(
            cmd_rx,
            note_tx,
            Arc::new(NoteLights::new()),
            crate::library::empty_shelf(),
            48_000.0,
        );
        let mut song = Song::blank();
        song.metronome = false;
        song.loop_enabled = false;
        song.tracks[0].notes.push(Note::new(60, 0.0, 1.0));
        state.apply_song(song);
        (state, note_rx)
    }

    #[test]
    fn sequencer_plays_a_note_then_lets_it_go() {
        let (mut state, _notes) = harness();
        state.play();
        let mut during = 0.0;
        let samples = (0.4 * 48_000.0) as usize;
        for _ in 0..samples {
            let s = state.next_sample();
            assert!(s.is_finite());
            during += s * s;
        }
        assert!(during > 0.2, "expected the piano note to be audible, got {during}");

        // Jump past the one-beat note (1 beat at 96 bpm is 0.625s) and let the damper finish.
        state.seek(3.0);
        state.play();
        for _ in 0..(48_000 * 2) {
            let _ = state.next_sample();
        }
        let mut after = 0.0;
        for _ in 0..(48_000 / 4) {
            after += state.next_sample().powi(2);
        }
        assert!(after < during * 0.05, "sound continued after the note, {after} vs {during}");
    }

    #[test]
    fn recording_keeps_a_note_until_the_key_lifts() {
        let (mut state, notes) = harness();
        state.song.tracks[0].notes.clear();
        state.record(false);
        state.note_on(64, 100);
        for _ in 0..8_000 {
            let _ = state.next_sample();
        }
        assert!(notes.try_recv().is_err(), "note was committed before note-off");
        state.note_off(64);
        let finished = notes.recv_timeout(Duration::from_millis(50)).unwrap();
        assert_eq!(finished.pitch, 64);
        assert!(finished.duration > 0.2, "held note was recorded as a tap ({})", finished.duration);
        assert_eq!(finished.track, state.song.armed);
    }

    #[test]
    fn a_repeated_note_on_does_not_cut_the_held_note() {
        let (mut state, notes) = harness();
        state.song.tracks[0].notes.clear();
        state.record(false);
        state.note_on(64, 100);
        for _ in 0..4_000 {
            let _ = state.next_sample();
        }
        state.note_on(64, 100);
        for _ in 0..20_000 {
            let _ = state.next_sample();
        }
        assert!(notes.try_recv().is_err(), "the extra note-on ended the take");
        state.note_off(64);
        let finished = notes.recv_timeout(Duration::from_millis(50)).unwrap();
        assert!(
            finished.duration > 0.5,
            "hold was chopped to {}",
            finished.duration
        );
    }

    #[test]
    fn example_band_is_audible() {
        let (mut state, _notes) = harness();
        let mut song = Song::example();
        song.metronome = false;
        state.apply_song(song);
        state.play();
        let mut energy = 0.0;
        for _ in 0..(48_000 * 2) {
            let sample = state.next_sample();
            assert!(sample.is_finite());
            energy += sample * sample;
        }
        assert!(energy > 5.0, "example song was too quiet ({energy})");
    }

    #[test]
    fn sustain_holds_the_note_until_the_pedal_lifts() {
        let (mut state, notes) = harness();
        state.record(false);
        state.on_midi(MidiEvent::Pedal(true));
        state.note_on(67, 90);
        state.note_off(67);
        assert!(notes.try_recv().is_err());
        for _ in 0..4_000 {
            let _ = state.next_sample();
        }
        state.on_midi(MidiEvent::Pedal(false));
        let finished = notes.recv_timeout(Duration::from_millis(50)).unwrap();
        assert!(finished.duration > 0.1);
    }

    #[test]
    fn recording_stops_at_the_end_unless_loop_is_on() {
        let (mut state, notes) = harness();
        state.song.loop_bars = 1;
        state.song.bpm = 240.0;
        state.song.loop_enabled = false;
        state.song.metronome = false;
        state.note_on(60, 100);
        state.record(false);
        let past_one_bar = 48_000 + 2_000;
        for _ in 0..past_one_bar {
            let _ = state.next_sample();
        }
        assert!(!state.playing, "playback kept going after the bar");
        assert!(!state.recording, "recording kept going after the bar");
        assert!(
            (state.position - 4.0).abs() < 0.05,
            "stopped at {}, not the end of the bar",
            state.position
        );
        let finished = notes.recv_timeout(Duration::from_millis(50)).unwrap();
        assert!(
            finished.start + finished.duration <= 4.05,
            "note ran past the bar: {} + {}",
            finished.start,
            finished.duration
        );

        state.song.loop_enabled = true;
        state.position = 0.0;
        state.record(false);
        for _ in 0..past_one_bar {
            let _ = state.next_sample();
        }
        assert!(state.playing && state.recording, "loop should keep the take going");
        assert!(
            state.position < 4.0,
            "loop did not wrap, position {}",
            state.position
        );
    }

    #[test]
    fn wav_export_is_a_wave_file() {
        let mut song = Song::blank();
        song.sections[0].bars = 1;
        song.tracks[0].notes.push(Note::new(60, 0.0, 0.5));
        song.store_current();
        let wav = render_wav(&song, &crate::library::empty_shelf());
        assert!(wav.starts_with(b"RIFF"));
        assert!(wav.windows(4).any(|chunk| chunk == b"WAVE"));
        assert!(wav.len() > 44 + 44_100);
    }
}
