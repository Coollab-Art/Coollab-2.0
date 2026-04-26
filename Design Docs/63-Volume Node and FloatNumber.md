# Volume Node and FloatNumber Data Type

*2026-04-07*

## Context

ISF audio inputs with `MAX=1` should produce the audio volume (a single value representing loudness). The existing downsampling (arithmetic mean) produces near-zero values since audio waveforms oscillate around zero. We need to compute RMS (Root Mean Square) instead.

## Decisions

### New `RuntimeData::FloatNumber(f32)` variant

Volume is a scalar, not a buffer. We added `FloatNumber` as a new `RuntimeData` variant rather than returning a single-element `Buffer(vec![rms])`.

**Why not `Buffer(vec![rms])`:** Semantically a volume is a single number, not a buffer. Having a dedicated type makes the intent clear. Future uses (e.g. sending volume as a uniform instead of a texture) benefit from the type distinction.

### Volume as a separate RuntimeNode wrapped in PerChannel

Follows the same pattern as FFT: `AudioInput -> PerChannel(Volume) -> texture`.

**Why not special-case inside `RtnAudioInput`:** Keeps AudioInput simple (capture + optional downsampling). Volume is a distinct operation. PerChannel handles multi-channel automatically.

### PerChannel accepts both Buffer and FloatNumber from inner nodes

`FloatNumber(value)` is converted to `vec![value]` when collecting per-channel results. This extends PerChannel without breaking existing FFT usage.

### Shader sampling: no centering for volume

Audio waveform sampling centers values around 0.5 (`* 0.5 + 0.5`) because raw waveforms oscillate in [-1, 1]. Volume (RMS) is already in [0, 1], so it uses the same raw sampling function as FFT (renamed from `add_texture_2d_audio_fft` to `add_texture_2d_audio_raw`).

### RMS formula

`sqrt(sum(x^2) / n)` — standard RMS, captures audio energy correctly unlike arithmetic mean which cancels out for oscillating signals.

## Future work

- Uploading volume as a uniform buffer instead of a 1-pixel texture would be more efficient. The `FloatNumber` type enables this path without changing the Volume node itself.
