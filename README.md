# JackDaw

A small music studio for Linux. Record a few tracks from a MIDI keyboard, stack them into sections, and edit the notes. It is meant to feel closer to GarageBand than to a full digital audio workstation.

JackDaw opens on an example song: piano, bass and drums over four bars, with an empty melody track ready to record. **File → New** starts from an empty song. **File → Example** brings the demo back.

A song is a row of sections. Intro, verse, chorus and so on each have their own tracks. **Whole Track**, along the bottom, plays the sections one after another. The Play, Stop and Record buttons at the top stay inside the section you are working on.

## Play and record

The dark bar at the top is for the current section.

- **Play** starts that section. It turns into **Pause** while it is going. Pressing it again continues from the same place.
- **Stop** stops and jumps back to the start of the section.
- **Record** records onto the selected track. Press it again to stop recording and keep the band playing. **Stop** ends everything and returns to the start.
- **Count-in**, when ticked, plays one bar of clicks before recording starts from the beginning.
- **Loop**, when ticked, repeats the section. Unticked, playback stops at the end of the section. Recording follows the same rule.
- **Metronome** clicks on the beat.
- **Quantize** snaps notes onto the grid as you play. Right-click the checkbox to pick 1/4, 1/8, 1/16 and so on. It starts on, at 1/16.
- **BPM** is the tempo, from 40 to 240. Drag the number.
- **Master** is the volume of the whole song.
- **Bars** is how long this section is, from 1 to 32. **+** and **−** change it. The view starts zoomed to show the whole section. **Zoom +** and **Zoom −** on the right zoom in and out.
- The big numbers are the bar and beat. Click the ruler above the tracks to jump there.

The bottom bar is labelled **Whole Track**.

- **Play** there plays every section in order, from the start of the song. It pauses and continues the same way.
- **Stop** there returns to the start of the whole song.
- Space does the same as whichever Play button you used last. **R** records.

## Tracks

Each row is one instrument in the current section. Tracks in one section do not change the tracks in another. A section can have up to eight tracks.

Click the icon or the name to select a track. The selected track has a black outline. Double-click the name to open the piano roll. Drag the handle on the left to reorder the rows. The order is per section.

On the row, from left to right:

- The **note** button picks the instrument. The list is your shortlist. **More instruments…** opens the full browser. If you have not given the track its own name or icon, those follow the instrument. A custom name or icon stays put.
- **FX** opens the effects for that track. The button fills in when an effect is turned up.
- The slider is the track volume.
- **M** mutes the track. **S** solos it.

Under the tracks:

- **Add track** adds an empty one.
- **Clear track** wipes the notes on the selected track.
- **Delete track** removes it. The last track in a section cannot be deleted.

Right-click a track for:

- **Piano Roll Edit**, which opens the note editor. The same item closes it.
- **Edit**, which highlights a region of the track so you can loop it, delete it, or move it.
- **Copy** and **Paste**. Paste always makes a new track. It never writes over the one you clicked. **Edit → Copy** and **Edit → Paste** do the same for the selected track, and so do Ctrl+C and Ctrl+V.
- **Icon** and **Colour**.

## Piano roll

Open it from the right-click menu, or by double-clicking the track name. **Done** closes it.

- **Pointer** selects a note, drags it, and changes its length from the right edge. The **Velocity** slider sets how hard the selected note is played. Delete or Backspace removes it.
- **Pencil** draws notes. Drawing over a note that is already there removes it.
- **Snap** pulls notes onto the quantize grid while you draw or drag.
- The **Quantize** button tidies the notes already on this track. Right-click it to change the grid.

## Loop, trim, and move

Right-click a track and choose **Edit**. Two handles appear on that track. Drag them to highlight a part of the section. They snap to the quantize grid, and a guide line shows where the handle sits against the bar ruler.

- **Loop** repeats that part until it fills the section.
- **Delete selection** removes the notes inside the highlight.
- **Move selection** lets you drag the highlighted notes to a new place.
- **Cancel** leaves the notes as they were and puts the handles away.

## Sections

The tiles along the bottom are the sections. Click one to work on it. The tile shows its icon, colour, name, and how many bars it lasts. While the song plays, the tile for the section you are hearing is the one that stands out, and its name and colour also show on the ruler above the tracks.

New sections are named Section 1, Section 2, and so on, until you rename them. Each new one takes the next colour.

- **+** adds a section. A song can have 24.
- Drag a tile to change the order. The song plays in that order.
- Right-click a tile to copy it, paste a new section after it, delete it, change the bar count, or set the name, colour, and icon. A song keeps at least one section.

Copy and paste of sections works like tracks: paste creates a new section, it does not replace one.

## Instruments

**Instruments** in the top bar opens the sound browser. The built-in sounds are already ticked, so the app works before anything is downloaded: piano, electric piano, organ, marimba, bell, flute, bass, lead, pad, and a small drum kit.

The left side is categories. The right side is a grid of sounds. **By instrument** groups the same kind of sound together, whichever pack it came from. **By pack** groups them by the bank they belong to. Search filters the grid.

- Tick a sound to put it on the shortlist. That shortlist is what the note button on a track offers. **Tick these** and **Clear these** apply to the sounds you can see.
- **Listen** plays a short phrase.
- A pack that is not downloaded yet shows a download page instead of an empty list. **Add a pack** along the top does the same.

The downloadable banks are:

- **FluidR3 GM** (MIT), the usual free General MIDI bank, from Debian's `fluid-soundfont-gm`. About 120 MB.
- **MuseScore General** (MIT), MuseScore's bank, based on Fluid with some instruments replaced. About 210 MB.
- **GeneralUser GS** by S. Christian Collins. About 30 MB, and free to bundle. It is often the nicest of the small General MIDI sets.

Downloaded banks are stored for this user and stay available the next time JackDaw opens. The shortlist is an app preference, not part of the song file.

Pick a sampled instrument for a track and that track plays the sampled sound. Effects, volume, mute and solo still apply.

## Effects

**FX** on a track opens a window for that track only.

- **Reverb**, with an amount and a room size.
- **Echo**, with amount, time, and repeats.
- **Drive**.
- **Chorus**.

Each slider has its own reset. **Clear effects** sets them all back and leaves the window open. **Copy effects** and **Paste effects** move a setting from one track to another.

## Files

**File** in the top bar:

- **New**, **Open**, and **Save**. Songs are `.jdaw` files, which are plain JSON.
- **Example** reloads the demo song.
- **Export → MIDI…** writes a `.mid` file of the whole song.
- **Export → WAV…** writes a `.wav` of the whole song, including any downloaded instruments that are in use.
- **Keyboard** shows or hides the on-screen piano.

## Playing without a MIDI keyboard

The computer keyboard plays the selected track even when the on-screen piano is hidden. **File → Keyboard** shows the piano, the octave buttons, and a **Sustain** button.

| Keys | What they do |
| --- | --- |
| A S D F G H J K L | White keys, starting at the current octave |
| W E T Y U O P | Black keys |
| Z / X | Octave down / up |
| Shift | Sustain, while held |
| Space | Play or pause |
| R | Record |
| Delete | Remove the selected note |
| Ctrl+Z | Undo |
| Ctrl+Shift+Z | Redo |
| Ctrl+C / Ctrl+V | Copy a track, paste it as a new track |

On a drum track the computer keys are pads: A kick, S snare, D hat, F open hat, G clap, H tom, J crash, K ride.

A MIDI keyboard works as soon as it is plugged in. Hold the sustain pedal, or Shift, or the on-screen **Sustain** button, and notes ring until you let go. The gear at the bottom right opens **Settings**, where you pick which MIDI keyboards to listen to, and which speaker to use. **All keyboards** turns every connected one on.

## Build

JackDaw needs Rust and the ALSA development files.

```bash
sudo apt install build-essential pkg-config libasound2-dev
cargo run --release
```

If sound comes out of the wrong device, pick another one in Settings, or set `JACKDAW_AUDIO_DEVICE` to part of the device name (for example `Generic` or `pipewire`).

## Flatpak

The manifest is `packaging/app.jackdaw.JackDaw.yml`. From the repository root:

```bash
flatpak-builder --user --install --force-clean build-dir packaging/app.jackdaw.JackDaw.yml
flatpak run app.jackdaw.JackDaw
```

The sandbox can talk to PulseAudio, PipeWire and the sound devices, which is what MIDI keyboards and the speakers need. It can also reach the network, so the instrument packs download from Instruments. A Flatpak keeps those files in its own data folder, `~/.var/app/app.jackdaw.JackDaw/data/jackdaw/soundfonts`, separate from a normal build.

## License

MIT. See [LICENSE](LICENSE).
