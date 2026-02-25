## wgpu

- ✅ Safety: if we let users write custom nodes, and have others install them, we must make sure that they do not contain any malware. wgpu guarantees that any gpu operations users might request will never cause undefined behaviour which could lead to exploits.
- ✅ Compatibility: most Rust rendering libraries are based on wgpu (bevy, most text renderers, etc.)
- ✅ Runs on the web. This is not a big deal, but some people wanted to have a background of their website animated with Coollab. A webpage is also the easiest way to integrate into OBS.
- ✅ Supports both WGSL, GLSL and SPIR-V
- ✅ Great ecosystem of libraries that integrate nicely: [text renderer](https://github.com/grovesNL/glyphon), [pbr renderer](https://github.com/tedsta/wgpu-pbr) (or https://github.com/BVE-Reborn/rend3), etc. (this might be true of other apis as well, e.g. Vulkan)
- ❌ Spout / Syphon. wgpu does not let you access the underlying Dx12 / Metal texture handles, so you can't share them via Spout / Syphon. We will have to figure out a workaround at some point.
- ❌ Acquiring the next swapchain texture blocks the main thread. This is annoying when having multiple windows at different refresh rates. Vulkan would allow us to be more flexible with that.

## Vulkan

- ✅ More control over synchronization
- ❌ Doesn't work with Spout either

## OpenGL

- ✅ Spout / Syphon
- ❌ Compute shaders not supported on MacOS
- ❌ Legacy API getting less and less support
- ❌ Need to write custom wrappers for every type to provide RAII