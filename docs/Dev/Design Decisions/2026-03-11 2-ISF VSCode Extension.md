# ISF VSCode Extension

**Date:** 2026-03-11

## Context

ISF shaders (`.fs`/`.vs`) embed a JSON metadata block inside a `/*{...}*/` comment, followed by GLSL code. Without a dedicated extension, VSCode:
- Applies wrong formatters that corrupt the JSON header
- Reports false "undeclared variable" errors for ISF builtins (`RENDERSIZE`, `TIME`, etc.)
- Provides no autocomplete or schema validation for the JSON header

The extension lives at `src-apps/vscode-isf/` for now and will move to its own repo when ready to publish.

---

## Key Decisions

### Language definition with no automatic file associations

The extension defines an `isf` language but registers **no file extension mappings**. The workspace `.vscode/settings.json` adds:
```json
"files.associations": { "*.fs": "isf", "*.vs": "isf" }
```

**Alternative considered:** hardcode `.fs` → `isf` in the extension's `package.json`.
Rejected because `.fs` is ambiguous (could be F# or plain GLSL in other projects). Keeping the association in the workspace makes it a per-project opt-in.

---

### Virtual document pattern — reuse existing language servers

The extension creates in-memory virtual documents for each embedded language region and routes them to the existing language servers:

```
foo.fs (isf language)
  ├── /*{ ... }*/  → isf-json://path.isf.json  → JSON language server (+ ISF schema)
  └── GLSL body    → isf-glsl://path.isf.glsl  → GLSL language server (+ ISF preamble)
```

Diagnostics from virtual docs are remapped back to the real file positions. Completions and hover requests on the real file are forwarded to the appropriate virtual doc and results mapped back.

**Alternatives considered:**
- Write a full custom language server — much more work, and duplicates what JSON/GLSL LSPs already do well.
- Use only TextMate grammar (syntax highlighting only) — doesn't get you JSON schema validation or GLSL diagnostics.

**Note for future:** the same virtual-document infrastructure can replace `hediet.hediet-power-tools` for other multi-language files in this project.

---

### URI suffix trick for automatic language ID assignment

Virtual URIs use a file extension suffix: `isf-json://path/to/file.fs.isf.json` and `isf-glsl://path/to/file.fs.isf.glsl`.

The `.json` / `.glsl` suffix causes VSCode to assign the correct `languageId` automatically, so the JSON and GLSL language servers pick up the virtual documents without extra configuration.

**Alternative considered:** call `vscode.languages.setTextDocumentLanguage(doc, 'json')` after opening the virtual document — works but introduces a race condition and is less clean.

---

### Column-preserving JSON extraction trick

When extracting the JSON header for the virtual document, `/*` on the first line is replaced with two spaces (same width) rather than being stripped. This means virtual column C on any line always maps to real column C — no column offset arithmetic needed.

```
Real line:    /*{  "ISFVSN": "2",
Virtual line:   {  "ISFVSN": "2",   ← /* replaced with spaces, columns identical
```

---

### `$schema` injection on line 0 (no line shift)

The ISF JSON schema is applied by injecting `"$schema": "..."` into the first line of the virtual JSON document (appended to `{` on line 0). Since the `/*{` line never has user content on it, no column offsets or line number shifts result.

**Alternative considered:** inject `$schema` as a new line 1 — requires tracking a ±1 line offset in all position mappings.

**Alternative considered:** use `contributes.jsonValidation` in `package.json` with a custom scheme pattern — uncertain if VSCode supports custom URI schemes in `jsonValidation.fileMatch`.

---

### Test case JSON schema uses `json5.schemas` (not `json.schemas`)

Test case files (`src-apps/tests/res/**/*.json5`) are JSON5 format, handled by the `BlueGlassBlock.better-json5` extension. The schema is wired up via `json5.schemas` in `.vscode/settings.json`, not `json.schemas` (which is only processed by the built-in JSON language server and ignores `.json5` files).

---

## Implementation Status

**Phase 1 (done):** extension scaffold, TextMate grammar, formatter disabled for `isf` language, workspace settings, F5 launch config.

**Phases 2–4 (infrastructure written, wiring pending):**
- `src/isf-parser.ts` — parses ISF files into `IsfRegions` (JSON + GLSL), bidirectional position mapping
- `src/virtual-document-provider.ts` — `IsfVirtualDocumentProvider` for both schemes
- `src/diagnostics-remapper.ts` — `DiagnosticsRemapper` listens to `onDidChangeDiagnostics`, remaps virtual → real
- `src/language-features.ts` — `IsfCompletionProvider` + `IsfHoverProvider` delegate to JSON virtual doc
- `src/extension.ts` — still has Phase 1 stub; needs to be updated to wire up all the above

---

## Notes for Later

- **Completions/hover for GLSL region** — `language-features.ts` currently only delegates JSON completions. A GLSL completion delegator (Phase 4 GLSL) could be added later.
- **GLSL diagnostics** — only work if the user has a GLSL extension installed that registers a language server for `languageId === 'glsl'`. The extension degrades gracefully if none is present.
- **Publish to Marketplace** — move to separate repo, add `LICENSE`, `README`, icon, publisher ID.
- **`hediet.hediet-power-tools` replacement** — the virtual document infrastructure here is the general pattern needed. When ready, extract into a reusable "embedded language" helper and build additional language definitions on top.
- **ISF v1 `vv_FragNormCoord`** — already handled in the GLSL preamble via `#define vv_FragNormCoord isf_FragNormCoord`.
