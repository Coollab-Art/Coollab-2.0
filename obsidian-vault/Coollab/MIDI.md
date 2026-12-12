Expose all MIDI info (velocity, etc.)

## Followups from [58-MIDI Controller](../../post-mortems/58-MIDI%20Controller.md) and [355-Controller Mappings](../../post-mortems/355-Controller%20Mappings.md)

- **Controller remapping UI**: To re-map all the learned MIDI associations (e.g. reuse an existing project with a different controller, save/switch between the two). Step 8 of the slots plan kept one many-to-many table with no profiles (`355-Controller Mappings.md`): a "replace this device by that one" command over it, and grouping the Controllers window by device, when a project has enough mappings for relearning to cost.
- **Velocity-based mapping**: Note velocity could be used as a continuous value source (e.g. drums controlling intensity).
- **MIDI output**: Send LED feedback to controllers (e.g. Launchpad button colors reflecting active scene).
- **Per-device filtering**: Currently two identical controllers share mappings; add disambiguation if needed.
- **Button value picker UI**: A button learned onto a number sets the value it had when learned (`ButtonAction::Set`); the Controllers window edits a Bool's toggle or hold, but not the value a button sets, which only `controllers.set_action` changes.
- **Components of vectors and colours**: no single control drives them yet (`TODO(MIDI)` in `control::MappableKind::of`).
- **Endless encoders**: `Motion::Step` is evaluated, but no backend sends one; a MIDI encoder's control changes should be read as relative once its mapping says so.