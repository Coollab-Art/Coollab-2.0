# Volume Node and FloatNumber Data Type

*2026 April 7*

## Context

ISF audio inputs with `MAX=1` should produce the audio volume (a single value representing loudness). The existing downsampling (arithmetic mean) produces near-zero values since audio waveforms oscillate around zero. We need to compute RMS (Root Mean Square) instead.

## Decisions

### New `RuntimeData::FloatNumber(f32)` variant

Volume is a scalar, not a buffer. We added `FloatNumber` as a new `RuntimeData` variant rather than returning a single-element `Buffer(vec![rms])`.

**Why not `Buffer(vec![rms])`:** Semantically a volume is a single number, not a buffer. Having a dedicated type makes the intent clear. Future uses (e.g. sending volume as a uniform instead of a texture) benefit from the type distinction.

### Volume as a separate RuntimeNode wrapped in PerChannel

~~Follows the same pattern as FFT: `AudioInput -> PerChannel(Volume) -> texture`.~~ Follows the same pattern as FFT, run on each column of the audio Table: `AudioInput -> ForEachColumn(Volume) -> ColumnsToImage -> texture` (`255-Bundles Erased at Codegen.md`).

**Why not special-case inside `RtnAudioInput`:** Keeps AudioInput simple (capture + optional downsampling). Volume is a distinct operation. ~~PerChannel handles multi-channel automatically.~~ `DtnForEachColumn` handles multi-channel, unrolled when compiling (`255-Bundles Erased at Codegen.md`).

### PerChannel accepts both Buffer and FloatNumber from inner nodes

~~`FloatNumber(value)` is converted to `vec![value]` when collecting per-channel results. This extends PerChannel without breaking existing FFT usage.~~ PerChannel is gone (`255-Bundles Erased at Codegen.md`): each channel's volume is a member of a Bundle, and `DtnColumnsToImage` takes a single Number as a row of one.

### Shader sampling: no centering for volume

Audio waveform sampling centers values around 0.5 (`* 0.5 + 0.5`) because raw waveforms oscillate in [-1, 1]. Volume (RMS) is already in [0, 1], so it uses the same raw sampling ~~function as FFT (renamed from `add_texture_2d_audio_fft` to `add_texture_2d_audio_raw`)~~ as FFT, now in the conversion the ISF importer stores once (`AudioNodeKind::to_unit_range_wgsl`, `343-ISF Captured Textures.md`).

### RMS formula

`sqrt(sum(x^2) / n)` - standard RMS, captures audio energy correctly unlike arithmetic mean which cancels out for oscillating signals.
