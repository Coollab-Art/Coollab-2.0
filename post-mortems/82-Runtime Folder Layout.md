# Runtime Folder Layout

*2026 June 7*

`runtime/src` had grown to ~23 flat top-level `.rs` files (plus the already-grouped `gpu/`). We folded the cohesive clusters into folders and, while touching the audio nodes, disambiguated the "Volume" node. Cross-crate references survived untouched because the crate's public surface is re-exported through `lib.rs` and the internal `prelude.rs` hub, so the moves only edited `use` paths inside the crate.

## Alternatives considered

**Domain folders (`audio/`, `graph/`, `gpu/`) vs a flat `nodes/` bucket.** Grouping a node with the domain code it works with — an audio node beside `capture.rs` and the buffer type it reads — aids navigation more than one folder holding every node regardless of what it touches: you reach for a node from the domain you're already thinking in. The cost — raised during an adversarial review — is that node files now live in several places (`gpu/`, `audio/`, and flat), so "enumerate every node" is no longer one `ls`; but the `rtn_` prefix still groups them in a grep, and `create_runtime_node` in `graph/runtime_graph.rs` is the one place that lists them all.

**`resource_store.rs` in `graph/` vs `gpu/`.** It's a field of `RuntimeGraph`, built from `RuntimeGraphDesc::resources` and indexed per-node — a graph-level registry of resources shared across frames. Its only current `Resource` variant wraps a GPU `PingPongTexture`, which argued for `gpu/`, but the `enum` exists precisely to grow (future non-GPU persistent resources). `graph/` stays correct as it grows; `gpu/` would be wrong the day a CPU/Python resource is added. The `PingPongTexture` dependency is just an import, not a reason to live in `gpu/`.

**`io/` and `image/` groupings rejected.** An `io/` folder (midi, ndi, output, render_loop, ndi_ffi) is a grab-bag: MIDI input, NDI output, surface blitting, and a render thread share only "touches the outside world," and the folder could only honestly be named `io` or `misc`. An `image/` folder would rename the heavily-referenced `image_data.rs` to `data.rs` (contentless) and create a `crate::image` module sitting next to the external `image` decoding crate — a readability hazard for no real gain. Both deferred; `midi.rs`, `render_loop.rs`, `output.rs`, `image_data.rs`, `image_library.rs` stay flat. `ndi/` (just `mod.rs` + the raw-FFI `ffi.rs` it hides) was kept because it's a genuine small-API-over-impl-detail cluster.

**`Volume` -> `AudioVolume` rename.** The audio RMS node was named `Volume`, which would clash with future volumetric/cloud rendering. Renamed only the un-namespaced names (`RuntimeNodeDesc::AudioVolume`, `RtnAudioVolume`, `RtnAudioVolumeDesc`). Left `AudioNodeKind::Volume` alone — it's already scoped under `AudioNodeKind`, so `AudioNodeKind::AudioVolume` would stutter. The node has no standalone menu entry (it's generated from ISF audio inputs with `MAX=1`), so the rename's user-facing footprint is just internal labels.
