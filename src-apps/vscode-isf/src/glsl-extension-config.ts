// Detects installed GLSL extensions and offers to configure them
// so they recognize ISF builtin identifiers (suppressing false "undeclared identifier" errors).
import * as vscode from 'vscode'

interface GlslExtensionAdapter {
    extensionId: string
    displayName: string
    isConfigured: () => boolean
    configure: (preambleLines: string[]) => Promise<void>
}

const ADAPTERS: GlslExtensionAdapter[] = [
    {
        // https://marketplace.visualstudio.com/items?itemName=raczzalan.webgl-glsl-editor
        extensionId: 'raczzalan.webgl-glsl-editor',
        displayName: 'WebGL GLSL Editor',
        isConfigured() {
            const injection = vscode.workspace.getConfiguration('webgl-glsl-editor')
                .get<string[]>('codeInjectionSource') ?? []
            return injection.some(line => line.includes('RENDERSIZE'))
        },
        async configure(preambleLines) {
            await vscode.workspace.getConfiguration('webgl-glsl-editor')
                .update('codeInjectionSource', preambleLines, vscode.ConfigurationTarget.Workspace)
        },
    },
    // Add more adapters here as needed, e.g.:
    // {
    //     extensionId: 'CADENAS.vscode-glsl-lint',
    //     displayName: 'GLSL Lint',
    //     ...
    // },
]

// Extract bare declaration lines from the preamble (strip comments and blank lines).
function extractInjectionLines(preambleText: string): string[] {
    return preambleText
        .split('\n')
        .map(line => line.trim())
        .filter(line => line && !line.startsWith('//') && !line.startsWith('/**') && !line.startsWith('*'))
}

// Check for known GLSL extensions and offer to configure them for ISF builtins.
// Called once at activation. Shows at most one prompt (for the first unconfigured extension found).
export function offerGlslExtensionConfig(preambleText: string): void {
    const preambleLines = extractInjectionLines(preambleText)

    for (const adapter of ADAPTERS) {
        const ext = vscode.extensions.getExtension(adapter.extensionId)
        if (!ext) continue
        if (adapter.isConfigured()) continue

        vscode.window.showInformationMessage(
            `ISF: Detected "${adapter.displayName}". Configure it to recognize ISF builtins (suppresses false "undeclared identifier" errors)?`,
            'Yes', 'No',
        ).then(choice => {
            if (choice === 'Yes') {
                adapter.configure(preambleLines).then(() => {
                    vscode.window.showInformationMessage(
                        `ISF: Configured "${adapter.displayName}". You may need to reload the window.`
                    )
                })
            }
        })
        break // Only prompt for one extension at a time
    }
}
