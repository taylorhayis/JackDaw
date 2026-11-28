//! MIDI keyboard input. Newly plugged-in keyboards show up after a short rescan.
//! Every port is opened until Settings turns one off.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use midir::{Ignore, MidiInput, MidiInputConnection};

use crate::engine::{Command, CommandBus, MidiEvent};

pub struct MidiHub {
    bus: Arc<CommandBus>,
    connections: Vec<MidiInputConnection<()>>,
    available: Vec<String>,
    /// Port names the user turned off. Every other available port is opened.
    disabled: HashSet<String>,
    connected: Vec<String>,
    last_scan: Instant,
    pub error: Option<String>,
}

impl MidiHub {
    pub fn new(bus: Arc<CommandBus>) -> Self {
        let mut hub = Self {
            bus,
            connections: Vec::new(),
            available: Vec::new(),
            disabled: HashSet::new(),
            connected: Vec::new(),
            last_scan: Instant::now(),
            error: None,
        };
        hub.scan();
        hub
    }

    pub fn available(&self) -> &[String] {
        &self.available
    }

    pub fn is_enabled(&self, name: &str) -> bool {
        !self.disabled.contains(name)
    }

    pub fn set_enabled(&mut self, name: &str, enabled: bool) {
        if enabled {
            self.disabled.remove(name);
        } else {
            self.disabled.insert(name.to_string());
        }
        self.apply();
    }

    pub fn refresh(&mut self) {
        if self.last_scan.elapsed() < Duration::from_millis(1200) {
            return;
        }
        self.scan();
    }

    pub fn rescan_now(&mut self) {
        self.last_scan = Instant::now() - Duration::from_secs(2);
        self.scan();
    }

    fn scan(&mut self) {
        self.last_scan = Instant::now();
        let probe = match MidiInput::new("JackDaw scan") {
            Ok(input) => input,
            Err(err) => {
                self.error = Some(format!("MIDI is unavailable ({err})"));
                self.connections.clear();
                self.available.clear();
                self.connected.clear();
                return;
            }
        };
        let mut probe = probe;
        probe.ignore(Ignore::None);
        let mut names = probe
            .ports()
            .iter()
            .map(|port| probe.port_name(port).unwrap_or_else(|_| "MIDI".to_string()))
            .collect::<Vec<_>>();
        names.dedup();
        let wanted = names
            .iter()
            .filter(|name| !self.disabled.contains(*name))
            .cloned()
            .collect::<Vec<_>>();
        if names == self.available && wanted == self.connected && self.error.is_none() {
            return;
        }
        self.available = names;
        self.apply();
    }

    fn apply(&mut self) {
        self.connections.clear();
        let mut opened = Vec::new();
        let mut error = None;
        for name in self.available.clone() {
            if self.disabled.contains(&name) {
                continue;
            }
            let mut input = match MidiInput::new("JackDaw") {
                Ok(input) => input,
                Err(err) => {
                    error = Some(err.to_string());
                    continue;
                }
            };
            input.ignore(Ignore::None);
            let Some(port) = input
                .ports()
                .into_iter()
                .find(|port| input.port_name(port).ok().as_deref() == Some(name.as_str()))
            else {
                continue;
            };
            let bus = Arc::clone(&self.bus);
            match input.connect(
                &port,
                "jackdaw",
                move |_stamp, message, _| {
                    if let Some(event) = parse_message(message) {
                        bus.send(Command::Midi(event));
                    }
                },
                (),
            ) {
                Ok(connection) => {
                    self.connections.push(connection);
                    opened.push(name);
                }
                Err(err) => error = Some(format!("Could not open {name}: {err:?}")),
            }
        }
        self.connected = opened;
        self.error = error;
    }
}

pub fn parse_message(message: &[u8]) -> Option<MidiEvent> {
    let status = *message.first()?;
    let kind = status & 0xF0;
    match kind {
        0x90 => {
            let pitch = *message.get(1)?;
            let velocity = *message.get(2).unwrap_or(&0);
            if velocity == 0 {
                Some(MidiEvent::NoteOff { pitch })
            } else {
                Some(MidiEvent::NoteOn { pitch, velocity })
            }
        }
        0x80 => Some(MidiEvent::NoteOff {
            pitch: *message.get(1)?,
        }),
        0xB0 if message.get(1) == Some(&64) => {
            Some(MidiEvent::Pedal(message.get(2).copied().unwrap_or(0) >= 64))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_notes_and_the_sustain_pedal() {
        assert!(matches!(
            parse_message(&[0x90, 60, 100]),
            Some(MidiEvent::NoteOn {
                pitch: 60,
                velocity: 100
            })
        ));
        assert!(matches!(
            parse_message(&[0x90, 60, 0]),
            Some(MidiEvent::NoteOff { pitch: 60 })
        ));
        assert!(matches!(
            parse_message(&[0x80, 62, 0]),
            Some(MidiEvent::NoteOff { pitch: 62 })
        ));
        assert!(matches!(
            parse_message(&[0xB0, 64, 127]),
            Some(MidiEvent::Pedal(true))
        ));
        assert!(matches!(
            parse_message(&[0xB0, 64, 0]),
            Some(MidiEvent::Pedal(false))
        ));
        assert!(parse_message(&[0xFE]).is_none());
    }
}
