Or we could even export to a whole [[IrGraph and OpList|IrGraph]] (all MIDI nodes become input variable, the multi-select node becomes a proper OpSwitcher, the image node becomes a OpLoadImage, etc. To know the v1 node type, we can just read the name and hardcode it, it's temporary code anyways)

- test if node detection by name still works when we rename an instance of the node
- make a quick pass on the glsl and strip unused functions
- properly blend to black if we have alpha in image
- test caching node

Maybe supplanted by a [[mod]] export ?

## Implementation status (in v1 launcher)

Code lives in `C:\Dev\Coollab Launcher\Coollab\src\ISFExport\` (ISFMetadata, ISFCodeGen, ISFExport). UI button in App.cpp export_menu().

- Current blocker: `gen_desired_function_implementation` (type conversion via the [[Conversion Graph]]) recursively calls the original `gen_desired_function`, bypassing the ISF handlers. Nodes reached through conversion (MIDI, Image, etc.) get `uniform` declarations instead of ISF inputs/constants.
- Agreed fix: copy `gen_desired_function_implementation` + helpers into ISFCodeGen.cpp and redirect all `gen_desired_function` calls to `isf_gen_desired_function`. The v1 codebase isn't maintained, so copy-paste is fine here.

Decisions taken:

- Input Number/MIDI/OSC -> ISF INPUT ; other node params -> hardcoded constants
- Input Integer -> ISF float (not long ; long is for enums only)
- Select nodes -> warning but export still works
- Camera2D: bake transform/view matrices ; Camera3D: bake view matrix + compute projection from RENDERSIZE
- Dead code elimination: attempted but disabled (too fragile with gradient functions, short struct names)
- Color space: ISF outputs sRGB, the v2 pipeline may double-encode - separate fix needed

v2-side fixes that were needed to load the exported files: naga 8MB stack thread, `env!("CARGO_MANIFEST_DIR")`, `inline` on glsl_type template specializations.