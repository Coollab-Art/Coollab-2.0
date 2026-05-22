Expose all MIDI info (velocity, etc.)

## Followups from [58-MIDI Controller](../../post-mortems/58-MIDI%20Controller.md)

- **Controller remapping UI**: To re-map all the learned MIDI associations (e.g. reuse an existing project with a different controller, save/switch between the two).
- **Velocity-based mapping**: Note velocity could be used as a continuous value source (e.g. drums controlling intensity).
- **MIDI output**: Send LED feedback to controllers (e.g. Launchpad button colors reflecting active scene).
- **Per-device filtering**: Currently two identical controllers share mappings; add disambiguation if needed.
- **Button value picker UI**: When learning a button with `value_to_set: None`, show a UI to choose what value to set instead of ignoring the event.
- **Remove `VariableData::hash_data`**: Only keep `Variable::hash_data()` to avoid accidentally hashing enums without metadata. Blocked by internal variables using `VariableData` directly.