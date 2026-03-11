import * as vscode from 'vscode'
import { IsfRegions } from './isf-parser'
import { IsfJsonFeatures } from './json-features'

export class IsfCompletionProvider implements vscode.CompletionItemProvider {
    constructor(
        private readonly jsonFeatures: IsfJsonFeatures,
        private readonly regionCache: Map<string, IsfRegions>
    ) {}

    async provideCompletionItems(
        document: vscode.TextDocument,
        position: vscode.Position,
    ): Promise<vscode.CompletionItem[] | null> {
        const regions = this.regionCache.get(document.uri.toString())
        if (!regions?.json) return null
        if (position.line < regions.json.startLine || position.line > regions.json.endLine) return null

        return this.jsonFeatures.getCompletions(regions.json, position.line, position.character)
    }
}

export class IsfHoverProvider implements vscode.HoverProvider {
    constructor(
        private readonly jsonFeatures: IsfJsonFeatures,
        private readonly regionCache: Map<string, IsfRegions>
    ) {}

    async provideHover(
        document: vscode.TextDocument,
        position: vscode.Position,
    ): Promise<vscode.Hover | null> {
        const regions = this.regionCache.get(document.uri.toString())
        if (!regions?.json) return null
        if (position.line < regions.json.startLine || position.line > regions.json.endLine) return null

        return this.jsonFeatures.getHover(regions.json, position.line, position.character)
    }
}
