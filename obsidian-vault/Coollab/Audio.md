- [ ] For [[Snapshot Tests]], use an audio file as input to get some actual audio data and ensure it works correctly. Currently we use the mic and so we get silence
- [ ] In device selection, option to use the default device (which should be the selected option by default)
- [ ] What about when sharing the Function? We shouldn't hardcode the id of the audio device of the user in there (but it's handy to have it saved when a user reopens their project they expect it to use the same devices). Maybe if we detect non-existing devices we open a UI where user can remap to new devices?
- [ ] Have a default music? (similar to the default image and default video)

## Analysis

- [Kick / snare detection based on frequency?](https://discord.com/channels/1175574986619109457/1456480492173004914/1456480492173004914)
- Define windows on the fft and get one "average" for each window, like in [[Posh Brolly]] : ![[Pasted image 20260622100603.png]]
- ARE (de sarv) (audio reaction engine)
## Followups from [56-ISF Audio](../../post-mortems/56-ISF%20Audio.md)

- **Audio library** for deduplication when multiple ISF inputs share a source.
- **Audio from files** - a scene reads the audio role whatever its source: the driver fills it from a device or a file alike.
- Make sure multibuffer data is cheap to copy (or at least reuse buffer/memory nicely).
- Test with 2-channel audio - the audio.fs shader should show both waveforms.