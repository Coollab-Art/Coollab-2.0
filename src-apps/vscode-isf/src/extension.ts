// See `2026-03-11 2-ISF VSCode Extension.md` for architecture rationale.
import * as vscode from 'vscode'
import * as fs from 'fs'
import { parseIsf, IsfRegions } from './isf-parser'
import { IsfCompletionProvider, IsfHoverProvider } from './language-features'
import { IsfFormattingProvider } from './formatter'
import { IsfJsonFeatures } from './json-features'
import { parseBuiltins, buildBuiltinMap, buildCompletionItems } from './isf-builtins'
import { ShadowFileManager } from './glsl-shadow-file'

const LANGUAGE_ID = 'isf'

export function activate(context: vscode.ExtensionContext): void {
    const jsonFeatures = new IsfJsonFeatures(context.asAbsolutePath('schemas/isf-header.schema.json'))

    // Parse ISF builtins from the preamble file (cached for the lifetime of the extension)
    const preamble = fs.readFileSync(context.asAbsolutePath('glsl/isf-preamble.glsl'), 'utf8')
    const builtins = parseBuiltins(preamble)
    const builtinCompletions = buildCompletionItems(builtins)
    const builtinMap = buildBuiltinMap(builtins)

    // Shadow file manager: maintains a real .glsl file per ISF document
    // so that any GLSL extension can provide full completions, hover, and diagnostics.
    const shadowManager = new ShadowFileManager(preamble)
    context.subscriptions.push({ dispose: () => shadowManager.dispose() })

    const regionCache = new Map<string, IsfRegions>()
    const jsonDiagnostics = vscode.languages.createDiagnosticCollection('isf-json')
    const glslDiagnostics = vscode.languages.createDiagnosticCollection('isf-glsl')

    // Debounce timers per document to avoid re-parsing mid-edit states
    const debounceTimers = new Map<string, ReturnType<typeof setTimeout>>()
    // Track which documents are currently being formatted to skip re-parsing during format application
    const formattingInFlight = new Set<string>()

    function handleDocument(doc: vscode.TextDocument): void {
        if (doc.languageId !== LANGUAGE_ID) return
        const regions = parseIsf(doc.getText())
        regionCache.set(doc.uri.toString(), regions)

        // Update the shadow file with preamble + per-file declarations + GLSL body.
        // Uses vscode.workspace.fs.writeFile which notifies the document model,
        // and ensures the shadow doc is open so the GLSL extension watches it.
        shadowManager.update(doc, regions)

        if (regions.json) {
            jsonFeatures.getDiagnostics(regions.json).then(diags => {
                jsonDiagnostics.set(doc.uri, diags)
            }, () => {})
        } else {
            jsonDiagnostics.set(doc.uri, [])
        }
    }

    function scheduleHandleDocument(doc: vscode.TextDocument): void {
        const key = doc.uri.toString()
        const existing = debounceTimers.get(key)
        if (existing) clearTimeout(existing)
        debounceTimers.set(key, setTimeout(() => {
            debounceTimers.delete(key)
            if (formattingInFlight.has(key)) return
            handleDocument(doc)
        }, 50))
    }

    context.subscriptions.push(
        jsonDiagnostics,
        glslDiagnostics,
        vscode.languages.registerCompletionItemProvider(
            LANGUAGE_ID,
            new IsfCompletionProvider(jsonFeatures, regionCache, builtinCompletions, shadowManager),
            '"', ':'
        ),
        vscode.languages.registerHoverProvider(
            LANGUAGE_ID,
            new IsfHoverProvider(jsonFeatures, regionCache, builtinMap, shadowManager),
        ),
        vscode.languages.registerDocumentFormattingEditProvider(
            LANGUAGE_ID,
            new IsfFormattingProvider(regionCache, formattingInFlight, shadowManager),
        ),
        vscode.workspace.onDidOpenTextDocument(doc => handleDocument(doc)),
        vscode.workspace.onDidChangeTextDocument(e => scheduleHandleDocument(e.document)),
        vscode.workspace.onDidCloseTextDocument(doc => {
            if (doc.languageId !== LANGUAGE_ID) return
            const key = doc.uri.toString()
            const timer = debounceTimers.get(key)
            if (timer) { clearTimeout(timer); debounceTimers.delete(key) }
            regionCache.delete(key)
            shadowManager.remove(key)
            jsonDiagnostics.delete(doc.uri)
            glslDiagnostics.delete(doc.uri)
        }),
        // Forward GLSL diagnostics from shadow files to real ISF files
        vscode.languages.onDidChangeDiagnostics(e => {
            for (const uri of e.uris) {
                const realUri = shadowManager.getRealUri(uri)
                if (!realUri) continue

                const regions = regionCache.get(realUri.toString())
                if (!regions?.glsl) continue

                const headerLineCount = shadowManager.getHeaderLineCount(realUri)
                const shadowDiags = vscode.languages.getDiagnostics(uri)

                const remapped = shadowDiags
                    .filter(d => d.range.start.line >= headerLineCount)
                    .map(d => {
                        const startLine = d.range.start.line - headerLineCount + regions.glsl!.startLine
                        const endLine = d.range.end.line - headerLineCount + regions.glsl!.startLine
                        return new vscode.Diagnostic(
                            new vscode.Range(
                                new vscode.Position(startLine, d.range.start.character),
                                new vscode.Position(endLine, d.range.end.character),
                            ),
                            d.message,
                            d.severity,
                        )
                    })

                glslDiagnostics.set(realUri, remapped)
            }
        }),
    )

    // Process documents already open when the extension activates
    for (const doc of vscode.workspace.textDocuments) {
        handleDocument(doc)
    }
}

export function deactivate(): void {}
