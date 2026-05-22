- [ ] For [[Snapshot Tests]], use an audio file as input to get some actual audio data and ensure it works correctly. Currently we use the mic and so we get silence
- [ ] In device selection, option to use the default device (which should be the selected option by default)
- [ ] What about when sharing the RuntimeGraphDesc? We shouldn't hardcode the id of the audio device of the user in there (but it's handy to have it saved when a user reopens their project they expect it to use the same devices). Maybe if we detect non-existing devices we open a UI where user can remap to new devices?
- [ ] Have a default music? (similar to the default image and default video)

## Followups from [56-ISF Audio](../../post-mortems/56-ISF%20Audio.md)

- **Audio library** (like `ImageLibrary`) for deduplication when multiple ISF inputs share a source.
- **Audio from files** — the `RtnAudioInput` node name is deliberately source-agnostic.
- Make sure multibuffer data is cheap to copy (or at least reuse buffer/memory nicely).
- Test with 2-channel audio — the audio.fs shader should show both waveforms.