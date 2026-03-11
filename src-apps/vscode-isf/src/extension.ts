// See `2026-03-11 2-ISF VSCode Extension.md` for architecture and design decisions.
import * as vscode from 'vscode'
import * as fs from 'fs'
import { parseIsf, IsfRegions } from './isf-parser'
import { IsfVirtualDocumentProvider, GLSL_SCHEME } from './virtual-document-provider'
import { DiagnosticsRemapper } from './diagnostics-remapper'
import { IsfCompletionProvider, IsfHoverProvider } from './language-features'
import { IsfFormattingProvider } from './formatter'
import { IsfJsonFeatures } from './json-features'

export function activate(context: vscode.ExtensionContext): void {
    const preamble = fs.readFileSync(context.asAbsolutePath('glsl/isf-preamble.glsl'), 'utf8')
    // Count how many lines the preamble occupies in the virtual GLSL document.
    // Virtual content is `preamble + '\n' + glslBody`, so GLSL starts at line preamble.split('\n').length.
    const preambleLineCount = preamble.split('\n').length

    const jsonFeatures = new IsfJsonFeatures(context.asAbsolutePath('schemas/isf-header.schema.json'))
    const glslProvider = new IsfVirtualDocumentProvider(GLSL_SCHEME, preamble)

    const regionCache = new Map<string, IsfRegions>()
    const diagnosticCollection = vscode.languages.createDiagnosticCollection('isf')
    const remapper = new DiagnosticsRemapper(
        diagnosticCollection,
        glslProvider,
        preambleLineCount,
        regionCache
    )

    context.subscriptions.push(
        vscode.workspace.registerTextDocumentContentProvider(GLSL_SCHEME, glslProvider),
        diagnosticCollection,
        vscode.languages.registerCompletionItemProvider(
            'isf',
            new IsfCompletionProvider(jsonFeatures, regionCache),
            '"', ':'
        ),
        vscode.languages.registerHoverProvider('isf', new IsfHoverProvider(jsonFeatures, regionCache)),
        vscode.languages.registerDocumentFormattingEditProvider(
            'isf',
            new IsfFormattingProvider(glslProvider, preambleLineCount, regionCache)
        ),
        vscode.workspace.onDidOpenTextDocument(doc => handleDocument(doc, regionCache, glslProvider, diagnosticCollection, jsonFeatures)),
        vscode.workspace.onDidChangeTextDocument(e => handleDocument(e.document, regionCache, glslProvider, diagnosticCollection, jsonFeatures)),
        vscode.workspace.onDidCloseTextDocument(doc => {
            if (doc.languageId !== 'isf') return
            regionCache.delete(doc.uri.toString())
            glslProvider.delete(doc.uri)
            diagnosticCollection.delete(doc.uri)
        }),
        vscode.languages.onDidChangeDiagnostics(e => remapper.remap(e.uris)),
    )

    // Process documents already open when the extension activates
    for (const doc of vscode.workspace.textDocuments) {
        handleDocument(doc, regionCache, glslProvider, diagnosticCollection, jsonFeatures)
    }
}

function handleDocument(
    doc: vscode.TextDocument,
    regionCache: Map<string, IsfRegions>,
    glslProvider: IsfVirtualDocumentProvider,
    diagnosticCollection: vscode.DiagnosticCollection,
    jsonFeatures: IsfJsonFeatures,
): void {
    if (doc.languageId !== 'isf') return
    const regions = parseIsf(doc.getText())
    regionCache.set(doc.uri.toString(), regions)
    glslProvider.update(doc.uri, regions)

    // Report JSON errors directly (no virtual doc needed — JSON LS doesn't handle our scheme)
    if (regions.json) {
        jsonFeatures.getDiagnostics(regions.json).then(diags => {
            diagnosticCollection.set(doc.uri, diags)
        }, () => {})
    } else {
        diagnosticCollection.set(doc.uri, [])
    }

    // Open the GLSL virtual document so the GLSL language server picks it up
    vscode.workspace.openTextDocument(glslProvider.toVirtualUri(doc.uri)).then(undefined, () => {})
}

export function deactivate(): void {}
