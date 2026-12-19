Expose all MIDI info (velocity, etc.)

## Followups from [58-MIDI Controller](../../post-mortems/58-MIDI%20Controller.md) and [355-Controller Mappings](../../post-mortems/355-Controller%20Mappings.md)

- **Controller remapping UI**: To re-map all the learned MIDI associations (e.g. reuse an existing project with a different controller, save/switch between the two). Step 8 of the slots plan kept one many-to-many table with no profiles (`355-Controller Mappings.md`): a "replace this device by that one" command over it, and grouping the Controllers window by device, when a project has enough mappings for relearning to cost.
- **Velocity-based mapping**: Note velocity could be used as a continuous value source (e.g. drums controlling intensity).
- **MIDI output**: Send LED feedback to controllers (e.g. Launchpad button colors reflecting active scene). What each Switcher shows is published by the simulation (`Simulation::switchers_shown`), the editor's `SwitchersShown`: the reader the LEDs would use.
- **Per-device filtering**: Currently two identical controllers share mappings; add disambiguation if needed.
- **Button value picker UI**: A button learned onto a number sets the value it had when learned (`ButtonAction::Set`); the Controllers window edits a Bool's toggle or hold, but not the value a button sets, which only `controllers.set_action` changes.
- **Components of vectors and colours**: no single control drives them yet (`TODO(MIDI)` in `control::MappableKind::of`).
- **A split Bundle's member is not mappable**: a mapping's `ValueAddress::Input` names a slot, not a `SlotPath`, though a Number member is a whole value. Add a `SlotPath` there with the first request.
- **One speed per project, not per scene**: the preview plays one scene at a time. The Switcher gives each clip its own clock but no speed of its own (`371-Switcher Scene.md`): a per-clip speed would be a Retime, from the Time plan.
- **The preview's time is not mappable** (scrubbing with a fader): a TimePoint has no range for a fader's travel to span. A `PreviewValue::Time` with a range chosen at learn, once someone asks.
- **No encoders on the virtual controller**: it only sends positions and presses, so no editor test learns an encoder through the router (the `control` tests cover that path).
- **Paste carries no mappings**: the root table names UiNodes by id and a paste mints new ones; a knob suddenly driving two copies would surprise more than mapping it again.
- **A knob jumping from 63 straight to 65 reads as a binary-offset encoder**, and a relative reading never turns absolute again, so only the Controllers window fixes it. Rare enough?
- **Expose on learn**, an idea to evaluate after testing (deferred by the slots plan): "Learn" on a slider inside scene S would add an input to S (named after the slider, defaulting to its current value), wire it to the slider, and put the mapping on that input of the instance you came from; several scenes deep, the slider exposed along the whole breadcrumb path, the mapping on the outermost instance
	- It would give: a scene's performance surface lists itself, switching controllers never means diving back in, two instances of a scene map their exposed input to different controls
	- Deferred because it edits scene definitions (an edited library copy diverges from the library's updates), and its value is unproven. Meanwhile Learn maps an internal input directly and moves it for every instance; per-instance control is "Convert to input" then mapping each instance's input. The cost: switching controllers means remapping internal inputs scene by scene, and no scene lists its performance surface
	- Ground prepared: read-only scenes with visible internals essentially don't exist (library scenes are copied into the project, black-box scenes' sliders already are their inputs), so it would always be possible
	- => NO, instance overrides (Unity prefab style: per-instance values and promotions by inner path, so Learn never edits a scene): read-only scenes with visible internals barely exist, and exposing already gives per-instance control
- **Mapping processing** (smoothing, curves beyond a range), open: in the mapping itself, or by routing a mapping through a Shared Value ([[Variable]]) and UiNodes? See [[Wire Conversion]] for interpolating a periodic value
- A per-mapping "exclusive" lock, if show safety ever needs it. => NO, locking every mapped slider in the UI: no editing without the hardware (prepping a show at home), and a value stuck if the controller disconnects mid-show
- "Convert to input" on a mapped Value UiNode leaves its mapping broken: the Input's default can't be mapped (`376-Input Default Mappings.md`). Move the mapping onto the input of each UiNode placing the scene, or offer to?
