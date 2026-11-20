⚠ HDR?

They are identified as strings (and case doesn't matter, to avoid confusion between OkLAB, OkLab etc. (by default we should use all lower case as a convention))

Blur Node has a Color Space param that controls the color space of the input image. And also Alpha Space

"RGB" split will now be able to choose it's color space! 🥳

- [ ] Textures containing [[SDF]] data ([[JFA (Jump-Flooding Algorithm)]]) should have a "SDF" color space so we can check it and know what it contains, and would also have conversion to RGB for visualization
- [ ] Same for normal maps, we could have a color space indicating how the normals are encoded
- Exposure as an opt-in UiNode on display colours and light alike, not a tonemap parameter: [[Exposure]]
