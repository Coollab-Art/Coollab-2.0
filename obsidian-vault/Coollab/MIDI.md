Expose all MIDI info (velocity, etc.)

## Followups from [58-MIDI Controller](../../post-mortems/58-MIDI%20Controller.md) and [355-Controller Mappings](../../post-mortems/355-Controller%20Mappings.md)

- **Controller remapping UI**: To re-map all the learned MIDI associations (e.g. reuse an existing project with a different controller, save/switch between the two). Step 8 of the slots plan kept one many-to-many table with no profiles (`355-Controller Mappings.md`): a "replace this device by that one" command over it, and grouping the Controllers window by device, when a project has enough mappings for relearning to cost.
- **Velocity-based mapping**: Note velocity could be used as a continuous value source (e.g. drums controlling intensity).
- **MIDI output**: Send LED feedback to controllers (e.g. Launchpad button colors reflecting active scene).
- **Per-device filtering**: Currently two identical controllers share mappings; add disambiguation if needed.
- **Button value picker UI**: A button learned onto a number sets the value it had when learned (`ButtonAction::Set`); the Controllers window edits a Bool's toggle or hold, but not the value a button sets, which only `controllers.set_action` changes.
- **Components of vectors and colours**: no single control drives them yet (`TODO(MIDI)` in `control::MappableKind::of`).
- **A split Bundle's member is not mappable**: a mapping's `ValueAddress::NodeInput` names a slot, not a `SlotPath`, though a Number member is a whole value. Add a `SlotPath` there with the first request.
- **One speed per project, not per scene**: the preview plays one scene at a time. A speed per scene is for the [[Switcher]] to raise, if its scenes need their own.
- **The preview's time is not mappable** (scrubbing with a fader): a TimePoint has no range for a fader's travel to span. A `PreviewValue::Time` with a range chosen at learn, once someone asks.
- **No encoders on the virtual controller**: it only sends positions and presses, so no editor test learns an encoder through the router (the `control` tests cover that path).
- **Paste carries no mappings**: the root table names UiNodes by id and a paste mints new ones; a knob suddenly driving two copies would surprise more than mapping it again.
- **The speed fader's learned ends**: 0.1x to 10x, logarithmic, real time in its middle (`SPEED_SPAN` in `mappable_value.rs`). Narrower, 0.25x to 4x?
- **Reset time can't be right-clicked to map it when nothing is compiled**: its button is disabled then, so mapping it needs Learn mode or `controllers.map`. Acceptable?
- **`controllers.drive_value`'s risk is always `Undoable`**, which overstates play and pause (per user, never undone). Harmless today; matters once something reads the risk to warn?
- **A knob jumping from 63 straight to 65 reads as a binary-offset encoder**, and a relative reading never turns absolute again, so only the Controllers window fixes it. Rare enough?