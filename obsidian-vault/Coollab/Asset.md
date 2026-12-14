A file the project holds (`AssetId`, the editor's document), copied in by `BringInAssetFiles`. Related: [[Serialization]], [[Embedded Assets Library]].

## Design friction

- An asset has no name for its file: a stored copy is named after its `AssetId`, so the name the user picked is lost. The project's audio source had to keep it beside the asset (`AudioSource::File { name, .. }`) to show which song plays. A name on the asset itself, which every holder reads?
- Nothing tells a reader when an asset's copy into the project has landed: the playback of the project's audio file reads the compile's own bookkeeping (`EditorState::bringing_in_assets` / `brought_in_assets`, in `editor_state/audio_source.rs`) to wait for it, else it opened a missing file and flashed "could not play the audio file" for a second on every import. A state of the asset (copying, landed) any reader asks?
