// Parses isf-preamble.glsl to extract ISF builtin declarations (uniforms, defines, etc.)
// with their doc comments, then provides completions and hover for them in the GLSL region.
import * as vscode from 'vscode'

export interface IsfBuiltin {
    name: string
    signature: string  // full declaration line (for display)
    doc: string        // doc comment text
    kind: vscode.CompletionItemKind
}

// Parse the preamble file to extract builtins with their doc comments.
// Expects `/** doc */` on the line(s) before each declaration.
export function parseBuiltins(preambleText: string): IsfBuiltin[] {
    const lines = preambleText.split('\n')
    const builtins: IsfBuiltin[] = []

    let pendingDoc = ''
    for (const line of lines) {
        const trimmed = line.trim()

        // Collect doc comments
        const docMatch = trimmed.match(/^\/\*\*\s*(.*?)\s*\*\/$/)
        if (docMatch) {
            pendingDoc = docMatch[1]
            continue
        }

        if (!pendingDoc) {
            continue
        }

        // uniform declarations: uniform type name;
        const uniformMatch = trimmed.match(/^uniform\s+(\w+)\s+(\w+)\s*;/)
        if (uniformMatch) {
            builtins.push({
                name: uniformMatch[2],
                signature: trimmed.replace(/;$/, ''),
                doc: pendingDoc,
                kind: vscode.CompletionItemKind.Variable,
            })
            pendingDoc = ''
            continue
        }

        // layout(...) in declarations: layout(...) in type name;
        const layoutMatch = trimmed.match(/^layout\s*\([^)]*\)\s+in\s+(\w+)\s+(\w+)\s*;/)
        if (layoutMatch) {
            builtins.push({
                name: layoutMatch[2],
                signature: trimmed.replace(/;$/, ''),
                doc: pendingDoc,
                kind: vscode.CompletionItemKind.Variable,
            })
            pendingDoc = ''
            continue
        }

        // out declarations: out type name;
        const outMatch = trimmed.match(/^out\s+(\w+)\s+(\w+)\s*;/)
        if (outMatch) {
            builtins.push({
                name: outMatch[2],
                signature: trimmed.replace(/;$/, ''),
                doc: pendingDoc,
                kind: vscode.CompletionItemKind.Variable,
            })
            pendingDoc = ''
            continue
        }

        // #define without args: #define NAME value
        const defineMatch = trimmed.match(/^#define\s+(\w+)\s+(.+)/)
        if (defineMatch && !trimmed.includes('(')) {
            builtins.push({
                name: defineMatch[1],
                signature: trimmed,
                doc: pendingDoc,
                kind: vscode.CompletionItemKind.Constant,
            })
            pendingDoc = ''
            continue
        }

        // #define with args (macro function): #define NAME(args) body
        const macroMatch = trimmed.match(/^#define\s+(\w+)\(([^)]*)\)\s+(.+)/)
        if (macroMatch) {
            builtins.push({
                name: macroMatch[1],
                signature: `${macroMatch[1]}(${macroMatch[2]})`,
                doc: pendingDoc,
                kind: vscode.CompletionItemKind.Function,
            })
            pendingDoc = ''
            continue
        }

        // Any other non-empty, non-comment line resets pending doc
        if (trimmed && !trimmed.startsWith('//') && !trimmed.startsWith('#define')) {
            pendingDoc = ''
        }
    }

    return builtins
}

// Build a lookup map from name to builtin for hover
export function buildBuiltinMap(builtins: IsfBuiltin[]): Map<string, IsfBuiltin> {
    const map = new Map<string, IsfBuiltin>()
    for (const b of builtins) {
        map.set(b.name, b)
    }
    return map
}

// Build completion items (cached once at activation)
export function buildCompletionItems(builtins: IsfBuiltin[]): vscode.CompletionItem[] {
    return builtins.map(b => {
        const item = new vscode.CompletionItem(b.name, b.kind)
        item.detail = b.signature
        item.documentation = new vscode.MarkdownString(b.doc)
        // For macro functions, insert with parentheses and tab stop
        if (b.kind === vscode.CompletionItemKind.Function) {
            const args = b.signature.match(/\(([^)]*)\)/)
            if (args) {
                const params = args[1].split(',').map((p, i) => `\${${i + 1}:${p.trim()}}`).join(', ')
                item.insertText = new vscode.SnippetString(`${b.name}(${params})`)
            }
        }
        return item
    })
}

// Build a hover for a builtin
export function buildHover(builtin: IsfBuiltin): vscode.Hover {
    const md = new vscode.MarkdownString()
    md.appendCodeblock(builtin.signature, 'glsl')
    md.appendText(builtin.doc)
    return new vscode.Hover(md)
}
