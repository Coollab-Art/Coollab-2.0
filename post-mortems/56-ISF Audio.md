# ISF Audio

*2026 April 3*

The ISF spec defines `audio` and `audioFFT` input types for passing audio data to shaders as textures.

## Library Choices

### Audio Capture

| Option    | Pros                                                                                                   | Cons                                                                                                                           | Verdict  |
| --------- | ------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------ | -------- |
| **cpal**  | De facto Rust standard (3.6k stars), pure Rust, callback-based, full device enumeration, all platforms | Low-level: you manage buffers yourself                                                                                         | Chosen   |
| **rodio** | Higher-level API                                                                                       | Built on cpal, primarily for *playback*. Recording (aka capturing) is secondary and less mature. Adds codec deps we don't need | Rejected |
| **cubeb** | Used in Firefox                                                                                        | Smaller community, some backends need C++                                                                                      | Rejected |

### FFT

| Option                      | Pros                                                                                           | Cons                                                                          | Verdict  |
| --------------------------- | ---------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------- | -------- |
| **realfft** (wraps rustfft) | Pure Rust, ~2x faster than rustfft for real-valued signals (our case), takes `&[f32]` directly | Extra dep on top of rustfft                                                   | Chosen   |
| **rustfft**                 | Pure Rust, AVX SIMD, large community                                                           | Must wrap samples in `Complex{re, im:0}`, ~2x more work for real-only signals | Rejected |
| **spectrum-analyzer**       | Batteries-included (windowing + magnitude)                                                     | Uses microfft (power-of-2 sizes only), less flexible                          | Rejected |
| **FFTW bindings**           | Gold standard performance                                                                      | Requires C library, bindings stale since 2023                                 | Rejected |

## Texture Dimensions

| Option                                           | Pros                                                                                 | Cons                                                    | Verdict  |
| ------------------------------------------------ | ------------------------------------------------------------------------------------ | ------------------------------------------------------- | -------- |
| **2D textures** (width=samples, height=channels) | Zero changes to TexturePool/bind groups, ISF spec describes audio as "images" anyway | Slightly wasteful (multichannel audio uses rows)        | Chosen   |
| **1D textures**                                  |                                                                                      | We actually need a 2D texture to store all the channels | Rejected |

## Node Architecture: Modular Composable Nodes

We use separate composable nodes instead of a monolithic "AudioTexture" node:

- ~~`RtnAudioInput` -- reads raw audio samples, downsamples to the requested output count~~ The audio is the inherited role `Audio` its driver fills, read through `HirAudioWindow` (the last samples of each channel) and averaged down to the requested count by `HirDownsample` (`364-Audio Role and Devices.md`).
- `RtnFFT` -- operates on single-channel `Buffer`, applies Hann window + real FFT, max-downsamples to output count. ~~Wrapped in `PerChannel` for multi-channel data (see `57-PerChannel Decorator Node.md`).~~ Run on each column of the audio Table by `DtnForEachColumn`, unrolled when compiling (`255-Bundles Erased at Codegen.md`).
- `RtnVolume` -- computes RMS volume of a single-channel `Buffer`, outputs `FloatNumber`. See `61-Volume Node and FloatNumber.md`.

Graph for `"audio"` input with `MAX>1`: `AudioInput` -> binds as texture.
~~Graph for `"audio"` input with `MAX=1`: `AudioInput` -> `PerChannel(Volume)` -> binds as texture.~~
~~Graph for `"audioFFT"` input: `AudioInput` -> `PerChannel(FFT)` -> binds as texture.~~
Graph for `"audio"` input with `MAX=1`: `AudioInput` -> `ForEachColumn(Volume)` -> `ColumnsToImage` -> binds as texture; for `"audioFFT"`, `ForEachColumn(FFT)` in its place (`255-Bundles Erased at Codegen.md`).

~~Each audio input gets its own `AudioInput` node (no sharing at the graph level).~~ All the audio inputs of an ISF read one value of the audio role, as VVISF's do (`364-Audio Role and Devices.md`).

## Downsampling Strategy (from VVISFKit Reference Implementation)

We checked the VVISFKit source code (`mrRay/vvopensource` on GitHub, `AudioController.m`) to understand how the reference ISF host handles audio downsampling. The strategies differ between audio and audioFFT:

### Audio waveform: average

When MAX < native sample count, the reference implementation averages groups of consecutive samples. This is a simple arithmetic mean (not absolute values, not RMS, so it will not produce the volume when MAX==1, unlike what the spec says).

### AudioFFT: max

When MAX < native FFT bin count, the reference implementation takes the **max** of each group of consecutive FFT magnitude bins. The source code even comments `"this is actually a max, not an average..."`. This preserves frequency peaks that would be attenuated by averaging.

### Why different strategies?

- **Averaging** makes sense for waveforms: it preserves overall amplitude/energy and gives a smooth lower-resolution waveform.
- **Max** makes sense for FFT: you don't want to lose a strong frequency peak because it got averaged with its quiet neighbors.
For audioFFT, the `AudioInput` node passes the full input window to the FFT (no downsampling). The FFT node max-downsamples its output to `output_sample_count`.

## ISF-Specific Transforms in Shader Code, Not Runtime

Raw audio samples (in [-1, 1]) need to be centered around 0.5 and replicated across RGBA for ISF shaders. This is **not** done in the runtime - ~~`MultiChannelBufferData`~~ `OpColumnsToImage` (`255-Bundles Erased at Codegen.md`) uploads raw `R32Float` values. ~~Instead, the ISF compiler generates audio-specific sampling functions:~~

- ~~**Waveform** (`add_texture_2d_audio_waveform`): reads `.r`, applies `* 0.5 + 0.5`, returns `vec4(v, v, v, 1.0)`~~
- ~~**FFT** (`add_texture_2d_audio_fft`): reads `.r`, returns `vec4(v, v, v, 1.0)` (no centering)~~

Instead, the ISF importer converts the samples once, in its graph: a function of them (`* 0.5 + 0.5` for a waveform, FFT and volume as they are, replicated to an opaque grey) stored at the audio's sample count, which every read of the shader reads, raw reads included (`add_audio_images_read_as_colors`, `343-ISF Captured Textures.md`).

This keeps the runtime generic and ISF-free.

## Device Change Handling

~~cpal has no device change notification API (open issue since 2020).~~ Since cpal 0.18 (bumped 2026-10-09) it has `ErrorKind::DeviceChanged`, WASAPI and CoreAudio default streams reroute on their own when the system default changes, and ALSA/PipeWire report a disconnect - but WASAPI's `DeviceChanged` reporting was added, removed and re-added across 0.18.x, so we don't rely on it yet. Our approach:

- cpal's error callback sets an `AtomicBool` flag on ~~`StreamError::DeviceNotAvailable`~~ `ErrorKind::DeviceNotAvailable` (cpal 0.18)
- ~~`maybe_reconnect()` only acts when `device_lost` is set; it tries to reconnect to the **same device** (by ID), not the default. This respects the user's device selection.~~ A periodic task in `control` (`WatchAudioInput`) drops a capture whose stream stopped, for any reason, and opens the device chosen again each second; ~~devices are chosen by name~~ a device is chosen by its cpal `DeviceId`, else by its name, the only key a choice 2.0.0-alpha.4 saved has (`AudioInputChoice`, the machine settings' migration to version 2).

## Audio Device Selection

~~The user can select an audio device via the editor UI. The Runtime provides `set_audio_device()` which only has effect if the current graph needs audio (a capture is active).~~ The user selects the device in the editor's Audio window, stored per machine (`MachineSettings.audio_input`), and `control::Devices` opens it - the Runtime reads no device.

## Lazy activation

~~`AudioCapture` is only created when `set_runtime_graph()` receives a graph containing `AudioInput` nodes (search recursive through Switcher subgraphs).~~ The editor keeps the input open (`Devices::keep_audio_open`) while the preview's simulation reads the audio role, or the Audio window's level meter is shown. When nothing reads it, the capture is dropped - no idle microphone access.

## Device Name Display

~~On Windows, cpal's `DeviceDescription::name()` returns generic names like "Microphone". The actual product name (e.g. "Microphone (G433 Gaming Headset)") is in the `extended` field, from Windows' `DEVPKEY_Device_FriendlyName`. We prefer `extended().first()` when available, falling back to `description.to_string()`. This works on all platforms: macOS and Linux already return good names in `name()`.~~ Since cpal 0.18 (bumped 2026-10-09), WASAPI fills `name()` from `DEVPKEY_Device_FriendlyName` itself, so we just display `description.to_string()` on every platform.
