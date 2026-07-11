⚠ HDR?

They are identified as strings (and case doesn't matter, to avoid confusion between OkLAB, OkLab etc. (by default we should use all lower case as a convention))

Blur Node has a Color Space param that controls the color space of the input image. And also Alpha Space

"RGB" split will now be able to choose it's color space! 🥳

- [ ] Textures containing [[SDF]] data ([[JFA (Jump-Flooding Algorithm)]]) should have a "SDF" color space so we can check it and know what it contains, and would also have conversion to RGB for visualization
- [ ] Same for normal maps, we could have a color space indicating how the normals are encoded
- [[Image Data]] shouldn't force a `ColorSpace` onto raw/non-color formats. R32Float audio textures (from `IrnMultiChannelBufferToImage`, see [111-Audio as Image Node](../../post-mortems/111-Audio%20as%20Image%20Node.md)) aren't color data, but `ImageData::from_gpu` requires a `ColorSpace`; the op passes `LinearRgb` as least-wrong (flagged `TODO(Image)`). Fix: let `ImageData` carry raw/non-color formats without asserting a color space (optional `ColorSpace`, or an explicit "raw/non-color" variant - same family as the SDF/normal-map cases above). Ties into the "per-node color space tracking" and "`ColorSpace` location" followups below - this whole model wants a consolidated rethink.

## Followups from [59-Surface Color Space Handling](../../post-mortems/59-Surface%20Color%20Space%20Handling.md)

- **Per-node color space tracking**: When we add nodes that work in linear space, `OpRenderPassDesc` should carry a `ColorSpace` field so the runtime can tag `ImageData` correctly and the blit can auto-detect instead of relying on a hardcoded `true`.
- **`ColorSpace` location**: Currently lives in `runtime::image_data`; should eventually move to `runtime_desc` so the compiler can set it on descriptors.
- **Loaded images**: Use `Rgba8UnormSrgb` which hardware-decodes to linear on read. If ISF shaders expect sRGB inputs, this is incorrect — but separate from surface display.