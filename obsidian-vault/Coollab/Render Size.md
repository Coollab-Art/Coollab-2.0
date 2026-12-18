The root graph a driver renders brings its own image to the render size it gives (`compiler::compile_root`): a colour image read over the frame as any node reads it (`356-Root Read Over the Frame.md`), any other fitted (`253-Root Fitted to the Render Size.md`); `Runtime::render` returns the output as it is. A scene placed in a graph keeps its own size (an image file its native resolution) until it reaches the root.

- See also [[Reduce the render size of any runtime node]] for the user-facing feature of lowering the render size of individual nodes to trade quality for speed.

## Deferred to the Sizes plan

What section F of the Slots plan described, which nothing consumes yet (`253-Root Fitted to the Render Size.md`):
- [ ] A `render_size` per output (`for_outputs`), for a scene with several image outputs: today a scene has one output, and `InputPin::plays` compares roles exactly (`TODO(Slots)` there), so a render size `for` some outputs would match nothing
- [ ] Scenes with several outputs: codegen refuses a graph with more than one (`TODO(Slots)` in `codegen_function`)
- [ ] Size promises on outputs (`exact`, `scaled`, `free`), so the root's fit is planned only where a `free` output meets a sized demand, and a UI knows where to show a fit control
- [ ] The fit policy chosen by the driver (an export option, two screens of different aspects) or on a wire, instead of the compiler's constant `Fit` + `Linear`
- [ ] `slow_to_resize` on an image input: commit a size change on release
- [ ] The `input_size` and `duration` queries

## Aspect ratio

- A "Render Aspect Ratio Input" UiNode for graphs, as Bricks can read it (`role: "render_aspect_ratio"`, `374-Render Size in Bricks.md`)? It would store `InheritedRole::RenderAspectRatio` in projects (`InheritedInputDeclaration`), which older builds can't read: a `DOCUMENT_FORMAT` bump. Today a graph reads the Render Size Input and divides
