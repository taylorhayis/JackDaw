//! Small built-in instruments. No samples, so the app stays tiny and offline.
//!
//! Melodic sounds are oscillators plus envelopes. Drums are synthesized kicks,
//! snares, hats, toms and cymbals, triggered by a few fixed MIDI note numbers.

use crate::song::{Instrument, TrackFx};

const TAU: f32 = std::f32::consts::TAU;
const MAX_VOICES: usize = 48;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    Live,
    Seq,
    /// A drum that should ring out after its sequencer note ends.
    OneShot,
}

#[derive(Clone, Debug)]
pub struct Voice {
    pub active: bool,
    pub releasing: bool,
    pub owner: Owner,
    pub id: u64,
    pub track: usize,
    pub pitch: u8,
    pub instrument: Instrument,
    pub velocity: f32,
    pub t: f32,
    pub release_t: f32,
    pub phase: [f32; 4],
    pub inc: [f32; 4],
    pub filter: f32,
    pub noise: u32,
    pub off_beat: f64,
    pub lit: bool,
    pub amp: f32,
}

impl Voice {
    pub fn silent() -> Self {
        Self {
            active: false,
            releasing: false,
            owner: Owner::Live,
            id: 0,
            track: 0,
            pitch: 0,
            instrument: Instrument::Piano,
            velocity: 0.0,
            t: 0.0,
            release_t: 0.0,
            phase: [0.0; 4],
            inc: [0.0; 4],
            filter: 0.0,
            noise: 0xA5A5_1234,
            off_beat: 0.0,
            lit: false,
            amp: 0.0,
        }
    }

    pub fn trigger(
        instrument: Instrument,
        pitch: u8,
        velocity: u8,
        sr: f32,
        track: usize,
        id: u64,
        owner: Owner,
        off_beat: f64,
    ) -> Self {
        let mut voice = Self::silent();
        voice.active = true;
        voice.owner = owner;
        voice.id = id;
        voice.track = track;
        voice.pitch = pitch;
        voice.instrument = instrument;
        voice.velocity = (velocity as f32 / 127.0).clamp(0.05, 1.0).powf(0.85);
        voice.off_beat = off_beat;
        voice.lit = true;
        voice.noise = 0x1234_5678 ^ ((pitch as u32) << 16) ^ id as u32;
        let freq = midi_freq(pitch);
        voice.inc[0] = freq / sr;
        voice.inc[1] = freq * 2.0 / sr;
        voice.inc[2] = freq * 3.0 / sr;
        voice.inc[3] = freq * 0.5 / sr;
        if instrument == Instrument::Lead {
            voice.inc[1] = freq * 2f32.powf(8.0 / 1200.0) / sr;
        }
        if instrument == Instrument::Pad {
            voice.inc[1] = freq * 2f32.powf(12.0 / 1200.0) / sr;
            voice.inc[2] = freq * 2f32.powf(-10.0 / 1200.0) / sr;
        }
        voice
    }

    pub fn release(&mut self) {
        if !self.releasing {
            self.releasing = true;
            self.release_t = 0.0;
        }
    }

    pub fn sample(&mut self, sr: f32) -> f32 {
        if !self.active {
            return 0.0;
        }
        let dt = 1.0 / sr;
        self.t += dt;
        if self.releasing {
            self.release_t += dt;
        }
        let (sample, finished) = match self.instrument {
            Instrument::Piano => self.piano(),
            Instrument::ElectricPiano => self.electric_piano(),
            Instrument::Organ => self.organ(),
            Instrument::Marimba => self.marimba(),
            Instrument::Bell => self.bell(),
            Instrument::Flute => self.flute(),
            Instrument::Bass => self.bass(sr),
            Instrument::Lead => self.lead(sr),
            Instrument::Pad => self.pad(sr),
            Instrument::Drums => self.drum(sr),
        };
        self.amp = sample.abs();
        // A stuck note is cut off eventually. A key that is still held is not.
        if finished || self.t > 120.0 {
            self.active = false;
            return 0.0;
        }
        sample * self.velocity
    }

    /// Attack, then a fall toward `sustain`, which is held until the key lifts.
    fn held_env(&self, attack: f32, decay: f32, sustain: f32) -> f32 {
        let sustain = sustain.clamp(0.0, 1.0);
        if self.t < attack {
            return (self.t / attack.max(0.001)).min(1.0);
        }
        let fall = (-(self.t - attack) / decay.max(0.01)).exp();
        sustain + (1.0 - sustain) * fall
    }

    fn advance(&mut self, index: usize) -> f32 {
        let phase = self.phase[index];
        self.phase[index] = (phase + self.inc[index]).fract();
        phase
    }

    fn release_amp(&self, seconds: f32) -> f32 {
        if self.releasing {
            (-self.release_t / seconds.max(0.005)).exp()
        } else {
            1.0
        }
    }

    fn piano(&mut self) -> (f32, bool) {
        let env = self.held_env(0.005, 0.85, 0.62);
        let p0 = self.advance(0);
        let p1 = self.advance(1);
        let p2 = self.advance(2);
        // The hammer partials fall away, and the fundamental stays while the key is down.
        let tone = sine(p0) * 0.82
            + sine(p1 * 1.003) * 0.24 * (0.4 + 0.6 * (-self.t / 0.7).exp())
            + sine(p2 * 1.006) * 0.1 * (-self.t / 0.28).exp();
        let click = noise(&mut self.noise) * (-self.t * 90.0).exp() * 0.35;
        let amp = env * self.release_amp(0.2);
        let done = self.releasing && self.release_amp(0.2) < 0.001;
        (soft((tone + click) * amp), done)
    }

    fn electric_piano(&mut self) -> (f32, bool) {
        let env = self.held_env(0.006, 0.45, 0.5);
        let p0 = self.advance(0);
        let p1 = self.advance(1);
        let bark = noise(&mut self.noise) * (-self.t * 60.0).exp();
        let trem = 1.0 + 0.04 * (self.t * 6.0).sin();
        let tone = sine(p0) * 0.8 + sine(p1) * 0.3 * (0.35 + 0.65 * (-self.t / 0.4).exp()) + bark * 0.2;
        let amp = env * trem * self.release_amp(0.16);
        let done = self.releasing && self.release_amp(0.16) < 0.001;
        (soft(tone * amp), done)
    }

    fn organ(&mut self) -> (f32, bool) {
        let p0 = self.advance(0);
        let p1 = self.advance(1);
        let p2 = self.advance(2);
        let p3 = self.advance(3);
        let tone = sine(p0) * 0.45
            + sine(p1) * 0.28
            + sine(p2) * 0.18
            + sine(frac(p0 * 4.0)) * 0.12
            + sine(frac(p3 * 3.0)) * 0.1;
        let leslie = 0.9 + 0.1 * (self.t * 5.5).sin();
        let attack = (self.t / 0.012).min(1.0);
        let amp = attack * leslie * self.release_amp(0.05);
        let done = self.releasing && self.release_amp(0.05) < 0.001;
        (soft(tone * amp * 0.9), done)
    }

    fn marimba(&mut self) -> (f32, bool) {
        let p0 = self.advance(0);
        let env = self.held_env(0.003, 0.16, 0.38);
        let amp = env * self.release_amp(0.09);
        let tone = sine(p0) * 0.9 + sine(frac(p0 * 3.97)) * 0.18 * (-self.t / 0.08).exp();
        let done = self.releasing && self.release_amp(0.09) < 0.001;
        (soft(tone * amp), done)
    }

    fn bell(&mut self) -> (f32, bool) {
        let p0 = self.advance(0);
        let env = self.held_env(0.004, 0.55, 0.46);
        let tone = sine(p0) * 0.55
            + sine(frac(p0 * 2.76)) * 0.28 * (0.45 + 0.55 * (-self.t / 0.9).exp())
            + sine(frac(p0 * 5.4)) * 0.16 * (-self.t / 0.35).exp();
        let amp = env * self.release_amp(0.22);
        let done = self.releasing && self.release_amp(0.22) < 0.001;
        (soft(tone * amp), done)
    }

    fn flute(&mut self) -> (f32, bool) {
        let vib = if self.t > 0.25 {
            (self.t * 5.0).sin() * 0.004
        } else {
            0.0
        };
        let p0 = frac(self.phase[0] + vib);
        self.phase[0] = frac(self.phase[0] + self.inc[0]);
        let breath = noise(&mut self.noise) * 0.04;
        let tone = sine(p0) * 0.82 + sine(frac(p0 * 2.0)) * 0.08 + breath;
        let attack = (self.t / 0.09).min(1.0);
        let amp = attack * self.release_amp(0.12);
        let done = self.releasing && self.release_amp(0.12) < 0.001;
        (soft(tone * amp * 0.85), done)
    }

    fn bass(&mut self, sr: f32) -> (f32, bool) {
        let p0 = self.advance(0);
        let p_sub = self.advance(3);
        let env = if self.t < 0.01 {
            self.t / 0.01
        } else {
            let sustain = 0.72;
            let decay = (-(self.t - 0.01) / 0.18).exp();
            sustain + (1.0 - sustain) * decay
        };
        let saw = blep_saw(p0, self.inc[0]);
        let cutoff = 180.0 + 2200.0 * env * (0.4 + self.velocity);
        let coeff = one_pole_coeff(cutoff, sr);
        self.filter += coeff * (saw - self.filter);
        let tone = self.filter * 0.75 + sine(p_sub) * 0.45;
        let amp = env * self.release_amp(0.07);
        let done = self.releasing && self.release_amp(0.07) < 0.001;
        (soft(tone * amp), done)
    }

    fn lead(&mut self, sr: f32) -> (f32, bool) {
        let p0 = self.advance(0);
        let p1 = self.advance(1);
        let env = (self.t / 0.02).min(1.0);
        let mix = blep_saw(p0, self.inc[0]) * 0.5 + blep_saw(p1, self.inc[1]) * 0.5;
        let cutoff = 800.0 + 2600.0 * (0.4 + 0.6 * (-self.t / 0.45).exp());
        let coeff = one_pole_coeff(cutoff, sr);
        self.filter += coeff * (mix - self.filter);
        let amp = env * self.release_amp(0.1);
        let done = self.releasing && self.release_amp(0.1) < 0.001;
        (soft(self.filter * amp * 0.8), done)
    }

    fn pad(&mut self, sr: f32) -> (f32, bool) {
        let p0 = self.advance(0);
        let p1 = self.advance(1);
        let p2 = self.advance(2);
        let attack = (self.t / 0.45).min(1.0);
        let mix = tri(p0) * 0.4 + tri(p1) * 0.3 + tri(p2) * 0.3;
        let coeff = one_pole_coeff(1400.0, sr);
        self.filter += coeff * (mix - self.filter);
        let amp = attack * self.release_amp(0.45);
        let done = self.releasing && self.release_amp(0.45) < 0.001;
        (soft(self.filter * amp * 0.7), done)
    }

    fn drum(&mut self, sr: f32) -> (f32, bool) {
        let n = noise(&mut self.noise);
        let (sample, decay) = match self.pitch {
            35 | 36 => {
                let freq = 52.0 + 170.0 * (-self.t * 26.0).exp();
                self.phase[0] = frac(self.phase[0] + freq / sr);
                let body = sine(self.phase[0]) * (-self.t * 5.2).exp();
                let click = n * (-self.t * 200.0).exp();
                (body * 1.15 + click * 0.4, 0.5)
            }
            38 | 40 => {
                let body = sine(self.advance(0)) * (-self.t * 22.0).exp() * 0.4;
                let snap = n * (-self.t * 16.0).exp();
                (body + snap * 0.7, 0.35)
            }
            39 => (n * clap_gate(self.t) * 0.8, 0.45),
            42 | 44 => (
                highpass_noise(n, &mut self.filter) * (-self.t * 48.0).exp(),
                0.12,
            ),
            46 => (
                highpass_noise(n, &mut self.filter) * (-self.t * 8.0).exp(),
                0.55,
            ),
            49 | 57 => {
                let metal = sine(self.advance(0)) * 0.25
                    + sine(frac(self.phase[0] * 2.7)) * 0.15
                    + highpass_noise(n, &mut self.filter) * 0.7;
                (metal * (-self.t * 3.2).exp(), 1.2)
            }
            51 | 59 => {
                let metal =
                    sine(self.advance(0)) * 0.35 + highpass_noise(n, &mut self.filter) * 0.55;
                (metal * (-self.t * 4.5).exp(), 0.9)
            }
            _ => {
                let freq = midi_freq(self.pitch).clamp(80.0, 360.0);
                let swept = freq * (0.55 + 0.45 * (-self.t * 8.0).exp());
                self.phase[1] = frac(self.phase[1] + swept / sr);
                let body = sine(self.phase[1]) * (-self.t * 7.0).exp();
                (body * 0.95 + n * (-self.t * 40.0).exp() * 0.12, 0.55)
            }
        };
        (soft(sample), self.t > decay)
    }
}

pub struct Mixer {
    voices: Vec<Voice>,
}

impl Mixer {
    pub fn new() -> Self {
        Self {
            voices: (0..MAX_VOICES).map(|_| Voice::silent()).collect(),
        }
    }

    pub fn trigger(&mut self, voice: Voice) -> Option<u8> {
        let index = self.alloc();
        let replaced = if self.voices[index].active && self.voices[index].lit {
            Some(self.voices[index].pitch)
        } else {
            None
        };
        self.voices[index] = voice;
        replaced
    }

    pub fn release_id(&mut self, id: u64) -> Option<u8> {
        for voice in &mut self.voices {
            if voice.active && voice.id == id && voice.owner == Owner::Seq {
                let pitch = voice.pitch;
                let drums = voice.instrument.is_drums();
                voice.id = 0;
                if drums {
                    voice.owner = Owner::OneShot;
                } else {
                    voice.release();
                }
                voice.lit = false;
                return Some(pitch);
            }
        }
        None
    }

    pub fn live_held(&self, pitch: u8) -> bool {
        self.voices.iter().any(|voice| {
            voice.active && !voice.releasing && voice.owner == Owner::Live && voice.pitch == pitch
        })
    }

    pub fn release_live_pitch(&mut self, pitch: u8) -> bool {
        let mut found = false;
        for voice in &mut self.voices {
            if voice.active && voice.owner == Owner::Live && voice.pitch == pitch && !voice.releasing
            {
                if voice.instrument.is_drums() {
                    voice.owner = Owner::OneShot;
                    voice.lit = false;
                } else {
                    voice.release();
                    voice.lit = false;
                }
                found = true;
            }
        }
        found
    }

    pub fn release_all_seq(&mut self) -> Vec<u8> {
        let mut pitches = Vec::new();
        for voice in &mut self.voices {
            if voice.active && voice.owner == Owner::Seq {
                pitches.push(voice.pitch);
                voice.lit = false;
                if voice.instrument.is_drums() {
                    voice.owner = Owner::OneShot;
                    voice.id = 0;
                } else {
                    voice.release();
                    voice.id = 0;
                }
            }
        }
        pitches
    }

    pub fn retarget_seq(&mut self, still_there: impl Fn(u64) -> Option<f64>) -> Vec<u8> {
        let mut released = Vec::new();
        for voice in &mut self.voices {
            if voice.active && voice.owner == Owner::Seq && voice.id != 0 {
                match still_there(voice.id) {
                    Some(end) => voice.off_beat = end,
                    None => {
                        released.push(voice.pitch);
                        voice.lit = false;
                        if voice.instrument.is_drums() {
                            voice.owner = Owner::OneShot;
                            voice.id = 0;
                        } else {
                            voice.release();
                            voice.id = 0;
                        }
                    }
                }
            }
        }
        released
    }

    /// Add each voice into its track, before per-track effects.
    pub fn render_tracks(&mut self, sr: f32, buses: &mut [f32]) {
        for voice in &mut self.voices {
            if !voice.active || voice.track >= buses.len() {
                continue;
            }
            let track = voice.track;
            buses[track] += voice.sample(sr);
        }
    }

    fn alloc(&mut self) -> usize {
        if let Some(i) = self.voices.iter().position(|v| !v.active) {
            return i;
        }
        self.voices
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| a.amp.partial_cmp(&b.amp).unwrap_or(std::cmp::Ordering::Equal))
            .map(|(i, _)| i)
            .unwrap_or(0)
    }
}

pub fn midi_freq(note: u8) -> f32 {
    440.0 * 2f32.powf((note as f32 - 69.0) / 12.0)
}

fn sine(phase: f32) -> f32 {
    (phase * TAU).sin()
}

fn frac(x: f32) -> f32 {
    x.fract().abs()
}

fn tri(phase: f32) -> f32 {
    let x = phase * 4.0;
    if x < 1.0 {
        x
    } else if x < 3.0 {
        2.0 - x
    } else {
        x - 4.0
    }
}

fn polyblep(t: f32, dt: f32) -> f32 {
    if dt <= 0.0 {
        return 0.0;
    }
    if t < dt {
        let t = t / dt;
        t + t - t * t - 1.0
    } else if t > 1.0 - dt {
        let t = (t - 1.0) / dt;
        t * t + t + t + 1.0
    } else {
        0.0
    }
}

fn blep_saw(phase: f32, inc: f32) -> f32 {
    let s = 2.0 * phase - 1.0;
    s - polyblep(phase, inc)
}

fn noise(state: &mut u32) -> f32 {
    let mut x = *state;
    if x == 0 {
        x = 0x1234_5678;
    }
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    *state = x;
    (x as f32 / u32::MAX as f32) * 2.0 - 1.0
}

fn one_pole_coeff(cutoff: f32, sr: f32) -> f32 {
    let c = cutoff.clamp(20.0, sr * 0.45);
    1.0 - (-TAU * c / sr).exp()
}

fn highpass_noise(n: f32, low: &mut f32) -> f32 {
    *low += 0.15 * (n - *low);
    n - *low
}

fn clap_gate(t: f32) -> f32 {
    let bursts = [0.0, 0.012, 0.024, 0.055];
    let mut g = 0.0;
    for (i, start) in bursts.iter().enumerate() {
        let local = t - start;
        if local >= 0.0 {
            let decay = if i == bursts.len() - 1 { 18.0 } else { 80.0 };
            g += (-local * decay).exp();
        }
    }
    g.min(1.2)
}

fn soft(x: f32) -> f32 {
    let x = x.clamp(-1.5, 1.5);
    x - x * x * x * 0.12
}

/// Short metronome click. `env` and `phase` are owned by the engine.
const COMB_BASE: [f32; 4] = [1116.0, 1188.0, 1277.0, 1356.0];
const ALLPASS_BASE: [f32; 2] = [225.0, 341.0];

/// Delay, chorus and reverb memory for every track the engine is playing.
pub struct FxRack {
    buses: Vec<FxBus>,
    sr: f32,
}

struct FxBus {
    echo: Vec<f32>,
    echo_pos: usize,
    chorus: Vec<f32>,
    chorus_pos: usize,
    chorus_phase: f32,
    combs: [Comb; 4],
    allpass: [Allpass; 2],
    room: f32,
    tail: f32,
}

struct Comb {
    buf: Vec<f32>,
    pos: usize,
    len: usize,
    filter: f32,
}

struct Allpass {
    buf: Vec<f32>,
    pos: usize,
    len: usize,
}

impl FxRack {
    pub fn new() -> Self {
        Self {
            buses: Vec::new(),
            sr: 0.0,
        }
    }

    pub fn process(&mut self, track: usize, input: f32, sr: f32, fx: &TrackFx, bpm: f32) -> f32 {
        if !input.is_finite() {
            return 0.0;
        }
        self.ensure(track, sr);
        let bus = &mut self.buses[track];
        if !fx.is_active() && bus.tail < 1.0e-4 {
            return input;
        }
        let mut sample = drive(input, fx.drive);
        sample = bus.chorus(sample, sr, fx.chorus);
        sample = bus.echo(sample, sr, fx, bpm);
        sample = bus.reverb(sample, sr, fx);
        bus.tail = (sample - input).abs();
        sample.clamp(-1.5, 1.5)
    }

    fn ensure(&mut self, track: usize, sr: f32) {
        let sr = sr.max(8_000.0);
        if (self.sr - sr).abs() > 1.0 {
            self.buses.clear();
            self.sr = sr;
        }
        while self.buses.len() <= track {
            self.buses.push(FxBus::new(self.sr));
        }
    }
}

impl FxBus {
    fn new(sr: f32) -> Self {
        let echo_len = (sr * 1.05) as usize;
        let chorus_len = (sr * 0.05) as usize + 8;
        Self {
            echo: vec![0.0; echo_len.max(8)],
            echo_pos: 0,
            chorus: vec![0.0; chorus_len],
            chorus_pos: 0,
            chorus_phase: 0.0,
            combs: std::array::from_fn(|_| Comb::new()),
            allpass: std::array::from_fn(|_| Allpass::new()),
            room: -1.0,
            tail: 0.0,
        }
    }

    fn chorus(&mut self, input: f32, sr: f32, amount: f32) -> f32 {
        let len = self.chorus.len();
        if len < 4 {
            return input;
        }
        self.chorus[self.chorus_pos] = input;
        self.chorus_phase = (self.chorus_phase + TAU * 0.55 / sr) % TAU;
        let lfo = self.chorus_phase.sin() * 0.5 + 0.5;
        let delay = (0.008 + lfo * 0.016) * sr;
        let delayed = read_delay(&self.chorus, self.chorus_pos, delay);
        self.chorus_pos = (self.chorus_pos + 1) % len;
        if amount <= 0.001 && delayed.abs() < 1.0e-5 {
            return input;
        }
        input + (delayed - input) * amount * 0.7
    }

    fn echo(&mut self, input: f32, sr: f32, fx: &TrackFx, bpm: f32) -> f32 {
        let len = self.echo.len();
        if len < 4 {
            return input;
        }
        let seconds = fx.echo_beats() * 60.0 / bpm.clamp(40.0, 240.0);
        let delay = ((seconds * sr) as usize).clamp(1, len - 1);
        let read = (self.echo_pos + len - delay) % len;
        let delayed = self.echo[read];
        let feedback = if fx.echo > 0.001 {
            fx.echo_repeats.clamp(0.0, 0.82)
        } else {
            0.0
        };
        self.echo[self.echo_pos] = (input + delayed * feedback).clamp(-1.5, 1.5);
        self.echo_pos = (self.echo_pos + 1) % len;
        input + delayed * fx.echo
    }

    fn reverb(&mut self, input: f32, sr: f32, fx: &TrackFx) -> f32 {
        self.tune(sr, fx.room);
        let feedback = 0.52 + fx.room.clamp(0.0, 1.0) * 0.36;
        let damp = 0.22 + (1.0 - fx.room.clamp(0.0, 1.0)) * 0.4;
        let mut sum = 0.0;
        for comb in &mut self.combs {
            sum += comb.process(input, feedback, damp);
        }
        let mut wet = sum * 0.25;
        for allpass in &mut self.allpass {
            wet = allpass.process(wet, 0.5);
        }
        input * (1.0 - fx.reverb) + wet * fx.reverb
    }

    fn tune(&mut self, sr: f32, room: f32) {
        if (self.room - room).abs() < 0.02 && self.combs[0].len > 16 {
            return;
        }
        self.room = room;
        let scale = (sr / 44_100.0) * (0.55 + room.clamp(0.0, 1.0) * 0.75);
        for (comb, base) in self.combs.iter_mut().zip(COMB_BASE) {
            comb.len = ((base * scale) as usize).clamp(32, comb.buf.len());
        }
        for (allpass, base) in self.allpass.iter_mut().zip(ALLPASS_BASE) {
            allpass.len = ((base * scale) as usize).clamp(16, allpass.buf.len());
        }
    }
}

impl Comb {
    fn new() -> Self {
        Self {
            buf: vec![0.0; 8192],
            pos: 0,
            len: 1000,
            filter: 0.0,
        }
    }

    fn process(&mut self, input: f32, feedback: f32, damp: f32) -> f32 {
        let len = self.len.clamp(1, self.buf.len());
        if self.pos >= len {
            self.pos = 0;
        }
        let out = self.buf[self.pos];
        self.filter = out * (1.0 - damp) + self.filter * damp;
        self.buf[self.pos] = (input + self.filter * feedback).clamp(-1.5, 1.5);
        self.pos += 1;
        if self.pos >= len {
            self.pos = 0;
        }
        out
    }
}

impl Allpass {
    fn new() -> Self {
        Self {
            buf: vec![0.0; 2048],
            pos: 0,
            len: 200,
        }
    }

    fn process(&mut self, input: f32, gain: f32) -> f32 {
        let len = self.len.clamp(1, self.buf.len());
        if self.pos >= len {
            self.pos = 0;
        }
        let buffered = self.buf[self.pos];
        let output = -gain * input + buffered;
        self.buf[self.pos] = (input + gain * buffered).clamp(-1.5, 1.5);
        self.pos += 1;
        if self.pos >= len {
            self.pos = 0;
        }
        output
    }
}

fn drive(input: f32, amount: f32) -> f32 {
    if amount <= 0.001 {
        return input;
    }
    let gain = 1.0 + amount * 16.0;
    let shaped = (input * gain).tanh();
    input + (shaped - input) * amount
}

fn read_delay(buf: &[f32], pos: usize, delay: f32) -> f32 {
    let len = buf.len();
    if len < 2 {
        return 0.0;
    }
    let mut read = pos as f32 - delay;
    let length = len as f32;
    while read < 0.0 {
        read += length;
    }
    let i0 = (read.floor() as usize) % len;
    let i1 = (i0 + 1) % len;
    let frac = read - read.floor();
    buf[i0] + (buf[i1] - buf[i0]) * frac
}

pub fn metronome_sample(env: &mut f32, phase: &mut f32, freq: f32, sr: f32) -> f32 {
    if *env < 0.001 {
        *env = 0.0;
        return 0.0;
    }
    let s = (*phase * TAU).sin() * *env;
    *phase = frac(*phase + freq / sr);
    *env *= 0.9990;
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn energy(instrument: Instrument, pitch: u8) -> f32 {
        let mut voice = Voice::trigger(instrument, pitch, 110, 48_000.0, 0, 1, Owner::Live, 1.0);
        let mut e = 0.0;
        for _ in 0..4_800 {
            let s = voice.sample(48_000.0);
            assert!(s.is_finite(), "{instrument:?} produced a non-finite sample");
            e += s * s;
        }
        e
    }

    #[test]
    fn every_instrument_makes_a_finite_sound() {
        for instrument in Instrument::ALL {
            let pitch = if instrument.is_drums() { 36 } else { 60 };
            let e = energy(instrument, pitch);
            assert!(e > 0.01, "{instrument:?} was silent ({e})");
        }
    }

    #[test]
    fn a_held_piano_keeps_sounding() {
        let mut voice = Voice::trigger(Instrument::Piano, 60, 110, 48_000.0, 0, 1, Owner::Live, 2.0);
        for _ in 0..24_000 {
            let sample = voice.sample(48_000.0);
            assert!(sample.is_finite());
        }
        let mut late = 0.0;
        for _ in 0..4_800 {
            late += voice.sample(48_000.0).powi(2);
        }
        assert!(
            voice.active && late > 0.2,
            "piano died while the key was still down ({late})"
        );
        voice.release();
        for _ in 0..(48_000 * 2) {
            let sample = voice.sample(48_000.0);
            assert!(sample.is_finite());
        }
        assert!(
            !voice.active,
            "piano kept ringing after the key came up"
        );
    }

    #[test]
    fn note_off_does_not_click_into_nan() {
        let mut voice = Voice::trigger(Instrument::Organ, 64, 100, 48_000.0, 0, 1, Owner::Live, 2.0);
        for _ in 0..1_000 {
            let _ = voice.sample(48_000.0);
        }
        voice.release();
        for _ in 0..24_000 {
            let s = voice.sample(48_000.0);
            assert!(s.is_finite());
        }
        assert!(!voice.active);
    }

    #[test]
    fn effects_stay_finite_and_echo_comes_back() {
        let mut rack = FxRack::new();
        let mut echo = TrackFx::default();
        echo.echo = 0.8;
        echo.echo_time = 0.0;
        echo.echo_repeats = 0.3;
        let mut heard = 0.0;
        for step in 0..12_000 {
            let input = if step < 80 { 0.5 } else { 0.0 };
            let sample = rack.process(0, input, 48_000.0, &echo, 120.0);
            assert!(sample.is_finite());
            if (5800..6400).contains(&step) {
                heard += sample.abs();
            }
        }
        assert!(heard > 0.5, "echo never returned ({heard})");
        let mut washed = TrackFx::default();
        washed.reverb = 0.5;
        washed.drive = 0.4;
        washed.chorus = 0.5;
        for step in 0..2_000 {
            let input = if step < 40 { 0.3 } else { 0.0 };
            assert!(rack.process(1, input, 48_000.0, &washed, 96.0).is_finite());
        }
        let dry = rack.process(2, 0.2, 48_000.0, &TrackFx::default(), 120.0);
        assert!((dry - 0.2).abs() < 1.0e-4);
    }
}
