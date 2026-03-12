// See `2026-03-11 2-ISF VSCode Extension.md` for architecture rationale.
import * as vscode from 'vscode'
import * as fs from 'fs'
import { parseIsf, IsfRegions } from './isf-parser'
import { IsfCompletionProvider, IsfHoverProvider } from './language-features'
import { IsfFormattingProvider } from './formatter'
import { IsfJsonFeatures } from './json-features'
import { ShadowFileManager, parseIsfVersion, IsfVersion } from './glsl-shadow-file'

const LANGUAGE_ID = 'isf'

export function activate(context: vscode.ExtensionContext): void {
    const jsonFeatures = new IsfJsonFeatures(context.asAbsolutePath('schemas/isf-header.schema.json'))

    // Read preamble files for the shadow file manager
    const preamble = fs.readFileSync(context.asAbsolutePath('glsl/isf-preamble.glsl'), 'utf8')
    const v1Only = fs.readFileSync(context.asAbsolutePath('glsl/isf-v1-only.glsl'), 'utf8')
    const v2Only = fs.readFileSync(context.asAbsolutePath('glsl/isf-v2-only.glsl'), 'utf8')

    // Shadow file manager: maintains a real .glsl file per ISF document
    // so that any GLSL extension can provide full completions, hover, and diagnostics.
    const shadowManager = new ShadowFileManager(preamble, v1Only, v2Only)
    context.subscriptions.push({ dispose: () => shadowManager.dispose() })

    const regionCache = new Map<string, IsfRegions>()
    const jsonDiagnostics = vscode.languages.createDiagnosticCollection('isf-json')
    const glslDiagnostics = vscode.languages.createDiagnosticCollection('isf-glsl')
    const versionDiagnostics = vscode.languages.createDiagnosticCollection('isf-version')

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

        // Warn about v2-only identifiers used in v1 shaders
        versionDiagnostics.set(doc.uri, checkVersionMismatch(regions))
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
        versionDiagnostics,
        vscode.languages.registerCompletionItemProvider(
            LANGUAGE_ID,
            new IsfCompletionProvider(jsonFeatures, regionCache, shadowManager),
            '"', ':'
        ),
        vscode.languages.registerHoverProvider(
            LANGUAGE_ID,
            new IsfHoverProvider(jsonFeatures, regionCache, shadowManager),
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
            versionDiagnostics.delete(doc.uri)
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

// Identifiers that only exist in one ISF version, with guidance toward the correct alternative.
const V2_ONLY: { pattern: string, v1Alternative?: string }[] = [
    { pattern: 'TIMEDELTA' },
    { pattern: 'FRAMEINDEX' },
    { pattern: 'DATE' },
    { pattern: 'IMG_SIZE' },
    { pattern: 'isf_FragNormCoord', v1Alternative: 'vv_FragNormCoord' },
]
const V1_ONLY: { pattern: string, v2Alternative?: string }[] = [
    { pattern: 'vv_FragNormCoord', v2Alternative: 'isf_FragNormCoord' },
]
const V2_ONLY_PATTERN = new RegExp(`\\b(${V2_ONLY.map(i => i.pattern).join('|')})\\b`, 'g')
const V1_ONLY_PATTERN = new RegExp(`\\b(${V1_ONLY.map(i => i.pattern).join('|')})\\b`, 'g')

// Scan the GLSL body for version-mismatched identifiers and return warning diagnostics.
function checkVersionMismatch(regions: IsfRegions): vscode.Diagnostic[] {
    if (!regions.glsl) return []

    const version = parseIsfVersion(regions)
    const diagnostics: vscode.Diagnostic[] = []
    const lines = regions.glsl.content.split('\n')

    for (let i = 0; i < lines.length; i++) {
        const realLine = regions.glsl.startLine + i

        if (version === IsfVersion.V1) {
            for (const match of lines[i].matchAll(V2_ONLY_PATTERN)) {
                const info = V2_ONLY.find(id => id.pattern === match[1])!
                let message = `'${match[1]}' is only available in ISF v2. Add "ISFVSN": "2.0" to your JSON header to use it.`
                if (info.v1Alternative) {
                    message += ` Or use '${info.v1Alternative}' if you want to stay in v1.`
                }
                diagnostics.push(new vscode.Diagnostic(
                    new vscode.Range(realLine, match.index!, realLine, match.index! + match[1].length),
                    message,
                    vscode.DiagnosticSeverity.Warning,
                ))
            }
        } else {
            for (const match of lines[i].matchAll(V1_ONLY_PATTERN)) {
                const info = V1_ONLY.find(id => id.pattern === match[1])!
                let message = `'${match[1]}' is an ISF v1 identifier.`
                if (info.v2Alternative) {
                    message += ` Use '${info.v2Alternative}' instead.`
                }
                diagnostics.push(new vscode.Diagnostic(
                    new vscode.Range(realLine, match.index!, realLine, match.index! + match[1].length),
                    message,
                    vscode.DiagnosticSeverity.Warning,
                ))
            }
        }
    }
    return diagnostics
}
