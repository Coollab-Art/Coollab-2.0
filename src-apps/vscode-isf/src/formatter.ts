import * as vscode from 'vscode'
import { IsfRegions, JsonRegion, GlslRegion } from './isf-parser'
import { IsfVirtualDocumentProvider } from './virtual-document-provider'

export class IsfFormattingProvider implements vscode.DocumentFormattingEditProvider {
    constructor(
        private readonly glslProvider: IsfVirtualDocumentProvider,
        private readonly preambleLineCount: number,
        private readonly regionCache: Map<string, IsfRegions>
    ) {}

    async provideDocumentFormattingEdits(
        document: vscode.TextDocument,
        options: vscode.FormattingOptions,
    ): Promise<vscode.TextEdit[]> {
        const regions = this.regionCache.get(document.uri.toString())
        if (!regions) return []

        const edits: vscode.TextEdit[] = []

        if (regions.json) {
            const jsonEdit = this.formatJsonRegion(document, regions.json, options)
            if (jsonEdit) edits.push(jsonEdit)
        }

        if (regions.glsl) {
            const glslEdits = await this.formatGlslRegion(document, regions.glsl, options)
            edits.push(...glslEdits)
        }

        return edits
    }

    // Format the /*{...}*/ JSON header using JSON.parse + JSON.stringify.
    // This works independently of any language server.
    private formatJsonRegion(
        document: vscode.TextDocument,
        region: JsonRegion,
        options: vscode.FormattingOptions,
    ): vscode.TextEdit | undefined {
        let parsed: unknown
        try {
            parsed = JSON.parse(region.content)
        } catch {
            return undefined // Don't format if JSON is invalid
        }

        const indent = options.insertSpaces ? options.tabSize : '\t'
        const body = collapseShortNumericArrays(JSON.stringify(parsed, null, indent))

        // Replace from the /* comment opener to the end of the }*/ line (including its line break),
        // then add an extra blank line so the GLSL body is separated from the header.
        const realRange = new vscode.Range(
            new vscode.Position(region.commentLine, 0),
            document.lineAt(region.commentEndLine).rangeIncludingLineBreak.end
        )
        return vscode.TextEdit.replace(realRange, '/*' + body + '*/\n\n')
    }

    // Format the GLSL body by delegating to the user's configured GLSL formatter
    // via the virtual GLSL document.
    private async formatGlslRegion(
        document: vscode.TextDocument,
        region: GlslRegion,
        options: vscode.FormattingOptions,
    ): Promise<vscode.TextEdit[]> {
        const virtualUri = this.glslProvider.toVirtualUri(document.uri)

        const virtualEdits = await vscode.commands.executeCommand<vscode.TextEdit[]>(
            'vscode.executeFormatDocumentProvider',
            virtualUri,
            options
        )
        if (!virtualEdits || virtualEdits.length === 0) return []

        const result: vscode.TextEdit[] = []
        for (const edit of virtualEdits) {
            // Skip edits entirely within the injected preamble — they don't correspond to real content.
            if (edit.range.end.line < this.preambleLineCount) continue
            // Skip edits that span the preamble/body boundary — too complex to handle safely.
            if (edit.range.start.line < this.preambleLineCount) continue

            const realStartLine = region.startLine + edit.range.start.line - this.preambleLineCount
            const realEndLine = region.startLine + edit.range.end.line - this.preambleLineCount
            result.push(vscode.TextEdit.replace(
                new vscode.Range(
                    new vscode.Position(realStartLine, edit.range.start.character),
                    new vscode.Position(realEndLine, edit.range.end.character)
                ),
                edit.newText
            ))
        }
        return result
    }
}

// Collapse 2- and 4-element all-numeric arrays onto a single line after JSON.stringify.
// This keeps point2D ([x, y]) and color ([r, g, b, a]) values readable without vertical sprawl.
function collapseShortNumericArrays(json: string): string {
    const num = '-?\\d+(?:\\.\\d+)?(?:[eE][+-]?\\d+)?'
    const sep = '[ \\t]*\\n[ \\t]*' // single newline with surrounding horizontal whitespace
    return json
        .replace(new RegExp(`\\[${sep}(${num}),${sep}(${num})${sep}\\]`, 'g'), '[$1, $2]')
        .replace(new RegExp(`\\[${sep}(${num}),${sep}(${num}),${sep}(${num}),${sep}(${num})${sep}\\]`, 'g'), '[$1, $2, $3, $4]')
}
