# ISF reference comparison

Renders our ISF test shaders through the **reference ISF implementation** ([interactive-shader-format-js](https://github.com/msfeldstein/interactive-shader-format-js), the library behind editor.isf.video) and writes PNGs named exactly like our snapshot references, so the test runner can diff the two.

**Use this rarely** - only when we genuinely don't know what the official ISF implementation does and reading its source hasn't settled it. It is an investigation tool for a specific question, not a check to run after changes: the normal safety net is `cargo run -p tests`, and reaching for this routinely would mean treating a port with known bugs (see below) as an oracle.

When it is the right tool, what it gives you is fidelity rather than regression: our snapshot refs only prove we render the same as *last time*, while this answers "do we render the same as ISF does".

Before running it, try reading the reference source instead - it is usually faster and always more authoritative. [VVISF-GL](https://github.com/mrRay/vvisf-gl) is the canonical implementation; `ISFDoc.cpp` holds the macro expansion and `ISFScene.cpp` the pass/render logic. Every behavioural question so far (`IMG_PIXEL` normalization, pass sizing, `FLOAT` buffers, what a single named pass does) was answered that way in minutes, and twice the answer was that the *web* port is wrong.

## Running it

```bash
npm install                      # once
npm run render                   # all ISF tests -> out/
node drive.mjs sample slit_scan  # or just a few, by test name
```

Then compare, by temporarily standing the reference renders in for ours. There is deliberately no `--refs` flag - `refs/` is the single source of truth (see `77-CI Tests and Release Builds.md`) - so the comparison borrows `refs/` and then puts our own renders back:

```bash
cp -r out/isf ../refs/                         # out/ mirrors refs/' isf/<group>/ layout
cd ../../..                                    # to src/
cargo run -p tests -- --kind isf               # every SSIM is now us vs the reference
cargo run -p tests -- --kind isf --update-refs # restore our renders
```

Every reported SSIM is then "us vs the reference implementation". Tests the harness skipped keep their own refs and so pass trivially - read its printed skip list to know what wasn't actually compared.

Restore with `--update-refs`, **not** with git. Renders are deterministic on a given machine, so regenerating reproduces the refs byte-for-byte, and unlike `git checkout -- refs/` it can't silently roll back ref updates that are staged-but-uncommitted (which is exactly what happened the first time this workflow was tried). Do check `git diff --stat src/tests/refs` afterwards and confirm it shows only refs you meant to change.

Rendering uses headless Chromium via puppeteer with SwiftShader (a conformant software rasterizer, so no vendor sampling quirks), `TIME`/`DATE`/`FRAMEINDEX` locked to the same values the Rust runner uses, and every image input fed our `isf_test_image.png` - except a transition's "to" image (its `endImage`), which gets `test-images/test_pattern_horizontal.png` so that a transition has two distinguishable images to blend. `testImageFor` in `drive.mjs` and `test_image_for` in `src/isf_tests/mod.rs` must agree on that mapping.

## Read the results carefully

The web implementation is **not** authoritative. Known bugs are documented in `guidelines/testing.md` (under the ISF snapshot-tests rule) and `132-Texture Sampling and VVISF Parity.md`. The most important one is fixed *inside this tool*: the library expands ISF image macros with a lazy regex plus a comma split, which silently mangles `IMG_PIXEL(img, vec2(a, b))`, so `harness.html` pre-expands those macros with balanced-paren parsing before the library sees them. Several other library defects are worked around there too (missing float-texture extensions, a `bindTexture(null)` that clobbers input bindings, uninitialised pass buffers on frame 0, a never-cleared canvas), each with a comment saying why.

So a divergence means "look into this", not "we are wrong". When the two disagree and the cause isn't obvious, check the desktop implementation's source ([VVISF-GL](https://github.com/mrRay/vvisf-gl)) - it is the canonical one, and reading `ISFDoc.cpp` / `ISFScene.cpp` has settled every question so far without building anything.

**Not comparable here** (skipped with a reason printed): shaders using `uint`/bit operations, which GLSL ES 1.00 has none of - that includes our integer-hash determinism shaders - plus audio inputs, TIFF imports, `texture2DRect`, `texelFetch` and `textureGather`. Only a desktop VVISF harness could cover those.

A shader can also fail to *compile* in the harness while being perfectly valid for us, and that is reported as a failure rather than a skip because it isn't detectable up front. GLSL ES 1.00 does no implicit int-to-float conversion, so a mixed-type expression on a float uniform (`bars - 1`, in `transition/doom_screen`) is an error there and fine everywhere else. Read a `GLSL: ERROR` line as "not comparable", not as a defect on our side.
