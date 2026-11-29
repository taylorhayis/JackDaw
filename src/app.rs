//! The studio window. Tracks on top, the piano roll underneath, a keyboard at the bottom.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align2, Color32, FontId, Frame, Margin, Pos2, Rect, RichText, Sense, Stroke, Vec2,
};

use crate::engine::{Command, Engine, MidiEvent};
use crate::library::{megabytes, pack_name, Family, Library, ListedPreset, Pack, PackStatus};
use crate::midi_in::MidiHub;
use crate::song::{
    bar_beat_text, delete_region, grid_name, is_black_key, loop_region, note_name, shift_region,
    snap_beat, Instrument, Note, Section, Song, SoundPatch, Track, TrackFx, DRUM_ROWS, GRIDS,
    ICON_COUNT,
};

pub const INK: Color32 = Color32::from_rgb(44, 51, 56);
pub const PAPER: Color32 = Color32::from_rgb(246, 243, 236);
pub const PAPER_DARK: Color32 = Color32::from_rgb(232, 226, 214);
pub const HEADER: Color32 = Color32::from_rgb(36, 52, 58);
pub const CREAM: Color32 = Color32::from_rgb(244, 239, 230);
pub const PLAY_GREEN: Color32 = Color32::from_rgb(36, 150, 96);
pub const REC: Color32 = Color32::from_rgb(204, 64, 64);
pub const ACCENT: Color32 = Color32::from_rgb(61, 139, 122);
const MUTED: Color32 = Color32::from_rgb(120, 114, 104);

const TRACK_COLORS: [Color32; 8] = [
    Color32::from_rgb(224, 122, 95),
    Color32::from_rgb(61, 139, 122),
    Color32::from_rgb(214, 164, 42),
    Color32::from_rgb(92, 122, 214),
    Color32::from_rgb(168, 112, 204),
    Color32::from_rgb(214, 112, 140),
    Color32::from_rgb(70, 156, 196),
    Color32::from_rgb(214, 132, 70),
];

const HANDLE_W: f32 = 22.0;
const ICON_W: f32 = 36.0;
const NAME_W: f32 = 120.0;
const INST_W: f32 = 40.0;
const FX_W: f32 = 40.0;
const VOL_W: f32 = 96.0;
const MARK_W: f32 = 40.0;
const COL_GAP: f32 = 8.0;
const HEADER_W: f32 = HANDLE_W
    + ICON_W
    + NAME_W
    + INST_W
    + FX_W
    + VOL_W
    + MARK_W
    + MARK_W
    + COL_GAP * 7.0;
const LANE_H: f32 = 44.0;
const KEY_W: f32 = 64.0;
const RULER_H: f32 = 32.0;
const ZOOM_MIN: f64 = 4.0;
const ZOOM_MAX: f64 = 400.0;
const ROW_H: f32 = 16.0;

const PIANO_KEYS: &[(egui::Key, i32)] = &[
    (egui::Key::A, 0),
    (egui::Key::W, 1),
    (egui::Key::S, 2),
    (egui::Key::E, 3),
    (egui::Key::D, 4),
    (egui::Key::F, 5),
    (egui::Key::T, 6),
    (egui::Key::G, 7),
    (egui::Key::Y, 8),
    (egui::Key::H, 9),
    (egui::Key::U, 10),
    (egui::Key::J, 11),
    (egui::Key::K, 12),
    (egui::Key::O, 13),
    (egui::Key::L, 14),
    (egui::Key::P, 15),
];

const DRUM_KEYS: &[(egui::Key, u8)] = &[
    (egui::Key::A, 36),
    (egui::Key::S, 38),
    (egui::Key::D, 42),
    (egui::Key::F, 46),
    (egui::Key::G, 39),
    (egui::Key::H, 41),
    (egui::Key::J, 49),
    (egui::Key::K, 51),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Pointer,
    Pencil,
}

/// Top transport stays inside the open section. The section bar plays every section.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PlayScope {
    Section,
    Song,
}

#[derive(Clone, Copy)]
enum Drag {
    None,
    Move { index: usize, offset: f64 },
    Resize { index: usize },
    Paint { last_start: f64 },
}

/// Drag payload so a track reorder is not confused with a section reorder.
#[derive(Clone, Copy)]
struct TrackMove(usize);

/// A slice of one track, in beats local to the open section.
#[derive(Clone, Copy)]
struct LoopPick {
    track: usize,
    start: f64,
    end: f64,
}

/// Where a move started, so dragging stays attached to the original notes.
struct MoveDrag {
    grab: f64,
    start: f64,
    end: f64,
    notes: Vec<Note>,
}

pub struct Studio {
    engine: Engine,
    midi: MidiHub,
    song: Song,
    dirty: bool,
    tool: Tool,
    drag: Drag,
    gesture_undo: bool,
    selected_note: Option<usize>,
    view_beat: f64,
    px_per_beat: f64,
    top_pitch: i32,
    pitch_scroll: f32,
    octave: i32,
    sustain: bool,
    shift_down: bool,
    gui_notes: HashSet<u8>,
    /// Computer-key releases wait a moment, so a key-repeat gap does not chop the note.
    key_release_at: HashMap<u8, Instant>,
    /// After a click, ignore playhead section changes until the seek arrives.
    hold_section_until: Instant,
    /// Track whose piano roll is open. `None` is the thin arrangement view.
    expanded: Option<usize>,
    /// On-screen piano. Hidden unless asked for; a MIDI keyboard is the usual input.
    show_keys: bool,
    show_settings: bool,
    /// Track whose effects window is open.
    fx_track: Option<usize>,
    loop_pick: Option<LoopPick>,
    /// The highlighted slice can be dragged to a new place.
    edit_moving: bool,
    move_drag: Option<MoveDrag>,
    /// Beat of a loop handle while it is held, so a guide can meet the ruler.
    loop_guide: Option<f64>,
    ruler_rect: Rect,
    lanes_bottom: f32,
    play_scope: PlayScope,
    song_paused: bool,
    /// False until the user zooms by hand. The tracks then fit the open section.
    zoom_custom: bool,
    /// A track copied from any section, ready to paste as a new track.
    track_clip: Option<Track>,
    /// A section copied from the song, ready to paste as a new section.
    section_clip: Option<Section>,
    /// Effects copied from a track, ready to paste onto another.
    fx_clip: Option<TrackFx>,
    library: Library,
    undo: Vec<Song>,
    redo: Vec<Song>,
    message: String,
}

impl Studio {
    pub fn new() -> Self {
        let engine = Engine::new();
        let midi = MidiHub::new(engine.bus());
        let library = Library::new(engine.shelf());
        let studio = Self {
            engine,
            midi,
            library,
            song: Song::example(),
            dirty: true,
            tool: Tool::Pencil,
            drag: Drag::None,
            gesture_undo: false,
            selected_note: None,
            view_beat: 0.0,
            px_per_beat: 72.0,
            top_pitch: 72,
            pitch_scroll: 0.0,
            octave: 60,
            sustain: false,
            shift_down: false,
            gui_notes: HashSet::new(),
            key_release_at: HashMap::new(),
            hold_section_until: Instant::now(),
            expanded: None,
            show_keys: false,
            show_settings: false,
            fx_track: None,
            loop_pick: None,
            edit_moving: false,
            move_drag: None,
            loop_guide: None,
            ruler_rect: Rect::NOTHING,
            lanes_bottom: 0.0,
            play_scope: PlayScope::Section,
            song_paused: false,
            zoom_custom: false,
            track_clip: None,
            section_clip: None,
            fx_clip: None,
            undo: Vec::new(),
            redo: Vec::new(),
            message: String::new(),
        };
        studio
    }

    fn armed(&self) -> usize {
        self.song.armed.min(self.song.tracks.len().saturating_sub(1))
    }

    fn drums(&self) -> bool {
        self.song
            .tracks
            .get(self.armed())
            .map(|t| t.uses_drums())
            .unwrap_or(false)
    }

    fn push_undo(&mut self) {
        if self.gesture_undo {
            return;
        }
        self.song.store_current();
        self.redo.clear();
        self.undo.push(self.song.clone());
        if self.undo.len() > 40 {
            self.undo.remove(0);
        }
        self.gesture_undo = true;
    }

    fn undo(&mut self) {
        if let Some(previous) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.song, previous));
            self.song.sanitize();
            self.selected_note = None;
            self.drag = Drag::None;
            self.dirty = true;
        }
    }

    fn redo(&mut self) {
        if let Some(next) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.song, next));
            self.song.sanitize();
            self.selected_note = None;
            self.dirty = true;
        }
    }

    fn end_gesture(&mut self) {
        self.drag = Drag::None;
        self.gesture_undo = false;
    }

    fn flush(&mut self) {
        if self.dirty {
            self.song.sanitize();
            let playing = match self.play_scope {
                PlayScope::Section => self.song.for_section(),
                PlayScope::Song => self.song.arranged(),
            };
            self.engine.send(Command::SetSong(playing));
            self.dirty = false;
        }
    }

    fn shown_beat(&self) -> f64 {
        match self.play_scope {
            PlayScope::Section => self.engine.position().max(0.0),
            PlayScope::Song => self.local_beat(self.engine.position()).max(0.0),
        }
    }

    fn seek_local(&mut self, local: f64) {
        let beat = match self.play_scope {
            PlayScope::Section => local.max(0.0),
            PlayScope::Song => self.song_beat(local.max(0.0)),
        };
        self.engine.send(Command::Seek(beat));
    }

    fn toggle_section_play(&mut self) {
        let running = self.play_scope == PlayScope::Section
            && (self.engine.playing() || self.engine.recording() || self.engine.counting());
        if running {
            self.engine.send(Command::Stop);
            return;
        }
        self.play_section();
    }

    fn play_section(&mut self) {
        let switch = self.play_scope != PlayScope::Section;
        self.play_scope = PlayScope::Section;
        self.song_paused = false;
        if switch {
            self.dirty = true;
            self.flush();
            self.engine.send(Command::Seek(0.0));
        }
        self.engine.send(Command::Play);
    }

    fn stop_section(&mut self) {
        self.engine.send(Command::Stop);
        self.song_paused = false;
        if self.play_scope != PlayScope::Section {
            self.play_scope = PlayScope::Section;
            self.dirty = true;
            self.flush();
        }
        self.engine.send(Command::Seek(0.0));
    }

    fn play_song(&mut self) {
        let resume = self.play_scope == PlayScope::Song && self.song_paused;
        self.song_paused = false;
        if self.play_scope != PlayScope::Song || !resume {
            self.play_scope = PlayScope::Song;
            self.dirty = true;
            self.flush();
            if !resume {
                self.engine.send(Command::Seek(0.0));
            }
        }
        self.engine.send(Command::Play);
    }

    fn pause_song(&mut self) {
        self.engine.send(Command::Stop);
        self.song_paused = true;
    }

    fn stop_song(&mut self) {
        self.engine.send(Command::Stop);
        self.song_paused = false;
        self.play_scope = PlayScope::Song;
        self.dirty = true;
        self.select_section(0, false);
        self.flush();
        self.engine.send(Command::Seek(0.0));
    }

    fn replace_song(&mut self, song: Song) {
        self.undo.clear();
        self.redo.clear();
        self.song = song;
        self.song.sanitize();
        self.selected_note = None;
        self.drag = Drag::None;
        self.expanded = None;
        self.view_beat = 0.0;
        self.zoom_custom = false;
        self.dirty = true;
        self.flush();
        self.play_scope = PlayScope::Section;
        self.song_paused = false;
        self.engine.send(Command::Stop);
        self.engine.send(Command::Seek(0.0));
    }

    fn select_track(&mut self, index: usize) {
        if self.song.armed != index {
            self.song.armed = index;
            self.selected_note = None;
            self.drag = Drag::None;
            self.dirty = true;
        }
    }

    fn poll_recorded(&mut self) {
        for note in self.engine.poll_notes() {
            if self.play_scope == PlayScope::Section && note.track < self.song.tracks.len() {
                self.song.place_in_section(
                    note.track,
                    note.pitch,
                    note.start,
                    note.duration,
                    note.velocity,
                );
                self.dirty = true;
            }
        }
    }

    fn toggle_record(&mut self) {
        let recording = self.engine.recording();
        if !recording {
            if self.play_scope != PlayScope::Section {
                self.play_scope = PlayScope::Section;
                self.song_paused = false;
                self.dirty = true;
                self.flush();
                self.engine.send(Command::Seek(0.0));
            }
            self.gesture_undo = false;
            self.push_undo();
            self.gesture_undo = false;
        }
        let count_in = self.song.count_in && !self.engine.playing() && !recording;
        self.engine.send(Command::Record { count_in });
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        if self.show_settings || ctx.egui_wants_keyboard_input() {
            return;
        }
        let command = egui::Modifiers::COMMAND;
        if ctx.input_mut(|i| i.consume_key(command | egui::Modifiers::SHIFT, egui::Key::Z)) {
            self.redo();
        } else if ctx.input_mut(|i| i.consume_key(command, egui::Key::Z)) {
            self.undo();
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Space)) {
            if self.play_scope == PlayScope::Song {
                if self.engine.playing() || self.engine.recording() || self.engine.counting() {
                    self.pause_song();
                } else {
                    self.play_song();
                }
            } else {
                self.toggle_section_play();
            }
        }
        if ctx.input_mut(|i| i.consume_key(command, egui::Key::C)) {
            self.copy_track(self.armed());
        }
        if ctx.input_mut(|i| i.consume_key(command, egui::Key::V)) {
            self.paste_track(self.armed());
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::R)) {
            self.toggle_record();
        }
        if ctx.input_mut(|i| {
            i.consume_key(egui::Modifiers::NONE, egui::Key::Delete)
                || i.consume_key(egui::Modifiers::NONE, egui::Key::Backspace)
        }) {
            self.delete_selected();
        }
        let command_down = ctx.input(|i| i.modifiers.command || i.modifiers.ctrl);
        if !command_down {
            if ctx.input(|i| i.key_pressed(egui::Key::Z)) {
                self.octave = (self.octave - 12).max(36);
            }
            if ctx.input(|i| i.key_pressed(egui::Key::X)) {
                self.octave = (self.octave + 12).min(84);
            }
        }
    }

    fn menu_bar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::top("menu-bar")
            .frame(
                Frame::NONE
                    .fill(HEADER)
                    .inner_margin(Margin::symmetric(8, 4)),
            )
            .show(ui, |ui| {
                egui::MenuBar::new()
                    .style(menu_bar_style)
                    .ui(ui, |ui| {
                        ui.menu_button("File", |ui| {
                            menu_list_style(ui);
                            if ui.button("New").clicked() {
                                self.replace_song(Song::blank());
                                self.message.clear();
                                ui.close();
                            }
                            if ui.button("Open").clicked() {
                                self.open_song();
                                ui.close();
                            }
                            if ui.button("Save").clicked() {
                                self.save_song();
                                ui.close();
                            }
                            if ui.button("Example").clicked() {
                                self.replace_song(Song::example());
                                self.message.clear();
                                ui.close();
                            }
                            ui.separator();
                            ui.menu_button("Export", |ui| {
                                menu_list_style(ui);
                                if ui.button("MIDI…").clicked() {
                                    ui.close();
                                    self.export_midi();
                                }
                                if ui.button("WAV…").clicked() {
                                    ui.close();
                                    self.export_wav();
                                }
                            });
                            ui.separator();
                            ui.checkbox(&mut self.show_keys, "Keyboard")
                                .on_hover_text("Show the on-screen piano");
                        });
                        ui.menu_button("Edit", |ui| {
                            menu_list_style(ui);
                            let copy = ui.ctx().format_shortcut(&egui::KeyboardShortcut::new(
                                egui::Modifiers::COMMAND,
                                egui::Key::C,
                            ));
                            let paste = ui.ctx().format_shortcut(&egui::KeyboardShortcut::new(
                                egui::Modifiers::COMMAND,
                                egui::Key::V,
                            ));
                            if ui
                                .add(egui::Button::new("Copy").shortcut_text(copy))
                                .on_hover_text("Copy the selected track")
                                .clicked()
                            {
                                self.copy_track(self.armed());
                                ui.close();
                            }
                            if ui
                                .add_enabled(
                                    self.track_clip.is_some(),
                                    egui::Button::new("Paste").shortcut_text(paste),
                                )
                                .on_hover_text("Paste as a new track")
                                .clicked()
                            {
                                self.paste_track(self.armed());
                                ui.close();
                            }
                        });
                        if ui.button("Instruments").clicked() {
                            self.library.open = true;
                        }
                    });
            });
    }

    fn transport(&mut self, ui: &mut egui::Ui) {
        let frame = Frame::NONE
            .fill(HEADER)
            .inner_margin(Margin::symmetric(14, 10));
        egui::Panel::top("transport")
            .frame(frame)
            .show(ui, |ui| {
                ui.style_mut().visuals.override_text_color = Some(CREAM);
                ui.horizontal_wrapped(|ui| {
                    ui.heading(RichText::new("JackDaw").color(CREAM));
                    ui.add_space(8.0);
                    let section_running = self.play_scope == PlayScope::Section
                        && (self.engine.playing()
                            || self.engine.recording()
                            || self.engine.counting());
                    let play_label = if section_running { "Pause" } else { "Play" };
                    let play_color = if section_running {
                        Color32::from_rgb(24, 120, 78)
                    } else {
                        PLAY_GREEN
                    };
                    if cream_button(ui, play_label, play_color)
                        .on_hover_text("Play or pause this section")
                        .clicked()
                    {
                        self.toggle_section_play();
                    }
                    if cream_button(ui, "Stop", Color32::from_rgb(70, 90, 98))
                        .on_hover_text("Stop and go back to the start of this section")
                        .clicked()
                    {
                        self.stop_section();
                    }
                    let rec_label = if self.engine.counting() {
                        "Count…"
                    } else if self.engine.recording() {
                        "Recording"
                    } else {
                        "Record"
                    };
                    if cream_button(ui, rec_label, REC)
                        .on_hover_text("Record in this section")
                        .clicked()
                    {
                        self.toggle_record();
                    }
                    let pos = if self.engine.counting() {
                        "Ready".to_string()
                    } else {
                        bar_beat_text(self.shown_beat())
                    };
                    ui.label(RichText::new(format!("  {pos}")).size(22.0).strong().color(CREAM));
                    ui.add_space(8.0);
                    ui.label(RichText::new("BPM").color(CREAM));
                    let mut bpm = self.song.bpm;
                    let bpm_box = ui
                        .scope(|ui| {
                            ui.style_mut().visuals.override_text_color = Some(INK);
                            ui.add(egui::DragValue::new(&mut bpm).range(40.0..=240.0).speed(0.4))
                        })
                        .inner;
                    if bpm_box.changed() {
                        self.song.bpm = bpm;
                        self.dirty = true;
                    }
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui
                        .checkbox(&mut self.song.loop_enabled, "Loop")
                        .on_hover_text("On: repeat. Off: stop at the end. The buttons up here stay in this section. Whole Track plays every section.")
                        .changed()
                    {
                        self.dirty = true;
                    }
                    if ui.checkbox(&mut self.song.metronome, "Metronome").changed() {
                        self.dirty = true;
                    }
                    if ui.checkbox(&mut self.song.count_in, "Count-in").changed() {
                        self.dirty = true;
                    }
                    let quantize_label =
                        format!("Quantize {}", grid_name(self.song.quantize_division));
                    let quantize = ui
                        .checkbox(&mut self.song.quantize_record, quantize_label)
                        .on_hover_text("Right-click to pick 1/4, 1/8, 1/16…");
                    if quantize.changed() {
                        self.dirty = true;
                    }
                    self.quantize_menu(&quantize);
                    ui.label(RichText::new("Master").color(CREAM));
                    let mut master = self.song.master;
                    if ui
                        .add(egui::Slider::new(&mut master, 0.0..=1.0).show_value(false))
                        .changed()
                    {
                        self.song.master = master;
                        self.dirty = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ink_button(ui, "+").on_hover_text("Zoom in").clicked() {
                            self.nudge_zoom(1.25);
                        }
                        if ink_button(ui, "−").on_hover_text("Zoom out").clicked() {
                            self.nudge_zoom(1.0 / 1.25);
                        }
                        ui.label(RichText::new("Zoom").color(CREAM));
                        ui.add_space(16.0);
                        let mut bars = self
                            .song
                            .sections
                            .get(self.song.section)
                            .map(|section| section.bars)
                            .unwrap_or(self.song.loop_bars);
                        if ink_button(ui, "+").on_hover_text("More bars in this section").clicked() {
                            self.set_section_bars(self.song.section, (bars + 1).min(32));
                        }
                        let bars_box = ui
                            .scope(|ui| {
                                ui.style_mut().visuals.override_text_color = Some(INK);
                                ui.add(egui::DragValue::new(&mut bars).range(1..=32).speed(0.08))
                            })
                            .inner
                            .on_hover_text("How many bars this section lasts");
                        if bars_box.changed() {
                            self.set_section_bars(self.song.section, bars);
                        }
                        if ink_button(ui, "−").on_hover_text("Fewer bars in this section").clicked()
                            && bars > 1
                        {
                            self.set_section_bars(self.song.section, bars - 1);
                        }
                        ui.label(RichText::new("Bars").color(CREAM));
                    });
                });
            });
    }

    fn open_song(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("JackDaw song", &["jdaw", "json"])
            .pick_file()
        else {
            return;
        };
        match std::fs::read_to_string(&path) {
            Ok(text) => match Song::from_json(&text) {
                Ok(song) => {
                    self.replace_song(song);
                    self.message = format!("Opened {}", path.display());
                }
                Err(err) => self.message = format!("Could not read that song: {err}"),
            },
            Err(err) => self.message = format!("Could not open file: {err}"),
        }
    }

    fn save_song(&mut self) {
        let name = format!("{}.jdaw", slug(&self.song.title));
        let Some(path) = rfd::FileDialog::new()
            .add_filter("JackDaw song", &["jdaw"])
            .set_file_name(name)
            .save_file()
        else {
            return;
        };
        let path = if path.extension().is_none() {
            path.with_extension("jdaw")
        } else {
            path
        };
        match self.song.to_json() {
            Ok(json) => match std::fs::write(&path, json) {
                Ok(()) => self.message = format!("Saved {}", path.display()),
                Err(err) => self.message = format!("Could not save: {err}"),
            },
            Err(err) => self.message = format!("Could not save: {err}"),
        }
    }

    fn export_midi(&mut self) {
        self.song.store_current();
        let name = format!("{}.mid", slug(&self.song.title));
        let Some(path) = rfd::FileDialog::new()
            .add_filter("MIDI", &["mid", "midi"])
            .set_file_name(name)
            .save_file()
        else {
            return;
        };
        let path = if path.extension().is_none() {
            path.with_extension("mid")
        } else {
            path
        };
        match std::fs::write(&path, self.song.to_midi()) {
            Ok(()) => self.message = format!("Exported {}", path.display()),
            Err(err) => self.message = format!("Could not export: {err}"),
        }
    }

    fn export_wav(&mut self) {
        self.song.store_current();
        let name = format!("{}.wav", slug(&self.song.title));
        let Some(path) = rfd::FileDialog::new()
            .add_filter("WAV audio", &["wav"])
            .set_file_name(name)
            .save_file()
        else {
            return;
        };
        let path = if path.extension().is_none() {
            path.with_extension("wav")
        } else {
            path
        };
        let bytes = crate::engine::render_wav(&self.song, &self.engine.shelf());
        match std::fs::write(&path, bytes) {
            Ok(()) => self.message = format!("Exported {}", path.display()),
            Err(err) => self.message = format!("Could not export: {err}"),
        }
    }

    fn arrangement(&mut self, ui: &mut egui::Ui) {
        if self.loop_pick.is_some() {
            self.zoom_bar(ui);
            ui.add_space(4.0);
        }
        let rows = self.song.tracks.len() as f32;
        let natural = 60.0 + rows * (LANE_H + 4.0) + 40.0;
        let mut scroll = egui::ScrollArea::vertical();
        if self.expanded.is_some() {
            let cap = (ui.available_height() * 0.36).clamp(120.0, 280.0);
            scroll = scroll.max_height(natural.min(cap));
        }
        self.loop_guide = None;
        self.lanes_bottom = 0.0;
        scroll.show(ui, |ui| {
            self.ruler_row(ui);
            let count = self.song.tracks.len();
            for index in 0..count {
                self.track_row(ui, index);
            }
            self.paint_loop_guide(ui);
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.button("Add track").clicked() {
                    self.add_track();
                }
                if ui.button("Clear track").clicked() {
                    self.clear_track();
                }
                if ui
                    .add_enabled(self.song.tracks.len() > 1, egui::Button::new("Delete track"))
                    .clicked()
                {
                    self.delete_track();
                }
            });
        });
    }

    fn ruler_row(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = COL_GAP;
            let (banner, _) =
                ui.allocate_exact_size(Vec2::new(HEADER_W, RULER_H), Sense::hover());
            self.paint_section_banner(ui.painter(), banner);
            let width = ui.available_width();
            let (rect, response) = ui.allocate_exact_size(Vec2::new(width, RULER_H), Sense::click());
            self.ruler_rect = rect;
            if response.hovered() {
                self.scroll_view(ui, false);
            }
            self.fit_section_zoom(rect.width());
            if response.clicked() {
                if let Some(pos) = response.interact_pointer_pos() {
                    let beat = self.snap(self.beat_of(pos.x, rect.left())).max(0.0);
                    self.seek_local(beat);
                }
            }
            self.paint_ruler(ui.painter(), rect);
        });
    }

    fn zoom_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = COL_GAP;
            ui.allocate_exact_size(Vec2::new(HEADER_W, 28.0), Sense::hover());
            if self.loop_pick.is_some() {
                if ui
                    .button("Loop")
                    .on_hover_text("Repeat this part for the whole section")
                    .clicked()
                {
                    self.apply_loop_section();
                }
                if ui
                    .button("Delete selection")
                    .on_hover_text("Remove the notes in the highlighted part")
                    .clicked()
                {
                    self.delete_edit_selection();
                }
                let move_label = if self.edit_moving {
                    "Drag to move…"
                } else {
                    "Move selection"
                };
                if ui
                    .button(move_label)
                    .on_hover_text("Then drag the highlighted part to a new place")
                    .clicked()
                {
                    if self.selection_has_notes() {
                        self.edit_moving = !self.edit_moving;
                        self.move_drag = None;
                        self.message = if self.edit_moving {
                            "Drag the highlighted part to a new place.".to_string()
                        } else {
                            String::new()
                        };
                    } else {
                        self.message = "That part of the track is empty.".to_string();
                    }
                }
                if ui.button("Cancel").clicked() {
                    self.clear_region_edit();
                }
            }
        });
    }

    fn nudge_zoom(&mut self, factor: f64) {
        self.zoom_custom = true;
        self.px_per_beat = (self.px_per_beat * factor).clamp(ZOOM_MIN, ZOOM_MAX);
    }

    /// Fit the open section across the lanes, until the user zooms by hand.
    fn fit_section_zoom(&mut self, width: f32) {
        if self.zoom_custom || width < 40.0 {
            return;
        }
        let bars = self
            .song
            .sections
            .get(self.song.section)
            .map(|section| section.bars)
            .unwrap_or(self.song.loop_bars)
            .max(1);
        let beats = bars as f64 * 4.0;
        self.px_per_beat = (width as f64 / beats).clamp(ZOOM_MIN, ZOOM_MAX);
        self.view_beat = 0.0;
    }

    fn track_handle(&mut self, ui: &mut egui::Ui, index: usize) {
        let (rect, response) =
            ui.allocate_exact_size(Vec2::new(HANDLE_W, LANE_H), Sense::click_and_drag());
        let response = response
            .on_hover_cursor(egui::CursorIcon::Grab)
            .on_hover_text("Drag to reorder tracks in this section");
        paint_grip(ui.painter(), rect);
        if response.drag_started_by(egui::PointerButton::Primary) {
            egui::DragAndDrop::set_payload(ui.ctx(), TrackMove(index));
        }
        self.track_menu(&response, index);
        self.take_track_drop(ui, &response, index, rect);
    }

    fn take_track_drop(&mut self, ui: &mut egui::Ui, response: &egui::Response, index: usize, rect: Rect) {
        if response.dnd_hover_payload::<TrackMove>().is_some() {
            let after = response
                .hover_pos()
                .map(|pos| pos.y > rect.center().y)
                .unwrap_or(false);
            let y = if after { rect.bottom() - 1.0 } else { rect.top() + 1.0 };
            ui.painter().hline(rect.x_range(), y, Stroke::new(2.0, INK));
        }
        if let Some(from) = response.dnd_release_payload::<TrackMove>() {
            let after = response
                .interact_pointer_pos()
                .or_else(|| response.hover_pos())
                .map(|pos| pos.y > rect.center().y)
                .unwrap_or(false);
            self.move_track(from.0, index, after);
        }
    }

    fn move_track(&mut self, from: usize, onto: usize, after: bool) {
        let len = self.song.tracks.len();
        if from >= len || onto >= len {
            return;
        }
        let mut dest = onto + usize::from(after);
        if dest > len {
            dest = len;
        }
        if from < dest {
            dest -= 1;
        }
        if dest == from {
            return;
        }
        self.gesture_undo = false;
        self.push_undo();
        self.gesture_undo = false;
        let track = self.song.tracks.remove(from);
        self.song.tracks.insert(dest, track);
        self.song.armed = remap_slot(self.song.armed, from, dest);
        self.expanded = self.expanded.map(|open| remap_slot(open, from, dest));
        self.fx_track = self.fx_track.map(|open| remap_slot(open, from, dest));
        if let Some(pick) = self.loop_pick {
            self.loop_pick = Some(LoopPick {
                track: remap_slot(pick.track, from, dest),
                ..pick
            });
        }
        self.song.store_current();
        self.dirty = true;
    }

    fn copy_track(&mut self, index: usize) {
        if let Some(track) = self.song.tracks.get(index) {
            self.track_clip = Some(track.clone());
        }
    }

    fn paste_track(&mut self, index: usize) {
        let Some(mut clip) = self.track_clip.clone() else {
            return;
        };
        if self.song.tracks.len() >= 8 {
            self.message = "Eight tracks is the limit for now.".to_string();
            return;
        }
        let end = self.section_beats();
        clip.notes.retain(|note| note.start < end - 0.001);
        for note in &mut clip.notes {
            if note.end() > end {
                note.duration = (end - note.start).max(0.05);
            }
        }
        if self.song.tracks.iter().any(|track| track.color == clip.color) {
            if let Some(color) = (0..TRACK_COLORS.len() as u8)
                .find(|color| self.song.tracks.iter().all(|track| track.color != *color))
            {
                clip.color = color;
            }
        }
        let insert_at = (index + 1).min(self.song.tracks.len());
        self.gesture_undo = false;
        self.push_undo();
        self.gesture_undo = false;
        self.song.tracks.insert(insert_at, clip);
        self.song.armed = insert_at;
        if let Some(open) = self.expanded {
            if open >= insert_at {
                self.expanded = Some(open + 1);
            }
        }
        if let Some(open) = self.fx_track {
            if open >= insert_at {
                self.fx_track = Some(open + 1);
            }
        }
        if let Some(pick) = self.loop_pick {
            if pick.track >= insert_at {
                self.loop_pick = Some(LoopPick {
                    track: pick.track + 1,
                    ..pick
                });
            }
        }
        self.selected_note = None;
        self.song.store_current();
        self.dirty = true;
        self.message.clear();
    }

    fn track_row(&mut self, ui: &mut egui::Ui, index: usize) {
        let selected = self.armed() == index;
        let color = TRACK_COLORS[self.song.tracks[index].color as usize % TRACK_COLORS.len()];
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = COL_GAP;
            let available = ui.available_rect_before_wrap();
            let row = Rect::from_min_size(available.min, Vec2::new(available.width(), LANE_H));
            ui.painter().rect_filled(
                row,
                6.0,
                blend(color, PAPER, if selected { 0.70 } else { 0.78 }),
            );
            self.track_handle(ui, index);
            let (icon_rect, icon_response) =
                ui.allocate_exact_size(Vec2::new(ICON_W, LANE_H), Sense::click());
            let square = Rect::from_center_size(icon_rect.center(), Vec2::splat(28.0));
            ui.painter().rect_filled(square, 6, color);
            paint_track_icon(
                ui.painter(),
                square.shrink(6.0),
                self.song.tracks[index].icon,
                Color32::WHITE,
            );
            if icon_response.clicked() {
                self.select_track(index);
            }
            icon_response.clone().on_hover_text("Right-click to edit");
            self.track_menu(&icon_response, index);
            self.take_track_drop(ui, &icon_response, index, icon_rect);

            let (name_rect, name_response) =
                ui.allocate_exact_size(Vec2::new(NAME_W, LANE_H), Sense::click());
            let name = self.song.tracks[index].name.clone();
            let name_color = if selected { color } else { INK };
            let galley = ui.painter().layout_no_wrap(
                name,
                FontId::proportional(16.0),
                name_color,
            );
            let text_pos = Pos2::new(
                name_rect.left(),
                name_rect.center().y - galley.size().y * 0.5,
            );
            ui.painter()
                .with_clip_rect(name_rect)
                .galley(text_pos, galley, name_color);
            if name_response.clicked() {
                self.select_track(index);
            }
            if name_response.double_clicked() {
                self.open_editor(index);
            }
            self.track_menu(&name_response, index);
            self.take_track_drop(ui, &name_response, index, name_rect);

            self.instrument_button(ui, index);
            self.fx_button(ui, index);

            let volume = fixed_cell(ui, Vec2::new(VOL_W, LANE_H), |ui| {
                ui.spacing_mut().slider_width = VOL_W - 18.0;
                let mut volume = self.song.tracks[index].volume;
                let response = ui.add(egui::Slider::new(&mut volume, 0.0..=1.0).show_value(false));
                if response.changed() {
                    self.song.tracks[index].volume = volume;
                    self.dirty = true;
                }
                response
            });
            self.track_menu(&volume, index);

            let mute = fixed_cell(ui, Vec2::new(MARK_W, LANE_H), |ui| {
                ui.spacing_mut().button_padding = Vec2::new(8.0, 4.0);
                ui.spacing_mut().interact_size = Vec2::new(28.0, 22.0);
                let mut muted = self.song.tracks[index].muted;
                let response = ui.toggle_value(&mut muted, "M");
                if response.changed() {
                    self.song.tracks[index].muted = muted;
                    self.dirty = true;
                    self.select_track(index);
                }
                response
            });
            self.track_menu(&mute, index);

            let solo = fixed_cell(ui, Vec2::new(MARK_W, LANE_H), |ui| {
                ui.spacing_mut().button_padding = Vec2::new(8.0, 4.0);
                ui.spacing_mut().interact_size = Vec2::new(28.0, 22.0);
                let mut solo = self.song.tracks[index].solo;
                let response = ui.toggle_value(&mut solo, "S");
                if response.changed() {
                    self.song.tracks[index].solo = solo;
                    self.dirty = true;
                    self.select_track(index);
                }
                response
            });
            self.track_menu(&solo, index);

            self.track_lane(ui, index, LANE_H);
            if selected {
                ui.painter().rect_stroke(
                    row,
                    6.0,
                    Stroke::new(2.0, Color32::BLACK),
                    egui::StrokeKind::Inside,
                );
            }
        });
        ui.add_space(3.0);
    }

    fn instrument_button(&mut self, ui: &mut egui::Ui, index: usize) {
        let response = fixed_cell(ui, Vec2::new(INST_W, LANE_H), |ui| {
            ui.spacing_mut().button_padding = Vec2::new(4.0, 4.0);
            ui.spacing_mut().interact_size = Vec2::new(28.0, 22.0);
            ui.add_sized([28.0, 22.0], egui::Button::new(""))
        });
        paint_note_symbol(ui.painter(), response.rect.center(), INK, 1.35);
        let sound = self.song.tracks[index].sound_name();
        response.clone().on_hover_text(format!(
            "Instrument: {sound}. Click to change it."
        ));
        if response.clicked() {
            self.select_track(index);
        }
        let choices = self.sound_choices(index);
        let mut chosen = None;
        let mut browse = false;
        egui::Popup::menu(&response).show(|ui| {
            menu_list_style(ui);
            ui.set_min_width(220.0);
            egui::ScrollArea::vertical()
                .max_height(360.0)
                .show(ui, |ui| {
                    if choices.is_empty() {
                        ui.label("Tick sounds in Instruments.");
                    }
                    for choice in &choices {
                        let on = choice_selected(&self.song.tracks[index], choice);
                        if ui.selectable_label(on, choice_label(choice)).clicked() {
                            chosen = Some(choice.clone());
                            ui.close();
                        }
                    }
                });
            ui.separator();
            if ui.button("More instruments…").clicked() {
                browse = true;
                ui.close();
            }
        });
        if browse {
            self.library.open = true;
        }
        if let Some(choice) = chosen {
            match choice {
                SoundChoice::Builtin(instrument) => self.set_track_instrument(index, instrument),
                SoundChoice::Patch(patch) => self.set_track_patch(index, patch),
            }
        }
    }

    fn fx_button(&mut self, ui: &mut egui::Ui, index: usize) {
        let active = self.song.tracks[index].fx.is_active();
        let response = fixed_cell(ui, Vec2::new(FX_W, LANE_H), |ui| {
            ui.spacing_mut().button_padding = Vec2::new(4.0, 4.0);
            ui.spacing_mut().interact_size = Vec2::new(28.0, 22.0);
            let text = RichText::new("FX")
                .size(12.0)
                .strong()
                .color(if active { Color32::WHITE } else { INK });
            let mut button = egui::Button::new(text).min_size(Vec2::new(28.0, 22.0));
            if active {
                button = button.fill(ACCENT);
            }
            ui.add_sized([28.0, 22.0], button)
        });
        response.clone().on_hover_text("Effects for this track");
        if response.clicked() {
            self.select_track(index);
            self.fx_track = Some(index);
        }
    }

    fn set_track_instrument(&mut self, index: usize, instrument: Instrument) {
        self.song.tracks[index].patch = None;
        self.song.tracks[index].set_instrument(instrument);
        self.dirty = true;
        self.select_track(index);
    }

    fn set_track_patch(&mut self, index: usize, patch: SoundPatch) {
        let drums = patch.bank >= 128;
        let was_drums = self.song.tracks[index].uses_drums();
        self.song.tracks[index].patch = Some(patch);
        if drums != was_drums {
            self.song.tracks[index].set_instrument(if drums {
                Instrument::Drums
            } else {
                Instrument::Piano
            });
        }
        self.dirty = true;
        self.select_track(index);
    }

    fn sound_choices(&self, index: usize) -> Vec<SoundChoice> {
        let Some(track) = self.song.tracks.get(index) else {
            return Vec::new();
        };
        let mut choices = Vec::new();
        for instrument in Instrument::ALL {
            let listed = self.library.builtin_on(instrument.index());
            let current = track.patch.is_none() && track.instrument == instrument;
            if listed || current {
                choices.push(SoundChoice::Builtin(instrument));
            }
        }
        for patch in &self.library.patches {
            choices.push(SoundChoice::Patch(patch.clone()));
        }
        if let Some(patch) = &track.patch {
            let already = choices.iter().any(|choice| match choice {
                SoundChoice::Patch(have) => {
                    have.pack == patch.pack && have.bank == patch.bank && have.preset == patch.preset
                }
                SoundChoice::Builtin(_) => false,
            });
            if !already {
                choices.insert(0, SoundChoice::Patch(patch.clone()));
            }
        }
        choices
    }

    fn open_editor(&mut self, index: usize) {
        self.select_track(index);
        self.expanded = Some(index);
        self.selected_note = None;
    }

    fn track_menu(&mut self, response: &egui::Response, index: usize) {
        let expanded = self.expanded == Some(index);
        let color = TRACK_COLORS[self.song.tracks[index].color as usize % TRACK_COLORS.len()];
        let current = self.song.tracks[index].icon;
        let mut edit = false;
        let mut loop_this = false;
        let mut copy = false;
        let mut paste = false;
        let mut picked = None;
        let mut color_pick = None;
        let current_color = self.song.tracks[index].color;
        let can_paste = self.track_clip.is_some();
        response.context_menu(|ui| {
            if ui
                .button(if expanded {
                    "Close Piano Roll"
                } else {
                    "Piano Roll Edit"
                })
                .clicked()
            {
                edit = true;
                ui.close();
            }
            if ui.button("Edit").clicked() {
                loop_this = true;
                ui.close();
            }
            if ui.button("Copy").clicked() {
                copy = true;
                ui.close();
            }
            if ui
                .add_enabled(can_paste, egui::Button::new("Paste"))
                .on_hover_text(if can_paste {
                    "Paste as a new track under this one"
                } else {
                    "Copy a track first"
                })
                .clicked()
            {
                paste = true;
                ui.close();
            }
            ui.separator();
            ui.label("Icon");
            ui.horizontal_wrapped(|ui| {
                ui.set_max_width(188.0);
                for icon in 0..ICON_COUNT {
                    let (slot, slot_response) =
                        ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
                    let fill = if current == icon { color } else { PAPER_DARK };
                    let ink = if current == icon { Color32::WHITE } else { INK };
                    ui.painter().rect_filled(slot, 6, fill);
                    paint_track_icon(ui.painter(), slot.shrink(7.0), icon, ink);
                    if slot_response.clicked() {
                        picked = Some(icon);
                        ui.close();
                    }
                }
            });
            ui.label("Colour");
            ui.horizontal_wrapped(|ui| {
                ui.set_max_width(188.0);
                for (swatch, fill) in TRACK_COLORS.iter().enumerate() {
                    let (slot, slot_response) =
                        ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
                    ui.painter().rect_filled(slot, 4, *fill);
                    if current_color == swatch as u8 {
                        ui.painter().rect_stroke(
                            slot,
                            4,
                            Stroke::new(2.0, INK),
                            egui::StrokeKind::Inside,
                        );
                    }
                    if slot_response.clicked() {
                        color_pick = Some(swatch as u8);
                        ui.close();
                    }
                }
            });
        });
        if edit {
            if expanded {
                self.expanded = None;
                self.selected_note = None;
            } else {
                self.open_editor(index);
            }
        }
        if loop_this {
            self.begin_loop_pick(index);
        }
        if copy {
            self.copy_track(index);
        }
        if paste {
            self.paste_track(index);
        }
        if let Some(icon) = picked {
            self.song.tracks[index].icon = icon;
            self.dirty = true;
            self.select_track(index);
        }
        if let Some(color) = color_pick {
            self.song.tracks[index].color = color;
            self.song.store_current();
            self.dirty = true;
            self.select_track(index);
        }
    }

    fn quantize_menu(&mut self, response: &egui::Response) {
        let current = self.song.quantize_division;
        let mut chosen = None;
        response.context_menu(|ui| {
            ui.label("Grid");
            for grid in GRIDS {
                let on = (grid.beats - current).abs() < 0.0001;
                if ui.selectable_label(on, grid.name).clicked() {
                    chosen = Some(grid.beats);
                    ui.close();
                }
            }
        });
        if let Some(beats) = chosen {
            self.song.quantize_division = beats;
            self.dirty = true;
        }
    }

    fn track_lane(&mut self, ui: &mut egui::Ui, index: usize, height: f32) {
        let width = ui.available_width();
        let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
        if response.hovered() {
            self.scroll_view(ui, false);
        }
        if response.double_clicked() {
            self.open_editor(index);
        } else if response.clicked() {
            self.select_track(index);
        }
        self.track_menu(&response, index);
        self.take_track_drop(ui, &response, index, rect);
        self.paint_lane(ui.painter(), rect, index);
        self.lanes_bottom = self.lanes_bottom.max(rect.bottom());
        if self.loop_pick.is_some_and(|pick| pick.track == index) {
            self.loop_handles(ui, rect);
        }
    }

    fn section_beats(&self) -> f64 {
        self.song
            .sections
            .get(self.song.section)
            .map(|section| section.length_beats())
            .unwrap_or_else(|| self.song.loop_end_beats())
    }

    fn begin_loop_pick(&mut self, track: usize) {
        self.select_track(track);
        let length = self.section_beats();
        let step = self.song.quantize_division.max(0.05);
        let mut end = snap_beat(4.0, step);
        if end < step {
            end = step;
        }
        if end > length {
            end = length;
        }
        if end <= step * 0.5 {
            end = length;
        }
        self.loop_pick = Some(LoopPick {
            track,
            start: 0.0,
            end: end.max(step.min(length)),
        });
        self.edit_moving = false;
        self.move_drag = None;
        self.view_beat = 0.0;
    }

    fn clear_region_edit(&mut self) {
        self.loop_pick = None;
        self.edit_moving = false;
        self.move_drag = None;
        self.message.clear();
    }

    fn selection_has_notes(&self) -> bool {
        let Some(pick) = self.loop_pick else {
            return false;
        };
        self.song.tracks.get(pick.track).is_some_and(|track| {
            track.notes.iter().any(|note| {
                note.end() > pick.start + 1e-6 && note.start < pick.end - 1e-6
            })
        })
    }

    fn delete_edit_selection(&mut self) {
        let Some(pick) = self.loop_pick else {
            return;
        };
        if pick.track >= self.song.tracks.len() {
            self.clear_region_edit();
            return;
        }
        let Some(notes) = delete_region(&self.song.tracks[pick.track].notes, pick.start, pick.end)
        else {
            self.message = "That part of the track is empty.".to_string();
            return;
        };
        self.gesture_undo = false;
        self.push_undo();
        self.gesture_undo = false;
        self.song.tracks[pick.track].notes = notes;
        self.song.store_current();
        self.selected_note = None;
        self.dirty = true;
        self.clear_region_edit();
    }

    fn apply_loop_section(&mut self) {
        let Some(pick) = self.loop_pick else {
            return;
        };
        if pick.track >= self.song.tracks.len() {
            self.clear_region_edit();
            return;
        }
        let length = self.section_beats();
        let Some(notes) = loop_region(
            &self.song.tracks[pick.track].notes,
            pick.start,
            pick.end,
            length,
        ) else {
            self.message = "That part of the track is empty.".to_string();
            return;
        };
        self.gesture_undo = false;
        self.push_undo();
        self.gesture_undo = false;
        self.song.tracks[pick.track].notes = notes;
        self.song.store_current();
        self.selected_note = None;
        self.dirty = true;
        self.clear_region_edit();
    }

    fn loop_handles(&mut self, ui: &mut egui::Ui, lane: Rect) {
        let Some(pick) = self.loop_pick else {
            return;
        };
        let x0 = self.x_of(pick.start, lane.left());
        let x1 = self.x_of(pick.end, lane.left());
        let left = x0.clamp(lane.left(), lane.right());
        let right = x1.clamp(lane.left(), lane.right());
        if right - left > 1.0 {
            ui.painter().rect_filled(
                Rect::from_min_max(
                    Pos2::new(left, lane.top() + 2.0),
                    Pos2::new(right, lane.bottom() - 2.0),
                ),
                4.0,
                Color32::from_rgba_unmultiplied(61, 139, 122, if self.edit_moving { 120 } else { 70 }),
            );
        }
        if self.edit_moving {
            self.drag_edit_region(ui, lane, left, right);
        }
        let (drag_start, held_start) =
            self.loop_handle(ui, lane, x0, egui::Id::unique(("loop-start", pick.track)));
        if let Some(x) = drag_start {
            self.move_loop_edge(true, x, lane.left());
        }
        let (drag_end, held_end) =
            self.loop_handle(ui, lane, x1, egui::Id::unique(("loop-end", pick.track)));
        if let Some(x) = drag_end {
            self.move_loop_edge(false, x, lane.left());
        }
        if let Some(pick) = self.loop_pick {
            if held_start {
                self.loop_guide = Some(pick.start);
            } else if held_end {
                self.loop_guide = Some(pick.end);
            }
        }
    }

    fn drag_edit_region(&mut self, ui: &mut egui::Ui, lane: Rect, left: f32, right: f32) {
        let Some(pick) = self.loop_pick else {
            return;
        };
        let body = Rect::from_min_max(
            Pos2::new(left, lane.top() + 2.0),
            Pos2::new(right.max(left + 1.0), lane.bottom() - 2.0),
        );
        let response = ui
            .interact(
                body,
                egui::Id::unique(("edit-move", pick.track)),
                Sense::drag(),
            )
            .on_hover_cursor(egui::CursorIcon::Grab)
            .on_hover_text("Drag to a new place");
        if response.drag_started() {
            self.gesture_undo = false;
            if let Some(current) = self.loop_pick {
                let notes = self
                    .song
                    .tracks
                    .get(current.track)
                    .map(|track| track.notes.clone())
                    .unwrap_or_default();
                let grab = response
                    .interact_pointer_pos()
                    .map(|pos| self.beat_of(pos.x, lane.left()))
                    .unwrap_or(current.start);
                self.move_drag = Some(MoveDrag {
                    grab,
                    start: current.start,
                    end: current.end,
                    notes,
                });
            }
        }
        if response.dragged() {
            if let Some(pos) = response.interact_pointer_pos() {
                self.update_move_drag(pos.x, lane.left());
            }
        }
        if response.drag_stopped() {
            self.move_drag = None;
            self.edit_moving = false;
            self.song.store_current();
            self.dirty = true;
            self.message.clear();
        }
        if self.move_drag.is_some() {
            if let Some(pick) = self.loop_pick {
                self.loop_guide = Some(pick.start);
            }
        }
    }

    fn update_move_drag(&mut self, x: f32, lane_left: f32) {
        let Some((grab, origin_start, origin_end, original)) = self.move_drag.as_ref().map(|drag| {
            (drag.grab, drag.start, drag.end, drag.notes.clone())
        }) else {
            return;
        };
        let step = self.song.quantize_division.max(0.05);
        let length = self.section_beats();
        let beat = self.beat_of(x, lane_left);
        let span = (origin_end - origin_start).max(step);
        let raw = origin_start + (beat - grab);
        let new_start = snap_beat(raw, step).clamp(0.0, (length - span).max(0.0));
        let applied = new_start - origin_start;
        let track = self.loop_pick.map(|pick| pick.track);
        let notes = shift_region(&original, origin_start, origin_end, applied, length);
        let Some(track) = track else {
            return;
        };
        if track >= self.song.tracks.len() {
            return;
        }
        if applied.abs() > 1e-6 {
            self.push_undo();
        }
        self.song.tracks[track].notes = notes;
        if let Some(pick) = self.loop_pick.as_mut() {
            pick.start = new_start;
            pick.end = (new_start + span).min(length);
        }
    }

    fn paint_loop_guide(&self, ui: &egui::Ui) {
        let Some(beat) = self.loop_guide else {
            return;
        };
        if self.ruler_rect.width() <= 0.0 || self.lanes_bottom <= self.ruler_rect.top() {
            return;
        }
        let x = self.x_of(beat, self.ruler_rect.left());
        if x < self.ruler_rect.left() - 1.0 || x > self.ruler_rect.right() + 1.0 {
            return;
        }
        ui.painter().line_segment(
            [
                Pos2::new(x, self.ruler_rect.top()),
                Pos2::new(x, self.lanes_bottom),
            ],
            Stroke::new(1.5, Color32::from_rgb(36, 52, 58)),
        );
    }

    fn loop_handle(&self, ui: &mut egui::Ui, lane: Rect, x: f32, id: egui::Id) -> (Option<f32>, bool) {
        let x = x.clamp(lane.left() + 6.0, lane.right() - 6.0);
        let handle = Rect::from_center_size(
            Pos2::new(x, lane.center().y),
            Vec2::new(12.0, (lane.height() - 8.0).max(10.0)),
        );
        let response = ui
            .interact(handle, id, Sense::drag())
            .on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
        ui.painter().rect_filled(handle, 3.0, INK);
        let pointer = ui.input(|input| input.pointer.interact_pos());
        let down = ui.input(|input| input.pointer.primary_down());
        let held = response.dragged()
            || response.drag_started()
            || (down && pointer.is_some_and(|pos| handle.contains(pos)));
        let drag = if response.dragged() {
            response.interact_pointer_pos().map(|pos| pos.x)
        } else {
            None
        };
        (drag, held)
    }

    fn move_loop_edge(&mut self, start_edge: bool, x: f32, lane_left: f32) {
        let step = self.song.quantize_division.max(0.05);
        let length = self.section_beats();
        let beat = snap_beat(self.beat_of(x, lane_left).max(0.0), step).clamp(0.0, length);
        let Some(pick) = self.loop_pick.as_mut() else {
            return;
        };
        if start_edge {
            let mut start = beat.min(pick.end - step).max(0.0);
            start = snap_beat(start, step);
            if start > pick.end - step {
                start = (pick.end - step).max(0.0);
            }
            pick.start = start.clamp(0.0, (pick.end - step).max(0.0));
        } else {
            let mut end = beat.max(pick.start + step).min(length);
            end = snap_beat(end, step).min(length);
            if end < pick.start + step {
                end = (pick.start + step).min(length);
            }
            pick.end = end.max((pick.start + 0.02).min(length));
        }
    }

    fn editor_bar(&mut self, ui: &mut egui::Ui) {
        let index = self.armed();
        ui.horizontal_wrapped(|ui| {
            if ui.button("Done").clicked() {
                self.expanded = None;
                self.selected_note = None;
            }
            if ui
                .selectable_label(self.tool == Tool::Pointer, "Pointer")
                .clicked()
            {
                self.tool = Tool::Pointer;
            }
            if ui
                .selectable_label(self.tool == Tool::Pencil, "Pencil")
                .clicked()
            {
                self.tool = Tool::Pencil;
            }
            ui.separator();
            let current = self.song.tracks[index].instrument;
            let mut chosen = current;
            egui::ComboBox::from_id_salt("expanded-instrument")
                .selected_text(current.name())
                .width(150.0)
                .show_ui(ui, |ui| {
                    for instrument in Instrument::ALL {
                        ui.selectable_value(&mut chosen, instrument, instrument.name());
                    }
                });
            if chosen != current {
                self.set_track_instrument(index, chosen);
            }
            ui.label("Name");
            let mut name = self.song.tracks[index].name.clone();
            if ui
                .add(egui::TextEdit::singleline(&mut name).desired_width(140.0))
                .changed()
            {
                self.song.tracks[index].name = name;
                self.dirty = true;
            }
            if let Some(note_index) = self.selected_note {
                let velocity = self.song.tracks[index]
                    .notes
                    .get(note_index)
                    .map(|note| note.velocity as f32);
                if let Some(mut velocity) = velocity {
                    if ui
                        .add(egui::Slider::new(&mut velocity, 1.0..=127.0).text("Velocity"))
                        .changed()
                    {
                        if let Some(note) = self.song.tracks[index].notes.get_mut(note_index) {
                            note.velocity = velocity.round() as u8;
                            self.dirty = true;
                        }
                    }
                }
            }
            let quantize_label = format!("Quantize {}", grid_name(self.song.quantize_division));
            let quantize = ui
                .button(quantize_label)
                .on_hover_text("Quantize this track. Right-click to pick 1/4, 1/8, 1/16…");
            if quantize.clicked() {
                self.gesture_undo = false;
                self.push_undo();
                self.gesture_undo = false;
                self.song.quantize_track(index);
                self.dirty = true;
            }
            self.quantize_menu(&quantize);
            if ui.checkbox(&mut self.song.snap_edits, "Snap").changed() {
                self.dirty = true;
            }
        });
    }

    fn piano_roll(&mut self, ui: &mut egui::Ui) {
        let height = ui.available_height().max(140.0);
        let (rect, response) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::click_and_drag());
        if response.hovered() {
            self.scroll_view(ui, true);
        }
        self.roll_pointer(ui, rect);
        if self.engine.playing() && matches!(self.drag, Drag::None) {
            let beats = (rect.width() - KEY_W).max(40.0) as f64 / self.px_per_beat;
            self.follow(beats);
        }
        self.paint_roll(ui.painter(), rect);
    }

    fn roll_pointer(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let grid = note_area(rect);
        let pressed = ui.input(|i| i.pointer.primary_pressed());
        let released = ui.input(|i| i.pointer.primary_released());
        let down = ui.input(|i| i.pointer.primary_down());
        let pos = ui.input(|i| i.pointer.interact_pos());
        if pressed {
            if let Some(pos) = pos {
                if grid.contains(pos) {
                    self.begin_edit(pos, grid);
                } else if rect.contains(pos) && pos.y < grid.top() && pos.x >= grid.left() {
                    let beat = self.snap(self.beat_of(pos.x, grid.left())).max(0.0);
                    self.seek_local(beat);
                }
            }
        } else if down {
            if let Some(pos) = pos {
                self.continue_edit(pos, grid);
            }
        }
        if released {
            self.end_gesture();
        }
    }

    fn begin_edit(&mut self, pos: Pos2, grid: Rect) {
        let beat = self.beat_of(pos.x, grid.left());
        let pitch = self.pitch_at(pos.y, grid);
        let track = self.armed();
        match self.tool {
            Tool::Pencil => {
                let start = self.snap(beat);
                self.gesture_undo = false;
                self.push_undo();
                self.pencil_cell(track, pitch, start);
                self.drag = Drag::Paint { last_start: start };
            }
            Tool::Pointer => match self.hit_note(pos, grid) {
                Some((index, resize)) => {
                    self.selected_note = Some(index);
                    if resize {
                        self.drag = Drag::Resize { index };
                    } else {
                        let start = self.song.tracks[track].notes[index].start;
                        self.drag = Drag::Move {
                            index,
                            offset: start - beat,
                        };
                    }
                }
                None => {
                    self.selected_note = None;
                    self.drag = Drag::None;
                }
            },
        }
    }

    fn continue_edit(&mut self, pos: Pos2, grid: Rect) {
        let beat = self.beat_of(pos.x, grid.left()).max(0.0);
        let pitch = self.pitch_at(pos.y, grid);
        let track = self.armed();
        match self.drag {
            Drag::Move { index, offset } => {
                let Some(old) = self.song.tracks[track].notes.get(index).map(|n| n.pitch) else {
                    return;
                };
                let start = self.snap(beat + offset);
                if (start - self.song.tracks[track].notes[index].start).abs() < 0.0001 && pitch == old
                {
                    return;
                }
                self.push_undo();
                if let Some(note) = self.song.tracks[track].notes.get_mut(index) {
                    note.start = start;
                    note.pitch = pitch;
                    self.dirty = true;
                }
            }
            Drag::Resize { index } => {
                let Some(start) = self.song.tracks[track].notes.get(index).map(|n| n.start) else {
                    return;
                };
                let end = self.snap(beat).max(start + 0.05);
                let duration = end - start;
                if (duration - self.song.tracks[track].notes[index].duration).abs() < 0.0001 {
                    return;
                }
                self.push_undo();
                if let Some(note) = self.song.tracks[track].notes.get_mut(index) {
                    note.duration = duration;
                    self.dirty = true;
                }
            }
            Drag::Paint { last_start } => {
                let start = self.snap(beat);
                if (start - last_start).abs() < 0.001 {
                    return;
                }
                self.pencil_cell(track, pitch, start);
                self.drag = Drag::Paint { last_start: start };
            }
            Drag::None => {}
        }
    }

    fn pencil_cell(&mut self, track: usize, pitch: u8, start: f64) {
        if track >= self.song.tracks.len() {
            return;
        }
        let division = self.song.quantize_division.max(0.05);
        let start = start.max(0.0);
        let hit: Vec<usize> = self.song.tracks[track]
            .notes
            .iter()
            .enumerate()
            .filter(|(_, note)| {
                note.pitch == pitch
                    && note.start < start + division - 0.001
                    && note.end() > start + 0.001
            })
            .map(|(index, _)| index)
            .collect();
        if !hit.is_empty() {
            for index in hit.into_iter().rev() {
                self.song.tracks[track].notes.remove(index);
            }
            self.selected_note = None;
            self.dirty = true;
            return;
        }
        self.song.tracks[track]
            .notes
            .push(Note::new(pitch, start, division));
        self.selected_note = Some(self.song.tracks[track].notes.len() - 1);
        self.dirty = true;
    }

    fn delete_selected(&mut self) {
        let track = self.armed();
        let Some(index) = self.selected_note else {
            return;
        };
        if self.song.tracks[track].notes.get(index).is_none() {
            return;
        }
        self.gesture_undo = false;
        self.push_undo();
        self.gesture_undo = false;
        self.song.tracks[track].notes.remove(index);
        self.selected_note = None;
        self.dirty = true;
    }

    fn clear_track(&mut self) {
        let track = self.armed();
        self.gesture_undo = false;
        self.push_undo();
        self.gesture_undo = false;
        self.song.tracks[track].notes.clear();
        self.selected_note = None;
        self.dirty = true;
    }

    fn add_track(&mut self) {
        if self.song.tracks.len() >= 8 {
            self.message = "Eight tracks is the limit for now.".to_string();
            return;
        }
        self.gesture_undo = false;
        self.push_undo();
        self.gesture_undo = false;
        let index = self.song.tracks.len();
        let instrument = Instrument::ALL[index % Instrument::ALL.len()];
        let color = (0..TRACK_COLORS.len() as u8)
            .find(|color| self.song.tracks.iter().all(|track| track.color != *color))
            .unwrap_or(index as u8);
        self.song
            .tracks
            .push(Track::new(instrument.name(), instrument, color));
        self.song.armed = index;
        self.song.store_current();
        self.dirty = true;
    }

    fn delete_track(&mut self) {
        if self.song.tracks.len() <= 1 {
            return;
        }
        self.gesture_undo = false;
        self.push_undo();
        self.gesture_undo = false;
        let index = self.armed();
        self.song.tracks.remove(index);
        self.song.armed = index.min(self.song.tracks.len() - 1);
        if let Some(pick) = self.loop_pick {
            if pick.track == index {
                self.loop_pick = None;
                self.edit_moving = false;
                self.move_drag = None;
            } else if pick.track > index {
                self.loop_pick = Some(LoopPick {
                    track: pick.track - 1,
                    ..pick
                });
            }
        }
        self.song.store_current();
        self.fx_track = match self.fx_track {
            Some(open) if open == index => None,
            Some(open) if open > index => Some(open - 1),
            other => other,
        };
        self.expanded = match self.expanded {
            Some(open) if open == index => None,
            Some(open) if open > index => Some(open - 1),
            other => other,
        };
        self.selected_note = None;
        self.dirty = true;
    }

    fn scroll_view(&mut self, ui: &mut egui::Ui, vertical_pitch: bool) {
        let (scroll, ctrl, shift) = ui.input(|i| {
            (
                i.smooth_scroll_delta,
                i.modifiers.command || i.modifiers.ctrl,
                i.modifiers.shift,
            )
        });
        if scroll == Vec2::ZERO {
            return;
        }
        if ctrl {
            let factor = (scroll.y * 0.0015).exp();
            self.px_per_beat = (self.px_per_beat * factor as f64).clamp(ZOOM_MIN, ZOOM_MAX);
            self.zoom_custom = true;
            return;
        }
        if shift || scroll.x.abs() > scroll.y.abs() {
            self.view_beat = (self.view_beat - scroll.x as f64 / self.px_per_beat).max(0.0);
        } else if vertical_pitch && !self.drums() {
            self.pitch_scroll += scroll.y;
            while self.pitch_scroll >= 28.0 {
                self.top_pitch = (self.top_pitch + 1).min(96);
                self.pitch_scroll -= 28.0;
            }
            while self.pitch_scroll <= -28.0 {
                self.top_pitch = (self.top_pitch - 1).max(48);
                self.pitch_scroll += 28.0;
            }
        } else {
            self.view_beat = (self.view_beat - scroll.y as f64 / self.px_per_beat).max(0.0);
        }
        let limit = self.song.last_beat() + 8.0;
        if self.view_beat > limit {
            self.view_beat = limit;
        }
    }

    fn follow(&mut self, width_beats: f64) {
        let pos = self.shown_beat();
        let right = self.view_beat + width_beats * 0.82;
        if pos > right || pos < self.view_beat {
            self.view_beat = (pos - width_beats * 0.12).max(0.0);
        }
    }

    fn keyboard(&mut self, ui: &mut egui::Ui) {
        let mouse_pitch = if self.show_keys {
            self.keyboard_panel(ui)
        } else {
            None
        };
        // A text field is the only thing that should take the computer keys away.
        // A focused button or slider must not turn a held note into a tap.
        if self.show_settings || ui.ctx().text_edit_focused() {
            self.key_release_at.clear();
            self.sync_gui_notes(HashSet::new());
            self.sync_shift(ui);
            return;
        }
        let mut want = HashSet::new();
        if let Some(pitch) = mouse_pitch {
            want.insert(pitch);
        }
        let command = ui.input(|i| i.modifiers.command || i.modifiers.ctrl);
        if !command {
            let drums = self.drums();
            let octave = self.octave;
            let extra = ui.input(|i| {
                let mut pitches = Vec::new();
                if drums {
                    for (key, pitch) in DRUM_KEYS {
                        if i.key_down(*key) {
                            pitches.push(*pitch);
                        }
                    }
                } else {
                    for (key, semi) in PIANO_KEYS {
                        if i.key_down(*key) {
                            let pitch = octave + semi;
                            if (0..128).contains(&pitch) {
                                pitches.push(pitch as u8);
                            }
                        }
                    }
                }
                pitches
            });
            want.extend(extra);
        }
        self.hold_computer_keys(want);
        self.sync_shift(ui);
    }

    /// Keep a computer key sounding through the tiny release/press pairs that
    /// key repeat sends, and record the note until the key is really up.
    fn hold_computer_keys(&mut self, down: HashSet<u8>) {
        let now = Instant::now();
        let mut want = down.clone();
        for pitch in &down {
            self.key_release_at.remove(pitch);
        }
        for pitch in self.gui_notes.clone() {
            if down.contains(&pitch) {
                continue;
            }
            let started = self.key_release_at.entry(pitch).or_insert(now);
            if now.duration_since(*started) < Duration::from_millis(90) {
                want.insert(pitch);
            } else {
                self.key_release_at.remove(&pitch);
            }
        }
        self.sync_gui_notes(want);
    }

    fn keyboard_panel(&mut self, ui: &mut egui::Ui) -> Option<u8> {
        let drums = self.drums();
        let mut mouse_pitch = None;
        egui::Panel::bottom("keyboard")
            .exact_size(248.0)
            .frame(
                Frame::NONE
                    .fill(PAPER_DARK)
                    .inner_margin(Margin::symmetric(12, 8)),
            )
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Octave −").clicked() {
                        self.octave = (self.octave - 12).max(36);
                    }
                    ui.label(RichText::new(note_name(self.octave as u8)).strong());
                    if ui.button("Octave +").clicked() {
                        self.octave = (self.octave + 12).min(84);
                    }
                    if ui.selectable_label(self.sustain, "Sustain").clicked() {
                        self.sustain = !self.sustain;
                        self.engine
                            .send(Command::Midi(MidiEvent::SustainButton(self.sustain)));
                    }
                    if drums {
                        ui.label("Drums: A kick, S snare, D hat, F open hat, G clap, H tom, J crash, K ride.");
                    } else {
                        ui.label("Keyboard: A S D F G H J K play the white keys, W E T Y U O the black keys. Shift is the pedal.");
                    }
                });
                let (rect, _) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), 168.0), Sense::hover());
                mouse_pitch = if drums {
                    self.paint_pads(ui, rect)
                } else {
                    self.paint_piano(ui, rect)
                };
            });
        mouse_pitch
    }

    fn sync_gui_notes(&mut self, want: HashSet<u8>) {
        let on: Vec<u8> = want.difference(&self.gui_notes).copied().collect();
        let off: Vec<u8> = self.gui_notes.difference(&want).copied().collect();
        for pitch in on {
            self.engine.send(Command::Midi(MidiEvent::NoteOn {
                pitch,
                velocity: 104,
            }));
        }
        for pitch in off {
            self.engine
                .send(Command::Midi(MidiEvent::NoteOff { pitch }));
        }
        self.gui_notes = want;
    }

    fn sync_shift(&mut self, ui: &mut egui::Ui) {
        let pedal = !ui.ctx().text_edit_focused()
            && ui.input(|i| i.modifiers.shift && !i.modifiers.command && !i.modifiers.ctrl);
        if pedal != self.shift_down {
            self.shift_down = pedal;
            self.engine.send(Command::Midi(MidiEvent::Pedal(pedal)));
        }
    }

    fn paint_piano(&self, ui: &mut egui::Ui, rect: Rect) -> Option<u8> {
        let base = self.octave as u8;
        let whites: Vec<u8> = (0..24)
            .map(|i| base.saturating_add(i))
            .filter(|pitch| *pitch < 128 && !is_black_key(*pitch))
            .collect();
        if whites.is_empty() {
            return None;
        }
        let white_w = rect.width() / whites.len() as f32;
        let mut white_rects = Vec::new();
        for (index, pitch) in whites.iter().enumerate() {
            let key = Rect::from_min_size(
                Pos2::new(rect.left() + index as f32 * white_w, rect.top()),
                Vec2::new(white_w - 2.0, rect.height()),
            );
            white_rects.push((*pitch, key));
        }
        let mut black_rects = Vec::new();
        for (index, pitch) in whites.iter().enumerate() {
            let black = pitch.saturating_add(1);
            if black < 128 && is_black_key(black) {
                let key = Rect::from_min_size(
                    Pos2::new(
                        rect.left() + (index as f32 + 1.0) * white_w - white_w * 0.32,
                        rect.top(),
                    ),
                    Vec2::new(white_w * 0.58, rect.height() * 0.62),
                );
                black_rects.push((black, key));
            }
        }
        let pointer = ui.input(|i| {
            if i.pointer.primary_down() {
                i.pointer.interact_pos()
            } else {
                None
            }
        });
        let mut held = None;
        if let Some(pos) = pointer {
            if let Some((pitch, _)) = black_rects.iter().find(|(_, key)| key.contains(pos)) {
                held = Some(*pitch);
            } else if let Some((pitch, _)) = white_rects.iter().find(|(_, key)| key.contains(pos)) {
                held = Some(*pitch);
            }
        }
        let painter = ui.painter();
        for (pitch, key) in &white_rects {
            let down = held == Some(*pitch) || self.engine.lights.lit(*pitch);
            painter.rect_filled(*key, 4, if down { Color32::from_rgb(255, 214, 140) } else { Color32::WHITE });
            painter.rect_stroke(*key, 4, Stroke::new(1.0, Color32::from_rgb(180, 174, 164)), egui::StrokeKind::Inside);
            if pitch % 12 == 0 {
                painter.text(
                    key.center_bottom() - Vec2::new(0.0, 12.0),
                    Align2::CENTER_CENTER,
                    note_name(*pitch),
                    FontId::proportional(11.0),
                    INK,
                );
            }
        }
        for (pitch, key) in &black_rects {
            let down = held == Some(*pitch) || self.engine.lights.lit(*pitch);
            let fill = if down {
                Color32::from_rgb(90, 78, 70)
            } else {
                Color32::from_rgb(42, 46, 50)
            };
            painter.rect_filled(*key, 3, fill);
        }
        held
    }

    fn paint_pads(&self, ui: &mut egui::Ui, rect: Rect) -> Option<u8> {
        let gap = 8.0;
        let width = (rect.width() - gap * (DRUM_ROWS.len() as f32 - 1.0)) / DRUM_ROWS.len() as f32;
        let pointer = ui.input(|i| {
            if i.pointer.primary_down() {
                i.pointer.interact_pos()
            } else {
                None
            }
        });
        let mut held = None;
        let painter = ui.painter();
        for (index, (pitch, name)) in DRUM_ROWS.iter().enumerate() {
            let pad = Rect::from_min_size(
                Pos2::new(rect.left() + index as f32 * (width + gap), rect.top()),
                Vec2::new(width, rect.height()),
            );
            let down = pointer.map(|pos| pad.contains(pos)).unwrap_or(false);
            if down {
                held = Some(*pitch);
            }
            let lit = down || self.engine.lights.lit(*pitch);
            let color = TRACK_COLORS[index % TRACK_COLORS.len()];
            painter.rect_filled(pad, 8, if lit { color } else { tint(color, 0.55) });
            painter.text(
                pad.center(),
                Align2::CENTER_CENTER,
                *name,
                FontId::proportional(14.0),
                Color32::WHITE,
            );
        }
        held
    }

    fn paint_section_banner(&self, painter: &egui::Painter, rect: Rect) {
        let index = self
            .song
            .section
            .min(self.song.sections.len().saturating_sub(1));
        let (name, color_index) = self
            .song
            .sections
            .get(index)
            .map(|section| (section.name.clone(), section.color))
            .unwrap_or_else(|| ("Section 1".to_string(), 0));
        let color = TRACK_COLORS[color_index as usize % TRACK_COLORS.len()];
        painter.rect_filled(rect, 6.0, color);
        let text_rect = rect.shrink2(Vec2::new(12.0, 2.0));
        painter.with_clip_rect(text_rect).text(
            text_rect.left_center(),
            Align2::LEFT_CENTER,
            name,
            FontId::proportional(15.0),
            Color32::WHITE,
        );
    }

    fn paint_ruler(&self, painter: &egui::Painter, rect: Rect) {
        painter.rect_filled(rect, 0, PAPER_DARK);
        let beats = rect.width() as f64 / self.px_per_beat;
        let last = (self.view_beat + beats).ceil() as i32 + 1;
        let mut beat = self.view_beat.floor() as i32;
        while beat <= last {
            if beat >= 0 {
                let x = self.x_of(beat as f64, rect.left());
                if x >= rect.left() && x <= rect.right() {
                    let bar = beat % 4 == 0;
                    painter.line_segment(
                        [Pos2::new(x, rect.bottom() - if bar { 10.0 } else { 6.0 }), Pos2::new(x, rect.bottom())],
                        Stroke::new(1.0, INK),
                    );
                    if bar {
                        painter.text(
                            Pos2::new(x + 3.0, rect.center().y),
                            Align2::LEFT_CENTER,
                            format!("{}", beat / 4 + 1),
                            FontId::proportional(12.0),
                            INK,
                        );
                    }
                }
            }
            beat += 1;
        }
        self.paint_playhead(painter, rect, rect.left());
    }

    fn paint_lane(&self, painter: &egui::Painter, rect: Rect, index: usize) {
        let color = TRACK_COLORS[self.song.tracks[index].color as usize % TRACK_COLORS.len()];
        if self.song.loop_enabled {
            self.paint_loop(painter, rect, rect.left());
        }
        let mid = rect.center().y;
        let lane = rect.shrink(3.0);
        for note in &self.song.tracks[index].notes {
            let x0 = self.x_of(note.start, rect.left()).max(lane.left());
            let x1 = self.x_of(note.end(), rect.left()).min(lane.right());
            if x1 - x0 < 1.0 {
                continue;
            }
            let amp = (lane.height() * 0.42) * (note.velocity as f32 / 127.0).clamp(0.45, 1.0);
            let body = Rect::from_min_max(Pos2::new(x0, mid - amp), Pos2::new(x1, mid + amp));
            painter.rect_filled(body, 2, color.gamma_multiply(0.9));
        }
        self.paint_playhead(painter, rect, rect.left());
    }

    fn paint_roll(&self, painter: &egui::Painter, rect: Rect) {
        painter.rect_filled(rect, 8, Color32::WHITE);
        let grid = note_area(rect);
        let drums = self.drums();
        if drums {
            self.paint_drum_rows(painter, rect, grid);
        } else {
            self.paint_pitch_rows(painter, rect, grid);
        }
        self.paint_grid_lines(painter, grid);
        if self.song.loop_enabled {
            self.paint_loop(painter, grid, grid.left());
        }
        let track = self.armed();
        let color = TRACK_COLORS[self.song.tracks[track].color as usize % TRACK_COLORS.len()];
        for (index, note) in self.song.tracks[track].notes.iter().enumerate() {
            let full = self.note_rect(note, grid);
            let visible = full.intersect(grid);
            if visible.width() <= 0.5 || visible.height() <= 0.5 {
                continue;
            }
            painter.rect_filled(visible, 3, color);
            if self.selected_note == Some(index) {
                painter.rect_stroke(visible, 3, Stroke::new(2.0, INK), egui::StrokeKind::Outside);
            }
        }
        let ruler = Rect::from_min_max(Pos2::new(grid.left(), rect.top()), Pos2::new(rect.right(), grid.top()));
        painter.rect_filled(ruler, 0, PAPER_DARK);
        self.paint_bar_ticks(painter, ruler);
        self.paint_playhead(painter, rect, grid.left());
    }

    fn paint_pitch_rows(&self, painter: &egui::Painter, rect: Rect, grid: Rect) {
        let mut pitch = self.top_pitch;
        let mut y = grid.top();
        while y < grid.bottom() && pitch >= 0 {
            let row = Rect::from_min_size(Pos2::new(grid.left(), y), Vec2::new(grid.width(), ROW_H));
            let key = Rect::from_min_size(Pos2::new(rect.left(), y), Vec2::new(KEY_W - 4.0, ROW_H));
            let black = is_black_key(pitch as u8);
            painter.rect_filled(
                row,
                0,
                if black {
                    Color32::from_rgb(236, 232, 226)
                } else {
                    Color32::WHITE
                },
            );
            painter.rect_filled(
                key,
                0,
                if black {
                    Color32::from_rgb(58, 64, 68)
                } else {
                    Color32::from_rgb(255, 252, 247)
                },
            );
            if pitch % 12 == 0 {
                painter.text(
                    key.left_center() + Vec2::new(6.0, 0.0),
                    Align2::LEFT_CENTER,
                    note_name(pitch as u8),
                    FontId::proportional(11.0),
                    if black { CREAM } else { INK },
                );
            }
            y += ROW_H;
            pitch -= 1;
        }
    }

    fn paint_drum_rows(&self, painter: &egui::Painter, rect: Rect, grid: Rect) {
        let row_h = self.row_height(grid);
        for (index, (pitch, name)) in DRUM_ROWS.iter().enumerate() {
            let y = grid.top() + index as f32 * row_h;
            let row = Rect::from_min_size(Pos2::new(grid.left(), y), Vec2::new(grid.width(), row_h));
            let key = Rect::from_min_size(Pos2::new(rect.left(), y), Vec2::new(KEY_W - 4.0, row_h));
            painter.rect_filled(
                row,
                0,
                if index % 2 == 0 {
                    Color32::WHITE
                } else {
                    Color32::from_rgb(240, 236, 228)
                },
            );
            painter.rect_filled(key, 4, TRACK_COLORS[index % TRACK_COLORS.len()]);
            painter.text(
                key.left_center() + Vec2::new(8.0, 0.0),
                Align2::LEFT_CENTER,
                format!("{name} {pitch}"),
                FontId::proportional(12.0),
                Color32::WHITE,
            );
        }
    }

    fn paint_grid_lines(&self, painter: &egui::Painter, grid: Rect) {
        let step = self.song.quantize_division;
        if self.px_per_beat * step < 8.0 {
            return;
        }
        let start = (self.view_beat / step).floor() * step;
        let end = self.view_beat + grid.width() as f64 / self.px_per_beat;
        let mut beat = start;
        while beat < end + step {
            let x = self.x_of(beat, grid.left());
            if x >= grid.left() && x <= grid.right() {
                let near_bar = (beat / 4.0).fract().abs() < 0.001 || (beat / 4.0).fract() > 0.999;
                painter.line_segment(
                    [Pos2::new(x, grid.top()), Pos2::new(x, grid.bottom())],
                    Stroke::new(
                        1.0,
                        if near_bar {
                            Color32::from_rgb(190, 184, 172)
                        } else {
                            Color32::from_rgb(226, 220, 208)
                        },
                    ),
                );
            }
            beat += step;
        }
    }

    fn paint_bar_ticks(&self, painter: &egui::Painter, ruler: Rect) {
        let mut beat = (self.view_beat / 4.0).floor() as i32 * 4;
        let end = self.view_beat + ruler.width() as f64 / self.px_per_beat + 4.0;
        while (beat as f64) < end {
            if beat >= 0 {
                let x = self.x_of(beat as f64, ruler.left());
                if x >= ruler.left() && x <= ruler.right() {
                    painter.text(
                        Pos2::new(x + 4.0, ruler.center().y),
                        Align2::LEFT_CENTER,
                        format!("{}", beat / 4 + 1),
                        FontId::proportional(12.0),
                        INK,
                    );
                }
            }
            beat += 4;
        }
    }

    fn paint_loop(&self, painter: &egui::Painter, rect: Rect, left: f32) {
        let x0 = self.x_of(0.0, left).max(rect.left());
        let x1 = self.x_of(self.song.loop_end_beats(), left).min(rect.right());
        if x1 > x0 {
            painter.rect_filled(
                Rect::from_min_max(Pos2::new(x0, rect.top()), Pos2::new(x1, rect.bottom())),
                0,
                Color32::from_rgba_unmultiplied(61, 139, 122, 22),
            );
        }
    }

    fn paint_playhead(&self, painter: &egui::Painter, rect: Rect, left: f32) {
        let x = self.x_of(self.shown_beat(), left);
        if x >= left && x <= rect.right() {
            let color = if self.engine.recording() { REC } else { ACCENT };
            painter.line_segment(
                [Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())],
                Stroke::new(2.0, color),
            );
        }
    }

    fn note_rect(&self, note: &Note, grid: Rect) -> Rect {
        let x = self.x_of(note.start, grid.left());
        let w = (note.duration * self.px_per_beat).max(4.0) as f32;
        let y = self.pitch_y(note.pitch, grid);
        let h = (self.row_height(grid) - 3.0).max(4.0);
        Rect::from_min_size(Pos2::new(x, y + 1.0), Vec2::new(w, h))
    }

    fn hit_note(&self, pos: Pos2, grid: Rect) -> Option<(usize, bool)> {
        let track = self.armed();
        for (index, note) in self.song.tracks[track].notes.iter().enumerate().rev() {
            let rect = self.note_rect(note, grid);
            if rect.contains(pos) {
                let resize = pos.x >= rect.right() - 8.0 && rect.width() > 14.0;
                return Some((index, resize));
            }
        }
        None
    }

    fn row_height(&self, grid: Rect) -> f32 {
        if self.drums() {
            (grid.height() / DRUM_ROWS.len() as f32).clamp(22.0, 48.0)
        } else {
            ROW_H
        }
    }

    fn pitch_y(&self, pitch: u8, grid: Rect) -> f32 {
        if self.drums() {
            let row = DRUM_ROWS.iter().position(|(p, _)| *p == pitch).unwrap_or(0);
            grid.top() + row as f32 * self.row_height(grid)
        } else {
            grid.top() + (self.top_pitch - pitch as i32) as f32 * ROW_H
        }
    }

    fn pitch_at(&self, y: f32, grid: Rect) -> u8 {
        if self.drums() {
            let row_h = self.row_height(grid);
            let row = ((y - grid.top()) / row_h).floor() as isize;
            let row = row.clamp(0, DRUM_ROWS.len() as isize - 1) as usize;
            DRUM_ROWS[row].0
        } else {
            let row = ((y - grid.top()) / ROW_H).floor() as i32;
            (self.top_pitch - row).clamp(0, 127) as u8
        }
    }

    fn x_of(&self, beat: f64, left: f32) -> f32 {
        left + ((beat - self.view_beat) * self.px_per_beat) as f32
    }

    fn beat_of(&self, x: f32, left: f32) -> f64 {
        self.view_beat + (x - left) as f64 / self.px_per_beat
    }

    fn snap(&self, beat: f64) -> f64 {
        if self.song.snap_edits {
            snap_beat(beat, self.song.quantize_division)
        } else {
            beat.max(0.0)
        }
    }

    fn local_beat(&self, song_beat: f64) -> f64 {
        song_beat - self.song.section_start(self.song.section)
    }

    fn song_beat(&self, local: f64) -> f64 {
        local + self.song.section_start(self.song.section)
    }

    fn follow_playhead_section(&mut self) {
        if !matches!(self.drag, Drag::None) || Instant::now() < self.hold_section_until {
            return;
        }
        if self.play_scope != PlayScope::Song || !self.engine.playing() {
            return;
        }
        let index = self.song.section_at(self.engine.position());
        if index == self.song.section || index >= self.song.sections.len() {
            return;
        }
        self.loop_pick = None;
        self.edit_moving = false;
        self.move_drag = None;
        self.fx_track = None;
        self.song.store_current();
        self.song.section = index;
        self.song.load_current();
        self.selected_note = None;
        self.view_beat = 0.0;
        self.zoom_custom = false;
    }

    fn select_section(&mut self, index: usize, seek: bool) {
        if index >= self.song.sections.len() {
            return;
        }
        self.loop_pick = None;
        self.edit_moving = false;
        self.move_drag = None;
        self.fx_track = None;
        self.song.store_current();
        self.song.section = index;
        self.song.load_current();
        self.selected_note = None;
        self.view_beat = 0.0;
        self.zoom_custom = false;
        self.hold_section_until = Instant::now() + Duration::from_millis(400);
        self.dirty = true;
        if seek {
            self.seek_section(index);
        }
    }

    fn seek_section(&mut self, index: usize) {
        match self.play_scope {
            PlayScope::Section => self.engine.send(Command::Seek(0.0)),
            PlayScope::Song => self.engine.send(Command::Seek(self.song.section_start(index))),
        }
    }

    fn set_section_bars(&mut self, index: usize, bars: u32) {
        let bars = bars.clamp(1, 32);
        if index >= self.song.sections.len() || self.song.sections[index].bars == bars {
            return;
        }
        self.gesture_undo = false;
        self.push_undo();
        self.gesture_undo = false;
        if index == self.song.section {
            self.song.store_current();
        }
        let section = &mut self.song.sections[index];
        section.bars = bars;
        let end = section.length_beats();
        for track in &mut section.tracks {
            track.notes.retain(|note| note.start < end - 0.001);
            for note in &mut track.notes {
                if note.end() > end {
                    note.duration = (end - note.start).max(0.05);
                }
            }
        }
        if index == self.song.section {
            self.zoom_custom = false;
            self.song.load_current();
            let length = self.song.sections[index].length_beats();
            let step = self.song.quantize_division.max(0.05);
            if let Some(pick) = self.loop_pick.as_mut() {
                pick.start = pick.start.clamp(0.0, (length - step).max(0.0));
                pick.end = pick.end.clamp((pick.start + step).min(length), length.max(step));
                if pick.end > length {
                    pick.end = length;
                }
            }
        }
        self.dirty = true;
    }

    fn add_section(&mut self) {
        if self.song.sections.len() >= 24 {
            self.message = "Twenty-four sections is the limit for now.".to_string();
            return;
        }
        self.gesture_undo = false;
        self.push_undo();
        self.gesture_undo = false;
        let name = self.song.next_section_name();
        let color = self.song.next_section_color();
        self.song.store_current();
        let mut tracks = self.song.tracks.clone();
        for track in &mut tracks {
            track.notes.clear();
        }
        let index = self.song.sections.len();
        self.song.sections.push(Section {
            name,
            color,
            icon: 0,
            bars: 4,
            tracks,
            notes: Vec::new(),
        });
        self.select_section(index, true);
        self.gesture_undo = false;
    }

    fn copy_section(&mut self, index: usize) {
        self.song.store_current();
        if let Some(section) = self.song.sections.get(index) {
            self.section_clip = Some(section.clone());
        }
    }

    fn paste_section(&mut self, index: usize) {
        let Some(mut clip) = self.section_clip.clone() else {
            return;
        };
        if self.song.sections.len() >= 24 {
            self.message = "Twenty-four sections is the limit for now.".to_string();
            return;
        }
        if self
            .song
            .sections
            .iter()
            .any(|section| section.color == clip.color)
        {
            if let Some(color) = (0..TRACK_COLORS.len() as u8)
                .find(|color| self.song.sections.iter().all(|section| section.color != *color))
            {
                clip.color = color;
            }
        }
        let insert_at = (index + 1).min(self.song.sections.len());
        self.gesture_undo = false;
        self.push_undo();
        self.gesture_undo = false;
        self.song.store_current();
        if self.song.section >= insert_at {
            self.song.section += 1;
        }
        self.song.sections.insert(insert_at, clip);
        self.select_section(insert_at, true);
        self.gesture_undo = false;
        self.message.clear();
    }

    fn delete_section(&mut self, index: usize) {
        if self.song.sections.len() <= 1 || index >= self.song.sections.len() {
            return;
        }
        self.gesture_undo = false;
        self.push_undo();
        self.gesture_undo = false;
        self.song.store_current();
        self.song.sections.remove(index);
        if self.song.section > index {
            self.song.section -= 1;
        }
        if self.song.section >= self.song.sections.len() {
            self.song.section = self.song.sections.len() - 1;
        }
        self.song.load_current();
        self.selected_note = None;
        self.view_beat = 0.0;
        self.hold_section_until = Instant::now() + Duration::from_millis(400);
        self.dirty = true;
        self.seek_section(self.song.section);
        self.gesture_undo = false;
    }

    fn move_section(&mut self, from: usize, onto: usize, after: bool) {
        self.gesture_undo = false;
        self.push_undo();
        self.gesture_undo = false;
        if self.song.move_section(from, onto, after) {
            self.selected_note = None;
            self.view_beat = 0.0;
            self.hold_section_until = Instant::now() + Duration::from_millis(400);
            self.dirty = true;
            self.seek_section(self.song.section);
        } else {
            self.undo.pop();
        }
        self.gesture_undo = false;
    }

    fn sections_panel(&mut self, ui: &mut egui::Ui) {
        egui::Panel::bottom("sections")
            .exact_size(112.0)
            .frame(
                Frame::NONE
                    .fill(PAPER)
                    .inner_margin(Margin::symmetric(12, 8)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Sections").strong().color(INK));
                    ui.label(RichText::new("drag to reorder").size(12.0).color(INK));
                });
                ui.horizontal_top(|ui| {
                    egui::ScrollArea::horizontal()
                    .id_salt("section-scroll")
                    .show(ui, |ui| {
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            let count = self.song.sections.len();
                            for index in 0..count {
                                self.section_chip(ui, index);
                            }
                            let add = ui.add_sized(
                                [64.0, 64.0],
                                egui::Button::new(RichText::new("+").size(28.0)),
                            );
                            if add.clicked() {
                                self.add_section();
                            }
                            add.on_hover_text("Add an empty section");
                        });
                    });
                });
            });
    }

    fn section_chip(&mut self, ui: &mut egui::Ui, index: usize) {
        let selected = self.song.section == index;
        let color = TRACK_COLORS[self.song.sections[index].color as usize % TRACK_COLORS.len()];
        let icon = self.song.sections[index].icon;
        let bars = self.song.sections[index].bars;
        let name = self.song.sections[index].name.clone();
        let (rect, response) = ui.allocate_exact_size(Vec2::splat(64.0), Sense::click_and_drag());
        let response = response.on_hover_cursor(egui::CursorIcon::Grab).on_hover_text(
            "Click to work in this section. Drag to reorder. Right-click to copy or change it.",
        );

        let painter = ui.painter().clone();
        painter.rect_filled(rect, 8.0, color);
        let name_band = Rect::from_min_max(Pos2::new(rect.left(), rect.bottom() - 18.0), rect.max);
        painter.with_clip_rect(name_band).rect_filled(
            rect,
            8.0,
            Color32::from_black_alpha(90),
        );
        let stroke = if selected {
            Stroke::new(3.0, INK)
        } else {
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 180))
        };
        painter.rect_stroke(rect, 8.0, stroke, egui::StrokeKind::Inside);
        paint_track_icon(
            &painter,
            Rect::from_center_size(Pos2::new(rect.center().x, rect.top() + 22.0), Vec2::splat(28.0)),
            icon,
            Color32::WHITE,
        );
        painter.text(
            rect.right_top() + Vec2::new(-5.0, 4.0),
            Align2::RIGHT_TOP,
            format!("{bars}"),
            FontId::proportional(11.0),
            Color32::WHITE,
        );
        let name_rect = Rect::from_min_max(
            Pos2::new(rect.left() + 4.0, rect.bottom() - 16.0),
            Pos2::new(rect.right() - 4.0, rect.bottom() - 1.0),
        );
        let mut name_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(name_rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        name_ui.set_clip_rect(name_rect);
        name_ui.add(
            egui::Label::new(RichText::new(name).size(11.0).color(Color32::WHITE))
                .truncate()
                .selectable(false),
        );

        if response.dnd_hover_payload::<usize>().is_some() {
            let after = response
                .hover_pos()
                .map(|pos| pos.x > rect.center().x)
                .unwrap_or(false);
            let x = if after { rect.right() - 1.5 } else { rect.left() + 1.5 };
            painter.vline(x, rect.y_range(), Stroke::new(3.0, INK));
        }
        if response.clicked() {
            self.select_section(index, true);
        }
        if response.drag_started_by(egui::PointerButton::Primary) {
            egui::DragAndDrop::set_payload(ui.ctx(), index);
        }
        self.section_menu(&response, index, color);
        if let Some(from) = response.dnd_release_payload::<usize>() {
            let after = response
                .interact_pointer_pos()
                .map(|pos| pos.x > rect.center().x)
                .unwrap_or(false);
            self.move_section(*from, index, after);
        }
    }

    fn section_menu(&mut self, response: &egui::Response, index: usize, color: Color32) {
        let current_icon = self.song.sections[index].icon;
        let current_color = self.song.sections[index].color;
        let mut name = self.song.sections[index].name.clone();
        let mut name_changed = false;
        let mut bars = self.song.sections[index].bars;
        let mut bars_changed = false;
        let mut copy = false;
        let mut paste = false;
        let mut delete = false;
        let can_paste = self.section_clip.is_some();
        let mut icon_pick = None;
        let mut color_pick = None;
        egui::Popup::context_menu(response)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .align(egui::RectAlign::TOP_START)
            .show(|ui| {
                ui.set_min_width(200.0);
                if ui.button("Copy").clicked() {
                    copy = true;
                    ui.close();
                }
                if ui
                    .add_enabled(can_paste, egui::Button::new("Paste"))
                    .on_hover_text(if can_paste {
                        "Paste as a new section after this one"
                    } else {
                        "Copy a section first"
                    })
                    .clicked()
                {
                    paste = true;
                    ui.close();
                }
                if self.song.sections.len() > 1 && ui.button("Delete").clicked() {
                    delete = true;
                    ui.close();
                }
                ui.separator();
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Bars").size(12.0).color(INK));
                    ui.style_mut().visuals.override_text_color = Some(INK);
                    if ui
                        .add(egui::DragValue::new(&mut bars).range(1..=32).speed(0.08))
                        .changed()
                    {
                        bars_changed = true;
                    }
                });
                ui.label(RichText::new("Name").size(12.0).color(INK));
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut name)
                            .desired_width(184.0)
                            .id_salt(("section-rename", index)),
                    )
                    .changed()
                {
                    name_changed = true;
                }
                ui.label(RichText::new("Colour").size(12.0).color(INK));
                ui.horizontal_wrapped(|ui| {
                    ui.set_max_width(188.0);
                    for (swatch, fill) in TRACK_COLORS.iter().enumerate() {
                        let (slot, slot_response) =
                            ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
                        ui.painter().rect_filled(slot, 4, *fill);
                        if current_color == swatch as u8 {
                            ui.painter().rect_stroke(
                                slot,
                                4,
                                Stroke::new(2.0, INK),
                                egui::StrokeKind::Inside,
                            );
                        }
                        if slot_response.clicked() {
                            color_pick = Some(swatch as u8);
                            ui.close();
                        }
                    }
                });
                ui.label(RichText::new("Icon").size(12.0).color(INK));
                ui.horizontal_wrapped(|ui| {
                    ui.set_max_width(188.0);
                    for icon in 0..ICON_COUNT {
                        let (slot, slot_response) =
                            ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                        let fill = if current_icon == icon { color } else { PAPER_DARK };
                        let ink = if current_icon == icon {
                            Color32::WHITE
                        } else {
                            INK
                        };
                        ui.painter().rect_filled(slot, 6, fill);
                        paint_track_icon(ui.painter(), slot.shrink(6.0), icon, ink);
                        if slot_response.clicked() {
                            icon_pick = Some(icon);
                            ui.close();
                        }
                    }
                });
            });
        if name_changed {
            self.song.sections[index].name = name;
            self.dirty = true;
        }
        if bars_changed {
            self.set_section_bars(index, bars);
        }
        if copy {
            self.copy_section(index);
        }
        if paste {
            self.paste_section(index);
        }
        if delete {
            self.delete_section(index);
        }
        if let Some(icon) = icon_pick {
            self.song.sections[index].icon = icon;
            self.dirty = true;
        }
        if let Some(color) = color_pick {
            self.song.sections[index].color = color;
            self.dirty = true;
        }
    }

    fn status(&mut self, ui: &mut egui::Ui) {
        egui::Panel::bottom("status")
            .exact_size(48.0)
            .frame(
                Frame::NONE
                    .fill(PAPER_DARK)
                    .inner_margin(Margin::symmetric(10, 8)),
            )
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(RichText::new("Whole Track").strong().color(INK));
                    let song_on = self.play_scope == PlayScope::Song && self.engine.playing();
                    let label = if song_on { "Pause" } else { "Play" };
                    let fill = if song_on {
                        Color32::from_rgb(24, 120, 78)
                    } else {
                        PLAY_GREEN
                    };
                    if footer_button(ui, label, fill)
                        .on_hover_text("Play or pause the whole track")
                        .clicked()
                    {
                        if song_on {
                            self.pause_song();
                        } else {
                            self.play_song();
                        }
                    }
                    if footer_button(ui, "Stop", Color32::from_rgb(70, 90, 98))
                        .on_hover_text("Stop and go back to the start of the whole track")
                        .clicked()
                    {
                        self.stop_song();
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (rect, response) =
                        ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                    if response.hovered() {
                        ui.painter().circle_filled(
                            rect.center(),
                            13.0,
                            Color32::from_rgb(214, 206, 190),
                        );
                    }
                    paint_gear(
                        ui.painter(),
                        rect.shrink(4.0),
                        INK,
                        if response.hovered() {
                            Color32::from_rgb(214, 206, 190)
                        } else {
                            PAPER_DARK
                        },
                    );
                    response.clone().on_hover_text("Settings");
                    if response.clicked() {
                        self.show_settings = true;
                        self.midi.rescan_now();
                    }
                    if !self.message.is_empty() {
                        ui.add(
                            egui::Label::new(RichText::new(&self.message).size(13.0).color(INK))
                                .truncate(),
                        );
                    }
                    });
                });
            });
    }

    fn choose_output(&mut self, choice: Option<String>) {
        if self.engine.output_choice == choice && self.engine.error.is_none() {
            return;
        }
        let position = self.engine.position();
        let playing = self.engine.playing();
        let recording = self.engine.recording();
        self.engine.reopen_output(choice);
        self.flush();
        self.engine.send(Command::Seek(position));
        if recording {
            self.engine.send(Command::Record { count_in: false });
        } else if playing {
            self.engine.send(Command::Play);
        }
    }

    fn settings_modal(&mut self, ctx: &egui::Context) {
        if !self.show_settings {
            return;
        }
        let modal = egui::Modal::new(egui::Id::unique("settings"))
            .frame(
                Frame::NONE
                    .fill(PAPER)
                    .stroke(Stroke::new(1.0, PAPER_DARK))
                    .inner_margin(16)
                    .corner_radius(8.0),
            )
            .show(ctx, |ui| {
                ui.set_min_width(420.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Settings").strong().size(18.0).color(INK));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Close").clicked() {
                            ui.close();
                        }
                    });
                });
                ui.add_space(12.0);
                let ports = self.midi.available().to_vec();
                let devices = crate::engine::output_device_names();
                let mut output = self.engine.output_choice.clone();
                let output_before = output.clone();
                let mut midi_toggles = Vec::new();
                let mut enable_all = false;
                egui::Grid::new("settings-fields")
                    .num_columns(2)
                    .spacing([16.0, 12.0])
                    .show(ui, |ui| {
                        ui.label(RichText::new("MIDI input").color(INK));
                        let summary = midi_summary(&ports, |name| self.midi.is_enabled(name));
                        ui.add_enabled_ui(!ports.is_empty(), |ui| {
                            egui::ComboBox::from_id_salt("settings-midi")
                                .selected_text(summary)
                                .width(240.0)
                                .truncate()
                                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                                .show_ui(ui, |ui| {
                                    let all_on = ports.iter().all(|name| self.midi.is_enabled(name));
                                    if ui.selectable_label(all_on, "All keyboards").clicked() {
                                        enable_all = true;
                                        ui.close();
                                    }
                                    ui.separator();
                                    for name in &ports {
                                        let mut on = self.midi.is_enabled(name);
                                        if ui.checkbox(&mut on, name).changed() {
                                            midi_toggles.push((name.clone(), on));
                                        }
                                    }
                                });
                        });
                        ui.end_row();
                        ui.label(RichText::new("Output").color(INK));
                        let output_label = output.clone().unwrap_or_else(|| "Automatic".to_string());
                        egui::ComboBox::from_id_salt("settings-output")
                            .selected_text(output_label)
                            .width(240.0)
                            .truncate()
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut output, None, "Automatic");
                                for name in &devices {
                                    ui.selectable_value(
                                        &mut output,
                                        Some(name.clone()),
                                        name.as_str(),
                                    );
                                }
                            });
                        ui.end_row();
                    });
                if enable_all {
                    for name in &ports {
                        self.midi.set_enabled(name, true);
                    }
                }
                for (name, on) in midi_toggles {
                    self.midi.set_enabled(&name, on);
                }
                if output != output_before {
                    self.choose_output(output);
                }
                if let Some(err) = &self.midi.error {
                    ui.add_space(8.0);
                    ui.label(RichText::new(err).size(12.0).color(REC));
                }
                if let Some(err) = &self.engine.error {
                    ui.add_space(4.0);
                    ui.label(RichText::new(err).size(12.0).color(REC));
                }
            });
        if modal.should_close() {
            self.show_settings = false;
        }
    }

    fn fx_modal(&mut self, ctx: &egui::Context) {
        let Some(index) = self.fx_track else {
            return;
        };
        if index >= self.song.tracks.len() {
            self.fx_track = None;
            return;
        }
        let name = self.song.tracks[index].name.clone();
        let mut fx = self.song.tracks[index].fx;
        let defaults = TrackFx::default();
        let mut changed = false;
        let mut copy = false;
        let mut paste = false;
        let can_paste = self.fx_clip.is_some();
        let modal = egui::Modal::new(egui::Id::unique("track-fx"))
            .frame(
                Frame::NONE
                    .fill(PAPER)
                    .stroke(Stroke::new(1.0, PAPER_DARK))
                    .inner_margin(16)
                    .corner_radius(8.0),
            )
            .show(ctx, |ui| {
                ui.set_min_width(360.0);
                ui.style_mut().visuals.override_text_color = Some(INK);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("Effects — {name}"))
                            .strong()
                            .size(18.0)
                            .color(INK),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Close").clicked() {
                            ui.close();
                        }
                    });
                });
                ui.add_space(4.0);
                ui.label(RichText::new("Only this track.").size(12.0).color(INK));
                ui.add_space(10.0);
                changed |= effect_slider(ui, "Reverb", &mut fx.reverb, "Amount", defaults.reverb);
                changed |= effect_slider(ui, "", &mut fx.room, "Room", defaults.room);
                ui.add_space(8.0);
                let time_label = format!("Time ({})", fx.echo_time_label());
                changed |= effect_slider(ui, "Echo", &mut fx.echo, "Amount", defaults.echo);
                changed |= effect_slider(ui, "", &mut fx.echo_time, &time_label, defaults.echo_time);
                changed |= effect_slider(
                    ui,
                    "",
                    &mut fx.echo_repeats,
                    "Repeats",
                    defaults.echo_repeats,
                );
                ui.add_space(8.0);
                changed |= effect_slider(ui, "Drive", &mut fx.drive, "Amount", defaults.drive);
                ui.add_space(8.0);
                changed |= effect_slider(ui, "Chorus", &mut fx.chorus, "Amount", defaults.chorus);
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui.button("Copy effects").clicked() {
                        copy = true;
                    }
                    if ui
                        .add_enabled(can_paste, egui::Button::new("Paste effects"))
                        .on_hover_text(if can_paste {
                            "Use the copied effects on this track"
                        } else {
                            "Copy effects from a track first"
                        })
                        .clicked()
                    {
                        paste = true;
                    }
                });
                ui.add_space(6.0);
                if ui.button("Clear effects").clicked() {
                    fx = TrackFx::default();
                    changed = true;
                }
            });
        if changed && index < self.song.tracks.len() {
            self.song.tracks[index].fx = fx;
            self.song.store_current();
            self.dirty = true;
        }
        if copy && index < self.song.tracks.len() {
            self.fx_clip = Some(self.song.tracks[index].fx);
        }
        if paste {
            if let Some(clip) = self.fx_clip {
                if index < self.song.tracks.len() {
                    self.song.tracks[index].fx = clip;
                    self.song.store_current();
                    self.dirty = true;
                }
            }
        }
        if modal.should_close() {
            self.fx_track = None;
        }
    }

    fn instruments_modal(&mut self, ctx: &egui::Context) {
        if !self.library.open {
            return;
        }
        let viewport = ctx.viewport_rect();
        let outer = viewport.shrink(28.0);
        let width = (outer.width() * 0.86)
            .clamp(480.0, 860.0)
            .min(outer.width())
            .max(280.0);
        let height = (outer.height() * 0.82)
            .clamp(360.0, 620.0)
            .min(outer.height())
            .max(240.0);
        let panel = Rect::from_min_size(
            Pos2::new(
                (outer.center().x - width * 0.5).clamp(outer.left(), (outer.right() - width).max(outer.left())),
                (outer.center().y - height * 0.5).clamp(outer.top(), (outer.bottom() - height).max(outer.top())),
            ),
            Vec2::new(width, height),
        );
        let id = egui::Id::unique((
            "instrument-browser-contained",
            width.round() as i32,
            height.round() as i32,
        ));

        let backdrop = egui::Area::new(id.with("dim"))
            .order(egui::Order::Foreground)
            .fixed_pos(viewport.min)
            .default_size(viewport.size())
            .constrain(false)
            .interactable(true)
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                let (rect, response) = ui.allocate_exact_size(viewport.size(), Sense::click());
                ui.set_clip_rect(viewport);
                ui.painter()
                    .rect_filled(rect, 0.0, Color32::from_black_alpha(90));
                response.clicked()
            });

        let panel_ui = egui::Area::new(id)
            .order(egui::Order::Foreground)
            .fixed_pos(panel.min)
            .default_size(panel.size())
            .constrain(false)
            .interactable(true)
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                let (bounds, _) = ui.allocate_exact_size(panel.size(), Sense::click());
                ui.shrink_clip_rect(bounds);
                ui.painter().rect(
                    bounds,
                    8.0,
                    PAPER,
                    Stroke::new(1.0, PAPER_DARK),
                    egui::StrokeKind::Inside,
                );
                let inner = bounds.shrink(14.0);
                let mut ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(inner)
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                ui.shrink_clip_rect(bounds);
                ui.set_max_width(inner.width());
                ui.set_max_height(inner.height());
                ui.style_mut().visuals.override_text_color = Some(INK);
                self.instruments_body(&mut ui, inner.width())
            });

        let escape = ctx.input_mut(|input| {
            input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
        });
        if backdrop.inner || panel_ui.inner || escape {
            self.library.open = false;
        }
    }

    fn instruments_body(&mut self, ui: &mut egui::Ui, width: f32) -> bool {
        let mut close = false;
        ui.horizontal(|ui| {
            ui.set_max_width(width);
            ui.label(RichText::new("Instruments").strong().size(20.0).color(INK));
            ui.add_space(8.0);
            ui.add(
                egui::Label::new(
                    RichText::new(format!("{} on the list", self.library.shortlist_count()))
                        .size(13.0)
                        .color(MUTED),
                )
                .truncate(),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
        ui.add_space(2.0);
        ui.add(
            egui::Label::new("Tick a sound to put it on the list you pick from for a track.").wrap(),
        );
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.set_max_width(width);
            let search_w = (width - 230.0).clamp(120.0, 280.0);
            ui.add(
                egui::TextEdit::singleline(&mut self.library.filter)
                    .desired_width(search_w)
                    .hint_text("Search sounds"),
            );
            ui.add_space(8.0);
            let by_pack = self.library.by_pack;
            if ui.selectable_label(!by_pack, "By instrument").clicked() {
                self.library.by_pack = false;
            }
            if ui.selectable_label(by_pack, "By pack").clicked() {
                self.library.by_pack = true;
            }
        });
        if !self.library.by_pack {
            self.pack_chips(ui);
        }
        ui.add_space(8.0);
        let filter = self.library.filter.to_ascii_lowercase();
        let cards = browser_cards(&self.library, &filter);
        let body_h = ui.available_height().max(80.0);
        let side_w = 168.0_f32.min(width * 0.34);
        let main_w = (width - side_w - 10.0).max(120.0);
        ui.horizontal_top(|ui| {
            ui.set_max_width(width);
            ui.allocate_ui_with_layout(
                Vec2::new(side_w, body_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_max_width(side_w);
                    ui.set_max_height(body_h);
                    ui.shrink_clip_rect(ui.max_rect());
                    self.browser_sidebar(ui, &cards);
                },
            );
            ui.add_space(10.0);
            ui.allocate_ui_with_layout(
                Vec2::new(main_w, body_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_max_width(main_w);
                    ui.set_max_height(body_h);
                    ui.shrink_clip_rect(ui.max_rect());
                    self.browser_main(ui, &cards, body_h, main_w);
                },
            );
        });
        close
    }

    fn pack_chips(&mut self, ui: &mut egui::Ui) {
        let pending: Vec<_> = self
            .library
            .packs
            .iter()
            .enumerate()
            .filter(|(_, pack)| !matches!(pack.status, PackStatus::Ready))
            .map(|(index, pack)| (index, pack.id, pack.name, pack_face(pack)))
            .collect();
        if pending.is_empty() {
            return;
        }
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.set_max_width(ui.available_width());
            ui.label(RichText::new("Add a pack").color(MUTED).size(12.0));
            for (index, id, name, face) in pending {
                match face {
                    PackFace::Missing => {
                        let busy = self.library.downloading();
                        if ui
                            .add_enabled(!busy, egui::Button::new(format!("Download {name}")))
                            .clicked()
                        {
                            self.library.begin_download(id);
                            self.library.by_pack = true;
                            self.library.pack_focus = (index + 2) as u8;
                        }
                    }
                    PackFace::Reading => {
                        ui.label(format!("Reading {name}…"));
                    }
                    PackFace::Progress { got, total } => {
                        let text = if total > 0 {
                            format!("{name}  {} / {}", megabytes(got), megabytes(total))
                        } else {
                            format!("{name}  {}", megabytes(got))
                        };
                        ui.label(text);
                    }
                    PackFace::Failed(_) => {
                        if ui.button(format!("Try {name} again")).clicked() {
                            self.library.begin_download(id);
                        }
                    }
                    PackFace::Ready => {}
                }
            }
        });
    }

    fn browser_sidebar(&mut self, ui: &mut egui::Ui, cards: &[BrowserCard]) {
        ui.set_max_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 1.0;
        let by_pack = self.library.by_pack;
        ui.label(
            RichText::new(if by_pack { "LIBRARY" } else { "CATEGORY" })
                .size(11.0)
                .strong()
                .color(MUTED),
        );
        ui.add_space(4.0);
        if by_pack {
            if sidebar_row(ui, "All sounds", &cards.len().to_string(), self.library.pack_focus == 0, false)
                .clicked()
            {
                self.library.pack_focus = 0;
            }
            let builtins = cards
                .iter()
                .filter(|card| matches!(card.kind, BrowserKind::Builtin(_)))
                .count();
            if sidebar_row(
                ui,
                "Built in",
                &builtins.to_string(),
                self.library.pack_focus == 1,
                builtins == 0,
            )
            .clicked()
            {
                self.library.pack_focus = 1;
            }
            ui.add_space(8.0);
            let pack_count = self.library.packs.len();
            for index in 0..pack_count {
                let id = self.library.packs[index].id;
                let face = pack_face(&self.library.packs[index]);
                let ready_count = cards.iter().filter(|card| card_pack(card) == Some(id)).count();
                let right = match &face {
                    PackFace::Ready => ready_count.to_string(),
                    PackFace::Missing => "Get".to_string(),
                    PackFace::Reading => "…".to_string(),
                    PackFace::Progress { got, total } if *total > 0 => {
                        format!("{}%", (*got * 100 / *total).min(99))
                    }
                    PackFace::Progress { .. } => "…".to_string(),
                    PackFace::Failed(_) => "!".to_string(),
                };
                let selected = self.library.pack_focus == (index + 2) as u8;
                if sidebar_row(ui, pack_name(id), &right, selected, false).clicked() {
                    self.library.pack_focus = (index + 2) as u8;
                }
            }
        } else {
            if sidebar_row(
                ui,
                "All instruments",
                &cards.len().to_string(),
                self.library.family.is_none(),
                false,
            )
            .clicked()
            {
                self.library.family = None;
            }
            for family in Family::ALL {
                let count = cards.iter().filter(|card| card.family == family).count();
                if sidebar_row(
                    ui,
                    family.name(),
                    &count.to_string(),
                    self.library.family == Some(family),
                    count == 0,
                )
                .clicked()
                {
                    self.library.family = Some(family);
                }
            }
        }
    }

    fn browser_main(&mut self, ui: &mut egui::Ui, cards: &[BrowserCard], body_h: f32, main_w: f32) {
        ui.set_max_width(main_w);
        ui.shrink_clip_rect(ui.max_rect());
        if let Some(hero) = self.pack_hero_index() {
            self.pack_hero(ui, hero);
            return;
        }
        let shown = shown_cards(&self.library, cards);
        let heading = browser_heading(&self.library);
        let (bar, _) = ui.allocate_exact_size(Vec2::new(main_w, 30.0), Sense::hover());
        let mut bar_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(bar)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        bar_ui.shrink_clip_rect(bar);
        bar_ui.add(
            egui::Label::new(RichText::new(heading).strong().size(16.0).color(INK)).truncate(),
        );
        bar_ui.add(
            egui::Label::new(
                RichText::new(format!("{} sounds", shown.len()))
                    .size(12.0)
                    .color(MUTED),
            )
            .truncate(),
        );
        if !shown.is_empty() {
            let mut tick_these = false;
            let mut clear_these = false;
            bar_ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                clear_these = ui.button("Clear these").clicked();
                tick_these = ui.button("Tick these").clicked();
            });
            if tick_these || clear_these {
                self.apply_shown(&shown, tick_these);
            }
        }
        ui.add_space(6.0);
        if shown.is_empty() {
            ui.add_space(28.0);
            ui.add(egui::Label::new("Nothing in this list yet.").wrap());
            if self
                .library
                .packs
                .iter()
                .any(|pack| !matches!(pack.status, PackStatus::Ready))
            {
                ui.add(egui::Label::new(
                    "Download a pack and its sounds will show up in these categories.",
                )
                .wrap());
            }
            return;
        }
        let sample_rate = self.engine.sample_rate();
        let grid_h = ui.available_height().min(body_h).max(40.0);
        let grid_w = main_w;
        let (grid_rect, _) = ui.allocate_exact_size(Vec2::new(grid_w, grid_h), Sense::hover());
        let mut grid_ui = ui.new_child(egui::UiBuilder::new().max_rect(grid_rect));
        grid_ui.shrink_clip_rect(grid_rect);
        let gap = 8.0;
        let cols = if grid_w >= 520.0 {
            3
        } else if grid_w >= 280.0 {
            2
        } else {
            1
        };
        let col_w = (grid_w - gap * (cols as f32 - 1.0).max(0.0)) / cols as f32;
        egui::ScrollArea::vertical()
            .id_salt("sound-grid-rows")
            .max_height(grid_h)
            .max_width(grid_w)
            .auto_shrink([false, false])
            .show(&mut grid_ui, |ui| {
                ui.shrink_clip_rect(grid_rect);
                ui.set_max_width(grid_w);
                ui.spacing_mut().item_spacing.y = gap;
                for row in shown.chunks(cols) {
                    let (row_rect, _) =
                        ui.allocate_exact_size(Vec2::new(grid_w, 56.0), Sense::hover());
                    for (index, card) in row.iter().enumerate() {
                        let card_rect = Rect::from_min_size(
                            Pos2::new(
                                row_rect.left() + index as f32 * (col_w + gap),
                                row_rect.top(),
                            ),
                            Vec2::new(col_w, 56.0),
                        );
                        let on = card_ticked(&self.library, card);
                        let (tick, listen) = sound_card_at(ui, card_rect, card, on);
                        if let Some(on) = tick {
                            self.set_card(card, on);
                        }
                        if listen {
                            self.listen_card(card, sample_rate);
                        }
                    }
                }
            });
    }

    fn pack_hero_index(&self) -> Option<usize> {
        if !self.library.by_pack || self.library.pack_focus < 2 {
            return None;
        }
        let index = self.library.pack_focus as usize - 2;
        let pack = self.library.packs.get(index)?;
        if matches!(pack.status, PackStatus::Ready) {
            None
        } else {
            Some(index)
        }
    }

    fn pack_hero(&mut self, ui: &mut egui::Ui, index: usize) {
        let name = self.library.packs[index].name;
        let detail = self.library.packs[index].detail;
        let id = self.library.packs[index].id;
        let face = pack_face(&self.library.packs[index]);
        ui.add_space(24.0);
        let width = ui.available_width().min(480.0);
        Frame::NONE
            .fill(Color32::WHITE)
            .stroke(Stroke::new(1.0, PAPER_DARK))
            .corner_radius(10.0)
            .inner_margin(Margin::same(18))
            .show(ui, |ui| {
                ui.set_max_width(width);
                ui.add(
                    egui::Label::new(RichText::new(name).strong().size(22.0).color(INK)).wrap(),
                );
                ui.add_space(4.0);
                ui.add(egui::Label::new(detail).wrap());
                ui.add_space(8.0);
                ui.add(egui::Label::new("Once this is on the computer, its sounds show up under Piano, Guitar, Drums, and the other categories.").wrap());
                ui.add_space(12.0);
                match face {
                    PackFace::Failed(message) => {
                        ui.label(RichText::new(message).color(REC));
                        ui.add_space(8.0);
                        let busy = self.library.downloading();
                        if ui.add_enabled(!busy, egui::Button::new("Try again")).clicked() {
                            self.library.begin_download(id);
                        }
                    }
                    PackFace::Missing => {
                        let busy = self.library.downloading();
                        if ui.add_enabled(!busy, egui::Button::new("Download")).clicked() {
                            self.library.begin_download(id);
                        }
                    }
                    PackFace::Reading => {
                        ui.label("Reading the pack…");
                    }
                    PackFace::Progress { got, total } => {
                        if total > 0 {
                            ui.add(
                                egui::ProgressBar::new(got as f32 / total as f32).text(format!(
                                    "{} of {}",
                                    megabytes(got),
                                    megabytes(total)
                                )),
                            );
                        } else {
                            ui.label(format!("Downloaded {}", megabytes(got)));
                        }
                    }
                    PackFace::Ready => {}
                }
            });
    }

    fn apply_shown(&mut self, shown: &[&BrowserCard], on: bool) {
        let mut builtins = Vec::new();
        let mut patches = Vec::new();
        for card in shown {
            match card.kind {
                BrowserKind::Builtin(instrument) => builtins.push(instrument.index()),
                BrowserKind::Preset {
                    pack,
                    bank,
                    preset,
                } => patches.push(SoundPatch {
                    pack: pack.to_string(),
                    bank,
                    preset,
                    name: card.title.clone(),
                }),
            }
        }
        self.library.set_visible(on, &builtins, &patches);
    }

    fn set_card(&mut self, card: &BrowserCard, on: bool) {
        match card.kind {
            BrowserKind::Builtin(instrument) => {
                self.library.set_builtin(instrument.index(), on);
            }
            BrowserKind::Preset {
                pack,
                bank,
                preset,
            } => self.library.set_patch(
                SoundPatch {
                    pack: pack.to_string(),
                    bank,
                    preset,
                    name: card.title.clone(),
                },
                on,
            ),
        }
    }

    fn listen_card(&self, card: &BrowserCard, sample_rate: f32) {
        match card.kind {
            BrowserKind::Builtin(instrument) => {
                self.library.listen_builtin(instrument, sample_rate);
            }
            BrowserKind::Preset {
                pack,
                bank,
                preset,
            } => self.library.listen_preset(
                pack,
                &ListedPreset {
                    name: card.title.clone(),
                    bank,
                    preset,
                },
                sample_rate,
            ),
        }
    }
}

fn effect_slider(
    ui: &mut egui::Ui,
    heading: &str,
    value: &mut f32,
    label: &str,
    reset_to: f32,
) -> bool {
    if !heading.is_empty() {
        ui.label(RichText::new(heading).strong().color(INK));
    }
    let mut changed = false;
    ui.horizontal(|ui| {
        changed |= ui
            .add(egui::Slider::new(value, 0.0..=1.0).text(label))
            .changed();
        if ui.button("Reset").clicked() {
            *value = reset_to;
            changed = true;
        }
    });
    changed
}

impl eframe::App for Studio {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.midi.refresh();
        let previews = self.library.poll(&self.song);
        for preview in previews {
            self.engine.send(Command::Preview(preview));
        }
        self.poll_recorded();
        self.shortcuts(ui.ctx());
        self.follow_playhead_section();
        self.menu_bar(ui);
        self.transport(ui);
        self.status(ui);
        self.keyboard(ui);
        self.sections_panel(ui);
        egui::CentralPanel::default().show(ui, |ui| {
            self.arrangement(ui);
            if self.expanded.is_some() {
                ui.add_space(6.0);
                self.editor_bar(ui);
                ui.add_space(2.0);
                self.piano_roll(ui);
            }
        });
        self.flush();
        self.settings_modal(ui.ctx());
        self.fx_modal(ui.ctx());
        self.instruments_modal(ui.ctx());
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(16));
    }
}

#[derive(Clone)]
enum SoundChoice {
    Builtin(Instrument),
    Patch(SoundPatch),
}

fn choice_label(choice: &SoundChoice) -> String {
    match choice {
        SoundChoice::Builtin(instrument) => instrument.name().to_string(),
        SoundChoice::Patch(patch) => format!("{}  ·  {}", patch.name, pack_name(&patch.pack)),
    }
}

fn choice_selected(track: &Track, choice: &SoundChoice) -> bool {
    match choice {
        SoundChoice::Builtin(instrument) => {
            track.patch.is_none() && track.instrument == *instrument
        }
        SoundChoice::Patch(patch) => track
            .patch
            .as_ref()
            .map(|have| {
                have.pack == patch.pack && have.bank == patch.bank && have.preset == patch.preset
            })
            .unwrap_or(false),
    }
}

fn name_matches(filter: &str, name: &str) -> bool {
    filter.is_empty() || name.to_ascii_lowercase().contains(filter)
}

struct BrowserCard {
    family: Family,
    title: String,
    subtitle: &'static str,
    order: i32,
    kind: BrowserKind,
}

enum BrowserKind {
    Builtin(Instrument),
    Preset {
        pack: &'static str,
        bank: i32,
        preset: i32,
    },
}

enum PackFace {
    Ready,
    Missing,
    Reading,
    Progress { got: u64, total: u64 },
    Failed(String),
}

fn browser_cards(library: &Library, filter: &str) -> Vec<BrowserCard> {
    let mut cards = Vec::new();
    for instrument in Instrument::ALL {
        if !name_matches(filter, instrument.name()) {
            continue;
        }
        cards.push(BrowserCard {
            family: Family::from_builtin(instrument),
            title: instrument.name().to_string(),
            subtitle: "Built in",
            order: -1,
            kind: BrowserKind::Builtin(instrument),
        });
    }
    for pack in &library.packs {
        if !matches!(pack.status, PackStatus::Ready) {
            continue;
        }
        for item in &pack.presets {
            if !name_matches(filter, &item.name) {
                continue;
            }
            cards.push(BrowserCard {
                family: Family::from_preset(item.bank, item.preset),
                title: item.name.clone(),
                subtitle: pack_name(pack.id),
                order: item.preset,
                kind: BrowserKind::Preset {
                    pack: pack.id,
                    bank: item.bank,
                    preset: item.preset,
                },
            });
        }
    }
    cards.sort_by(|a, b| {
        (a.family as u8, a.order, a.title.to_ascii_lowercase()).cmp(&(
            b.family as u8,
            b.order,
            b.title.to_ascii_lowercase(),
        ))
    });
    cards
}

fn shown_cards<'a>(library: &Library, cards: &'a [BrowserCard]) -> Vec<&'a BrowserCard> {
    cards
        .iter()
        .filter(|card| card_visible(library, card))
        .collect()
}

fn card_visible(library: &Library, card: &BrowserCard) -> bool {
    if library.by_pack {
        return match library.pack_focus {
            0 => true,
            1 => matches!(card.kind, BrowserKind::Builtin(_)),
            focus => {
                card_pack(card)
                    == library
                        .packs
                        .get(focus as usize - 2)
                        .map(|pack| pack.id)
            }
        };
    }
    match library.family {
        Some(family) => card.family == family,
        None => true,
    }
}

fn card_pack(card: &BrowserCard) -> Option<&'static str> {
    match card.kind {
        BrowserKind::Preset { pack, .. } => Some(pack),
        BrowserKind::Builtin(_) => None,
    }
}

fn card_ticked(library: &Library, card: &BrowserCard) -> bool {
    match card.kind {
        BrowserKind::Builtin(instrument) => library.builtin_on(instrument.index()),
        BrowserKind::Preset {
            pack,
            bank,
            preset,
        } => library.patch_on(pack, bank, preset),
    }
}

fn browser_heading(library: &Library) -> String {
    if library.by_pack {
        return match library.pack_focus {
            0 => "All sounds".to_string(),
            1 => "Built in".to_string(),
            focus => library
                .packs
                .get(focus as usize - 2)
                .map(|pack| pack.name.to_string())
                .unwrap_or_else(|| "Sounds".to_string()),
        };
    }
    library
        .family
        .map(|family| family.name().to_string())
        .unwrap_or_else(|| "All instruments".to_string())
}

fn pack_face(pack: &Pack) -> PackFace {
    match &pack.status {
        PackStatus::Ready => PackFace::Ready,
        PackStatus::Missing => PackFace::Missing,
        PackStatus::Cached | PackStatus::Loading => PackFace::Reading,
        PackStatus::Downloading { got, total } => PackFace::Progress {
            got: got.load(std::sync::atomic::Ordering::Relaxed),
            total: total.load(std::sync::atomic::Ordering::Relaxed),
        },
        PackStatus::Error(message) => PackFace::Failed(message.clone()),
    }
}

fn sidebar_row(
    ui: &mut egui::Ui,
    label: &str,
    right: &str,
    selected: bool,
    dim: bool,
) -> egui::Response {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 26.0), Sense::click());
    let fill = if selected {
        ACCENT
    } else if response.hovered() {
        PAPER_DARK
    } else {
        Color32::TRANSPARENT
    };
    if fill != Color32::TRANSPARENT {
        ui.painter().rect_filled(rect, 6.0, fill);
    }
    let text = if selected {
        Color32::WHITE
    } else if dim {
        MUTED
    } else {
        INK
    };
    let name_w = (rect.width() - 46.0).max(8.0);
    clip_line(
        ui.painter(),
        Pos2::new(rect.left() + 10.0, rect.center().y - 7.0),
        name_w,
        label,
        FontId::proportional(13.5),
        text,
    );
    if !right.is_empty() {
        ui.painter().text(
            Pos2::new(rect.right() - 8.0, rect.center().y),
            Align2::RIGHT_CENTER,
            right,
            FontId::proportional(11.0),
            if selected { Color32::WHITE } else { MUTED },
        );
    }
    response
}

fn clip_line(
    painter: &egui::Painter,
    pos: Pos2,
    width: f32,
    text: &str,
    font: FontId,
    color: Color32,
) {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = width.max(0.0);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job.append(
        text,
        0.0,
        egui::TextFormat {
            font_id: font,
            color,
            ..Default::default()
        },
    );
    let galley = painter.layout_job(job);
    painter.galley(pos, galley, color);
}

fn sound_card_at(
    ui: &mut egui::Ui,
    rect: Rect,
    card: &BrowserCard,
    on: bool,
) -> (Option<bool>, bool) {
    let mut tick = on;
    let fill = if on {
        Color32::from_rgb(226, 240, 234)
    } else {
        Color32::WHITE
    };
    let stroke = if on {
        Stroke::new(1.5, ACCENT)
    } else {
        Stroke::new(1.0, PAPER_DARK)
    };
    let mut painter = ui.painter().clone();
    painter.shrink_clip_rect(rect);
    painter.rect(rect, 8.0, fill, stroke, egui::StrokeKind::Inside);
    let check_rect = Rect::from_center_size(
        Pos2::new(rect.left() + 16.0, rect.center().y),
        Vec2::new(18.0, 18.0),
    );
    let listen_rect = Rect::from_min_size(
        Pos2::new(rect.right() - 66.0, rect.center().y - 11.0),
        Vec2::new(56.0, 22.0),
    );
    let text_left = rect.left() + 30.0;
    let text_w = (listen_rect.left() - 6.0 - text_left).max(8.0);
    clip_line(
        &painter,
        Pos2::new(text_left, rect.top() + 8.0),
        text_w,
        &card.title,
        FontId::proportional(13.5),
        INK,
    );
    clip_line(
        &painter,
        Pos2::new(text_left, rect.top() + 28.0),
        text_w,
        card.subtitle,
        FontId::proportional(11.0),
        MUTED,
    );
    let changed = ui
        .place(check_rect, egui::Checkbox::without_text(&mut tick))
        .changed();
    let listen = ui
        .place(
            listen_rect,
            egui::Button::new(RichText::new("Listen").size(12.0)),
        )
        .clicked();
    (changed.then_some(tick), listen)
}


fn note_area(rect: Rect) -> Rect {
    Rect::from_min_max(
        Pos2::new(rect.left() + KEY_W, rect.top() + RULER_H),
        rect.max,
    )
}

fn midi_summary(ports: &[String], enabled: impl Fn(&str) -> bool) -> String {
    let on = ports.iter().filter(|name| enabled(name)).count();
    match on {
        0 => "None".to_string(),
        1 => ports
            .iter()
            .find(|name| enabled(name))
            .cloned()
            .unwrap_or_else(|| "1 keyboard".to_string()),
        n if n == ports.len() => "All keyboards".to_string(),
        n => format!("{n} keyboards"),
    }
}

fn paint_gear(painter: &egui::Painter, rect: Rect, color: Color32, hole: Color32) {
    let center = rect.center();
    let radius = rect.width().min(rect.height()) * 0.5;
    let teeth = 6;
    let step = std::f32::consts::TAU / teeth as f32;
    for index in 0..teeth {
        let mid = index as f32 * step - std::f32::consts::FRAC_PI_2;
        let root = step * 0.30;
        let tip = step * 0.16;
        let point = |angle: f32, scale: f32| center + Vec2::angled(angle) * (radius * scale);
        painter.add(egui::Shape::convex_polygon(
            vec![
                point(mid - root, 0.56),
                point(mid - tip, 1.0),
                point(mid + tip, 1.0),
                point(mid + root, 0.56),
            ],
            color,
            Stroke::NONE,
        ));
    }
    painter.circle_filled(center, radius * 0.70, color);
    painter.circle_filled(center, radius * 0.28, hole);
}

fn paint_note_symbol(painter: &egui::Painter, center: Pos2, color: Color32, scale: f32) {
    let stroke = Stroke::new(1.7 * scale, color);
    let p = |x: f32, y: f32| center + Vec2::new(x, y) * scale;
    painter.circle_filled(p(-2.0, 3.5), 2.6 * scale, color);
    painter.line_segment([p(0.6, 3.2), p(0.6, -6.0)], stroke);
    painter.line_segment([p(0.6, -6.0), p(5.5, -3.2)], stroke);
}

fn paint_track_icon(painter: &egui::Painter, rect: Rect, icon: u8, color: Color32) {
    let stroke = Stroke::new(1.6, color);
    let center = rect.center();
    match icon % ICON_COUNT {
        0 => {
            painter.circle_filled(center + Vec2::new(-2.0, 3.5), 2.6, color);
            painter.line_segment(
                [
                    center + Vec2::new(0.6, 3.2),
                    center + Vec2::new(0.6, -6.0),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    center + Vec2::new(0.6, -6.0),
                    center + Vec2::new(5.5, -3.2),
                ],
                stroke,
            );
        }
        1 => {
            painter.circle_filled(center + Vec2::new(-4.0, 4.0), 2.2, color);
            painter.circle_filled(center + Vec2::new(1.5, 4.0), 2.2, color);
            painter.line_segment(
                [center + Vec2::new(-1.8, 4.0), center + Vec2::new(-1.8, -6.0)],
                stroke,
            );
            painter.line_segment(
                [center + Vec2::new(3.6, 4.0), center + Vec2::new(3.6, -6.0)],
                stroke,
            );
            painter.line_segment(
                [center + Vec2::new(-1.8, -6.0), center + Vec2::new(3.6, -6.0)],
                stroke,
            );
        }
        2 => {
            let left = rect.left();
            let top = rect.top();
            let white_w = rect.width() / 3.0;
            for index in 0..3 {
                let key = Rect::from_min_size(
                    Pos2::new(left + index as f32 * white_w, top),
                    Vec2::new(white_w - 1.0, rect.height()),
                );
                painter.rect_stroke(key, 1, Stroke::new(1.2, color), egui::StrokeKind::Inside);
            }
            for index in 0..2 {
                let black = Rect::from_min_size(
                    Pos2::new(left + (index as f32 + 0.65) * white_w, top),
                    Vec2::new(white_w * 0.55, rect.height() * 0.55),
                );
                painter.rect_filled(black, 1, color);
            }
        }
        3 => {
            painter.circle_stroke(center + Vec2::new(-1.0, 2.0), 4.2, stroke);
            painter.line_segment(
                [
                    center + Vec2::new(2.0, -1.0),
                    center + Vec2::new(6.5, -6.0),
                ],
                stroke,
            );
        }
        4 => {
            painter.circle_stroke(center + Vec2::new(0.0, 2.0), 5.0, stroke);
            painter.line_segment(
                [
                    center + Vec2::new(-6.0, -2.0),
                    center + Vec2::new(2.0, -6.5),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    center + Vec2::new(-2.0, -1.0),
                    center + Vec2::new(6.0, -6.0),
                ],
                stroke,
            );
        }
        5 => {
            let top = center + Vec2::new(0.0, -6.0);
            let left = center + Vec2::new(-5.0, 4.0);
            let right = center + Vec2::new(5.0, 4.0);
            painter.line_segment([top, left], stroke);
            painter.line_segment([left, right], stroke);
            painter.line_segment([right, top], stroke);
            painter.circle_filled(center + Vec2::new(0.0, 5.5), 1.6, color);
        }
        6 => {
            painter.add(egui::Shape::convex_polygon(
                vec![
                    center + Vec2::new(0.0, -6.5),
                    center + Vec2::new(1.8, -2.0),
                    center + Vec2::new(6.4, -1.6),
                    center + Vec2::new(2.8, 1.6),
                    center + Vec2::new(4.0, 6.2),
                    center,
                    center + Vec2::new(-4.0, 6.2),
                    center + Vec2::new(-2.8, 1.6),
                    center + Vec2::new(-6.4, -1.6),
                    center + Vec2::new(-1.8, -2.0),
                ],
                color,
                Stroke::NONE,
            ));
        }
        7 => {
            painter.circle_filled(center + Vec2::new(-2.4, -1.5), 2.8, color);
            painter.circle_filled(center + Vec2::new(2.4, -1.5), 2.8, color);
            painter.add(egui::Shape::convex_polygon(
                vec![
                    center + Vec2::new(-5.2, -0.4),
                    center + Vec2::new(5.2, -0.4),
                    center + Vec2::new(0.0, 6.0),
                ],
                color,
                Stroke::NONE,
            ));
        }
        8 => {
            painter.circle_filled(center, 3.2, color);
            for index in 0..8 {
                let angle = index as f32 / 8.0 * std::f32::consts::TAU;
                let dir = Vec2::new(angle.cos(), angle.sin());
                painter.line_segment([center + dir * 4.4, center + dir * 6.4], stroke);
            }
        }
        9 => {
            painter.add(egui::Shape::convex_polygon(
                vec![
                    center + Vec2::new(1.5, -6.5),
                    center + Vec2::new(-4.5, 1.0),
                    center + Vec2::new(-0.6, 1.0),
                    center + Vec2::new(-1.5, 6.5),
                    center + Vec2::new(4.5, -1.2),
                    center + Vec2::new(0.8, -1.2),
                ],
                color,
                Stroke::NONE,
            ));
        }
        10 => {
            painter.add(egui::Shape::convex_polygon(
                vec![
                    center + Vec2::new(0.0, -6.0),
                    center + Vec2::new(5.0, 0.0),
                    center + Vec2::new(0.0, 6.0),
                    center + Vec2::new(-5.0, 0.0),
                ],
                color,
                Stroke::NONE,
            ));
        }
        _ => {
            painter.circle_filled(center, 5.0, color);
        }
    }
}

fn fixed_cell<R>(
    ui: &mut egui::Ui,
    size: Vec2,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.set_clip_rect(rect);
    add(&mut child)
}

fn footer_button(ui: &mut egui::Ui, text: &str, fill: Color32) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(text).color(Color32::WHITE).size(14.0))
            .fill(fill)
            .min_size(Vec2::new(64.0, 28.0)),
    )
}

fn ink_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.scope(|ui| {
        ui.style_mut().visuals.override_text_color = Some(INK);
        ui.button(text)
    })
    .inner
}

fn cream_button(ui: &mut egui::Ui, text: &str, fill: Color32) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(text).color(Color32::WHITE).size(15.0))
            .fill(fill)
            .min_size(Vec2::new(64.0, 32.0)),
    )
}

fn menu_bar_style(style: &mut egui::Style) {
    style.spacing.button_padding = egui::vec2(8.0, 2.0);
    style.visuals.override_text_color = Some(CREAM);
    let hover = Color32::from_rgb(58, 76, 84);
    let cream = Stroke::new(1.0, CREAM);
    let widgets = &mut style.visuals.widgets;
    for state in [
        &mut widgets.inactive,
        &mut widgets.hovered,
        &mut widgets.active,
        &mut widgets.open,
    ] {
        state.bg_stroke = Stroke::NONE;
        state.fg_stroke = cream;
    }
    widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    widgets.inactive.bg_fill = Color32::TRANSPARENT;
    widgets.hovered.weak_bg_fill = hover;
    widgets.hovered.bg_fill = hover;
    widgets.active.weak_bg_fill = hover;
    widgets.active.bg_fill = hover;
    widgets.open.weak_bg_fill = hover;
    widgets.open.bg_fill = hover;
}

fn menu_list_style(ui: &mut egui::Ui) {
    ui.set_min_width(180.0);
    ui.style_mut().visuals.override_text_color = Some(INK);
    let ink = Stroke::new(1.0, INK);
    let widgets = &mut ui.style_mut().visuals.widgets;
    for state in [
        &mut widgets.inactive,
        &mut widgets.hovered,
        &mut widgets.active,
        &mut widgets.open,
    ] {
        state.bg_stroke = Stroke::NONE;
        state.fg_stroke = ink;
    }
    widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    widgets.inactive.bg_fill = Color32::TRANSPARENT;
    widgets.hovered.weak_bg_fill = PAPER_DARK;
    widgets.hovered.bg_fill = PAPER_DARK;
    widgets.active.weak_bg_fill = PAPER_DARK;
    widgets.active.bg_fill = PAPER_DARK;
    widgets.open.weak_bg_fill = PAPER_DARK;
    widgets.open.bg_fill = PAPER_DARK;
}

fn remap_slot(current: usize, from: usize, dest: usize) -> usize {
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

fn paint_grip(painter: &egui::Painter, rect: Rect) {
    let color = Color32::from_rgb(150, 142, 128);
    let center = rect.center();
    for row in -1..=1 {
        for col in [-1.0_f32, 1.0] {
            painter.circle_filled(
                Pos2::new(center.x + col * 3.0, center.y + row as f32 * 4.5),
                1.5,
                color,
            );
        }
    }
}

fn blend(color: Color32, toward: Color32, amount: f32) -> Color32 {
    let mix = |from: u8, to: u8| -> u8 {
        (from as f32 + (to as f32 - from as f32) * amount).round() as u8
    };
    Color32::from_rgb(
        mix(color.r(), toward.r()),
        mix(color.g(), toward.g()),
        mix(color.b(), toward.b()),
    )
}

fn tint(color: Color32, toward_white: f32) -> Color32 {
    let mix = |channel: u8| -> u8 {
        (channel as f32 + (255.0 - channel as f32) * toward_white).round() as u8
    };
    Color32::from_rgb(mix(color.r()), mix(color.g()), mix(color.b()))
}

fn slug(title: &str) -> String {
    let cleaned: String = title
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
        .collect();
    let trimmed = cleaned.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "song".to_string()
    } else {
        trimmed
    }
}
