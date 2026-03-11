// See `2026-03-11 2-ISF VSCode Extension.md` for the URI suffix trick.
// Only used for the GLSL virtual document. JSON features are handled by IsfJsonFeatures directly,
// because VS Code's built-in JSON LS only processes file:// and untitled:// scheme documents.
import * as vscode from 'vscode'
import { IsfRegions } from './isf-parser'

export const GLSL_SCHEME = 'isf-glsl'

// Suffix added to the real file path in the virtual URI.
// The `.glsl` extension causes VS Code to assign languageId='glsl' automatically,
// so the GLSL language server picks up the virtual document without extra configuration.
const GLSL_SUFFIX = '.isf.glsl'

export class IsfVirtualDocumentProvider implements vscode.TextDocumentContentProvider {
    private readonly onDidChangeEmitter = new vscode.EventEmitter<vscode.Uri>()
    readonly onDidChange = this.onDidChangeEmitter.event

    private readonly cache = new Map<string, string>()

    constructor(
        private readonly scheme: typeof GLSL_SCHEME,
        private readonly preamble: string,
    ) {}

    provideTextDocumentContent(uri: vscode.Uri): string {
        return this.cache.get(uri.toString()) ?? ''
    }

    /** Recompute and cache virtual content for a real ISF file, then notify VS Code. */
    update(realUri: vscode.Uri, regions: IsfRegions): void {
        const virtualUri = this.toVirtualUri(realUri)
        const content = this.buildContent(regions)
        if (content === undefined) {
            this.cache.delete(virtualUri.toString())
        } else {
            this.cache.set(virtualUri.toString(), content)
            this.onDidChangeEmitter.fire(virtualUri)
        }
    }

    /** Remove cached content when the real file is closed. */
    delete(realUri: vscode.Uri): void {
        this.cache.delete(this.toVirtualUri(realUri).toString())
    }

    toVirtualUri(realUri: vscode.Uri): vscode.Uri {
        return realUri.with({ scheme: this.scheme, path: realUri.path + GLSL_SUFFIX })
    }

    toRealUri(virtualUri: vscode.Uri): vscode.Uri {
        const path = virtualUri.path.endsWith(GLSL_SUFFIX)
            ? virtualUri.path.slice(0, -GLSL_SUFFIX.length)
            : virtualUri.path
        return virtualUri.with({ scheme: 'file', path })
    }

    private buildContent(regions: IsfRegions): string | undefined {
        if (!regions.glsl) return undefined
        // Prepend the ISF preamble so the GLSL language server knows about ISF builtins.
        return this.preamble + '\n' + regions.glsl.content
    }
}
