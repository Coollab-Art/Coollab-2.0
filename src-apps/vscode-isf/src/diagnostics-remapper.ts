import * as vscode from 'vscode'
import { IsfRegions, mapGlslToReal } from './isf-parser'
import { IsfVirtualDocumentProvider, GLSL_SCHEME } from './virtual-document-provider'

// Remaps GLSL diagnostics from the virtual GLSL document back to the real ISF file.
// JSON diagnostics are handled directly by IsfJsonFeatures, not here.
export class DiagnosticsRemapper {
    constructor(
        private readonly collection: vscode.DiagnosticCollection,
        private readonly glslProvider: IsfVirtualDocumentProvider,
        private readonly preambleLineCount: number,
        private readonly regionCache: Map<string, IsfRegions>
    ) {}

    remap(changedUris: readonly vscode.Uri[]): void {
        for (const virtualUri of changedUris) {
            if (virtualUri.scheme !== GLSL_SCHEME) continue

            const realUri = this.glslProvider.toRealUri(virtualUri)
            const regions = this.regionCache.get(realUri.toString())
            if (!regions?.glsl) continue

            const virtualDiagnostics = vscode.languages.getDiagnostics(virtualUri)
            const remapped: vscode.Diagnostic[] = []

            for (const diag of virtualDiagnostics) {
                const range = this.remapRange(diag.range, regions)
                if (!range) continue
                const remappedDiag = new vscode.Diagnostic(range, diag.message, diag.severity)
                remappedDiag.source = diag.source
                remappedDiag.code = diag.code
                remapped.push(remappedDiag)
            }

            // Merge with existing JSON diagnostics (which are in the collection for lines before glsl.startLine)
            const existing = Array.from(this.collection.get(realUri) ?? [])
            const jsonDiagnostics = existing.filter(d => d.range.start.line < regions.glsl!.startLine)
            this.collection.set(realUri, [...jsonDiagnostics, ...remapped])
        }
    }

    private remapRange(range: vscode.Range, regions: IsfRegions): vscode.Range | null {
        if (!regions.glsl) return null
        const start = mapGlslToReal(range.start.line, range.start.character, regions.glsl, this.preambleLineCount)
        const end = mapGlslToReal(range.end.line, range.end.character, regions.glsl, this.preambleLineCount)
        if (!start || !end) return null
        return new vscode.Range(start, end)
    }
}
