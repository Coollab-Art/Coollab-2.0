- [ ] Have a default music? (similar to the default image and default video)

## Analysis

- [Kick / snare detection based on frequency?](https://discord.com/channels/1175574986619109457/1456480492173004914/1456480492173004914)
- ARE (de sarv) (audio reaction engine)
- A "Mix / Left / Right" choice on an analysis UiNode (Audio Levels, Spectrum, Waveform): it only picks which of the role's columns its `HirDownmix` averages (`364-Audio Role and Devices.md`).
## Followups from [56-ISF Audio](../../post-mortems/56-ISF%20Audio.md)

- Make sure multibuffer data is cheap to copy (or at least reuse buffer/memory nicely).

## Sources

- Several devices at once: root audio Input UiNodes, each mapped in an Audio panel to a device and its channels - also how a scene hears specific channels of a many-input interface, the role being fixed stereo. Needs named entry inputs carrying a Table (`364-Audio Role and Devices.md`).
- An Audio File scene, so a scene hears a file of its own (a per-scene override of the audio role) while the others hear the project's source. The history its readers need would reach it as a bake's region does (a compile pass over its readers, as `insert_bakes`); hearing it beside the project's source needs a mixer.
	- A Switcher scene fed a file needs the Audio File scene, deferred; it would read the scene's own clock, so Resume mode resumes the song ([[Image Switcher (Launchpad Node)]]).
- Latency: what is heard lags what the output stream was given by its buffer, and the analysis is offset by the stream's reported latency only, best effort. Measure what a real device's report is worth?
- Importing the project's audio file always copies it into the project: no Move / Link choice for a big file (the auto-copy size setting in [[Roadmap Dev]]).

## Design friction

- A seek and the output callback both write the playback's position (`control`'s `PlaybackShared`): the callback moves it with a compare-and-swap from the position it read at its start, so a seek landing meanwhile wins. A position only the callback writes, a seek being a request it applies at its next call, would need no race reasoning.
