# ISF VSCode Extension (`src-apps/vscode-isf/`)

A VSCode extension providing IDE support for ISF (Interactive Shader Format) shader files.

See `2026-03-11 2-ISF VSCode Extension.md` for architecture decisions and design rationale.

## What ISF files look like

ISF files (`.fs` / `.vs`) contain two embedded languages:

```
/*{
  "ISFVSN": "2",
  "INPUTS": [...]
}*/

void main() {
  gl_FragColor = vec4(RENDERSIZE, 0.0, 1.0);
}
```

The `/*{...}*/` block is a JSON metadata header. Everything after is GLSL.

## Extension structure

```
src-apps/vscode-isf/
├── package.json                  Language definition (isf), grammar, formatter config
├── language-configuration.json   Bracket pairs, comment config
├── syntaxes/
│   └── isf.tmLanguage.json       TextMate grammar — marks JSON header and GLSL body
├── schemas/
│   └── isf-header.schema.json    JSON Schema for the ISF /*{...}*/ header
├── glsl/
│   └── isf-preamble.glsl         ISF builtin declarations injected before GLSL body
└── src/
    ├── extension.ts              Entry point
    ├── isf-parser.ts             Region extraction + bidirectional position mapping
    ├── virtual-document-provider.ts  TextDocumentContentProvider for both schemes
    ├── diagnostics-remapper.ts   Remaps virtual doc diagnostics to the real ISF file
    └── language-features.ts      CompletionItemProvider + HoverProvider (JSON region)
```

## How it works

The extension creates two virtual documents per open ISF file and routes them to existing language servers:

- `isf-json://path/to/file.fs.isf.json` → JSON language server, with `$schema` injected pointing at `isf-header.schema.json`
- `isf-glsl://path/to/file.fs.isf.glsl` → GLSL language server, with `isf-preamble.glsl` prepended

Diagnostics fired by the language servers on virtual URIs are intercepted via `vscode.languages.onDidChangeDiagnostics` and remapped to the real file using `DiagnosticsRemapper`. Completions and hover in the JSON region are forwarded to the virtual JSON document via `vscode.commands.executeCommand`.

### Position mapping

`isf-parser.ts` handles bidirectional position mapping between real and virtual coordinates:

- **JSON region:** `/*` is replaced with two spaces in the virtual content, preserving column positions exactly. Virtual (line V, col C) → real (headerStart + V, col C) with no column adjustment needed.
- **GLSL region:** the preamble is prepended. Virtual line V → real line (glslStart + V − preambleLineCount) if V ≥ preambleLineCount, else null (preamble has no real counterpart).

### ISF builtins (`glsl/isf-preamble.glsl`)

The preamble declares all ISF implicit uniforms so the GLSL language server doesn't report false "undeclared variable" errors:
- `RENDERSIZE` (vec2), `TIME` (float), `TIMEDELTA` (float), `FRAMEINDEX` (int), `DATE` (vec4)
- `PASSINDEX` (#define), `isf_FragNormCoord` (vec2), `gl_FragColor` (out vec4)
- `IMG_THIS_PIXEL`, `IMG_PIXEL`, `IMG_NORM_PIXEL`, `IMG_THIS_NORM_PIXEL`, `IMG_SIZE` (#define stubs)

## Workspace integration

`.vscode/settings.json` wires file associations and suppresses the old `EdwardTaylor.isf-support` extension:
```json
"files.associations": { "*.fs": "isf", "*.vs": "isf" }
```

Press **F5** from the Coollab workspace to launch the Extension Development Host for testing.

## Current status

Phase 1 (syntax highlighting, formatter disabled) is complete and working. The infrastructure for Phases 2–4 (virtual document providers, diagnostics remapper, completion/hover providers) is written but `extension.ts` still has the Phase 1 stub — wiring is the remaining step.
