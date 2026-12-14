# MIDI Controller

*2026 April 5*

*The MIDI backend now lives in the `control` package, and mappings in the project document: see [355-Controller Mappings.md](355-Controller%20Mappings.md). The library choices and the port decisions below still stand.*

## Goal

Allow users to map physical MIDI controllers (knobs, faders, buttons, pads) to control Blackboard variables and switch scenes in real-time.

## Libraries

### MIDI I/O: `midir`

De facto standard Rust MIDI library. Cross-platform (Windows/macOS/Linux/Web/Android). Callback-based, like `cpal` for audio. ~795 stars, 31k downloads/month.

Alternatives considered: none viable. `midir` is the only Rust crate that does MIDI device I/O.

### Message parsing: `wmidi`

Zero-allocation, `no_std`-compatible MIDI message parser. Converts raw `&[u8]` from `midir` callbacks into typed enums (`NoteOn`, `ControlChange`, etc.). Real-time safe.

Alternative: **`midi-msg`** - more spec-complete (covers GM, GM2, GS, XG extensions) but much lower adoption (~580 dl/mo vs ~5k) and heavier API. Not needed since we only parse 5 message types.

Alternative: **parse manually** - the byte protocol is simple (`status_byte & 0xF0` to identify type), but `wmidi` gives us type safety for free with zero cost.

## Architecture decisions

### MidiManager is independent of Runtime

(The manager below is gone: `control::Devices` watches the ports ~~on a thread of its own~~ by a periodic task, owned by the editor's `Controllers`; `355-Controller Mappings.md`.)

Initially we put MidiManager inside Runtime, but this caused lock contention: the MIDI polling loop needed the Runtime lock just to drain events, while the render thread also holds it. Since MIDI is purely a control surface (writes to Blackboard variables, doesn't flow through the render graph), it has no reason to share Runtime's lock.

MidiManager now lives as its own `Arc<Mutex<MidiManager>>` static (`MIDI_MANAGER`) in the editor, alongside `RUNTIME` and `BLACKBOARD`. The types are defined in the `runtime` crate (alongside `audio_capture`), but instantiated and owned by the editor.

### All MIDI ports opened automatically

No device selection UI. All connected MIDI devices are opened simultaneously. This matches typical VJ workflows: plug in controllers, they just work. Hotplug detection runs every second (internally throttled via `last_port_check` timestamp, called from the main polling loop).

### Device identification uses `port_name()`, not `port.id()`

`midir`'s `port.id()` is unique per physical USB connection on all platforms, but changes when re-plugging into a different USB port (Windows) or across reboots (Linux/ALSA). `port_name()` returns the device model name, which is stable across re-plugging.

Trade-off: two identical controllers share the same name, so a mapping made for one will trigger on either. Acceptable for now. On Linux, the ALSA suffix (e.g., ` 20:0`) is stripped since it's not stable.

### Port refresh: close all + reopen all

We considered incremental refresh (only open new ports, close disappeared ones) but abandoned it because:
- `midir` doesn't expose connection health, so a broken connection from a fast unplug/replug looks identical to a valid one
- Using `port_name()` would cause conflicts when two devices have the same name, and `port.id()` does not necessarily change when replugging on all platforms (macOS sometimes reuses IDs, Windows changes on different USB port, Linux always changes)
- The naive close-all/reopen-all approach is simple and the 2-second reconnection cost is negligible

### Event types

All common MIDI message types, each normalized:
- **NoteOn/NoteOff**: `note_id` + `velocity` normalized to 0.0..1.0
- **ProgramChange**: `program_id`
- **ControlChange**: `control_id` + `value` normalized to 0.0..1.0
- **PitchBend**: `value` normalized to 0.0..1.0 (14-bit)

### Data model: `MidiEventId` -> `MidiAction`

The mapping table is a `HashMap<MidiEventId, MidiAction>`. `MidiEventId` is an enum with one variant per message type, each containing `device_name + channel + type-specific id`. This avoids any ID collisions between notes, programs, CCs, and pitch bend.

`MidiAction` is either:
- ~~`SetValue { variable_id, value: VariableData }` - write a typed value directly~~
- ~~`MapContinuous { variable_id }` - interpolate the event's normalized value into the variable's min..max range~~

~~(Since step 7 of the slots plan, which removed the `variables` crate, an action names a `ValueKey` and writes the simulation's value store through `set(.., Origin::Midi)`, its range read from the entry's editing spec. Nothing calls `midi.rs` until step 8 moves it into the `control` package.)~~ A `control::Mapping` is a control and an `Action` owning its range; the host routes what `control::evaluate` returns (`355-Controller Mappings.md`).

## Variable system refactor (done alongside MIDI)

### `Variable` is now an enum pairing data+metadata

Old: `struct Variable { name, data: VariableData, metadata: VariableMetadata }` -- allowed mismatched data/metadata types.

New: `enum Variable { Float(FloatData, FloatMetadata), ... }` -- impossible to mismatch. `NamedVariable` wraps `Variable` + name for Blackboard storage.

### EnumData values moved to EnumMetadata

~~`EnumData` now only holds the index.~~ (Superseded by `86-Enum Value Model.md`: the *selected* option's fields moved back onto the value - `as_int: Option<i32>`, `as_string: Option<String>` - so a value is self-describing without metadata. The principle below still stands: the option *list* stays in `EnumMetadata`, only the one selected option is on the value.) `EnumMetadata` holds `values: Vec<EnumValue>`. Methods like `as_int`, `as_str`, `cycle` live on `EnumData` and take `&EnumMetadata` as parameter.

Motivation: MIDI's `MidiAction::SetValue` stored `VariableData` for enums, but enum possible values were part of `EnumData` (the data), not `EnumMetadata`. This revealed a design flaw:

> "this does not work well for enum, because the possible values of the enum are part of the data. This indicates that this was a design mistake, enum values should be part of its metadata, not data"

### VariableDataRef for borrowing

`Variable::data()` returns `VariableDataRef<'_>` (enum of references), allowing code that only needs the data to borrow without cloning. `VariableDataMutRef<'_>` for mutable access.
