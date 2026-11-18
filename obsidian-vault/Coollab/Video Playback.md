---
tags:
  - Externalisable
  - Makes_users_happy
---

- Video frames are decoded and carried through the graph at the video's native resolution; only the root's fit to the [[Render Size]] downscales it (`253-Root Fitted to the Render Size.md`). Could be worthwhile to downscale the decoded frames *earlier* to avoid carrying oversized frame data - but only as a deliberate user choice, or a [[Compiler]] optimization confident it won't degrade visuals (e.g. final output much smaller than the source). See [[Reduce the render size of any runtime node]]. ([[Performance]])
- Resurrect the video player before porting it to the [[Web]]: the ffmpeg decoder (`runtime/src/operations/op_video_player/ffmpeg.rs`) is a buggy, untested prototype and deserves a dedicated pass. Until then the op fails with `unsupported_in_browser!` on wasm
	- Native snapshot tests first, on VP9/WebM clips (open-source Chromium has no H.264, so the same clips serve the browser run later), with pinned frames / times
	- A decoder trait returning `ImageData`: ffmpeg gives `ImageData::from_cpu`, the browser backend `ImageData::from_gpu`, and consumers convert lazily as they already do
	- Browser backend: an `HTMLVideoElement` copied onto the GPU with `queue.copy_external_image_to_texture` (hardware decode, no CPU copy). WebCodecs + a demuxer instead if the timeline needs frame accuracy
	- Snapshot tests in the browser: the native `tests` app drives headless Chrome, a wasm `render(test, variant, frame, inputs) -> PNG` gets its input bytes in the call (a video becomes a Blob URL), and the result is compared against the same references (SSIM). Needs the test definitions separated from their fs reads, and a spike for WebGPU on SwiftShader / lavapipe in CI. Expect real differences in the YUV matrix / range and the time-to-frame mapping - catching those is the point
- Bundle FFmpeg on every platform before video comes back in releases: an LGPL build, the dylibs/`.so`s shipped with an rpath fix-up, the macOS ones signed too. Then turn `runtime`'s `video` feature back on by default (it is opt-in since `201-Cross-Platform Release Builds.md`).
