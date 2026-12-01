// Replay the outer YAML grammar with an explicit LF separator.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'yaml-wrapper-lf.'));
try {
    const {load} = pinnedModules(process.argv[2], scratch);
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {EditorState} = await load('@codemirror/state');
    const {ensureSyntaxTree} = await load('@codemirror/language');
    const {IterMode, NodeProp} = await load('@lezer/common');
    const {selectParentSyntax} = await load('@codemirror/commands');
    const language = yamlFrontmatter({content: jsonLanguage});
    const cases = [
        ['LF delimiters', '---\nname: 猫\n---\n{"x": 1¦2}'],
        ['CRLF delimiters', '---\r\nname: 猫\r\n---\r\n{"x": 1¦2}'],
        ['CRLF closing', '---\nname: 猫\r\n---\r\n{"x": 1¦2}'],
        ['First byte of CRLF body', '---\r\nname: 猫\r\n---\r\n¦{"x": 12}'],
        ['EOF of CRLF body', '---\r\nname: 猫\r\n---\r\n{"x": 12}¦'],
        ['CRLF opening', '---\r\nname: 猫\r\n---\n{"x": 1¦2}'],
        ['lone CR closing followed by body', '---\nname: 猫\n---\r{"x": 1¦2}'],
        ['lone CR closing at EOF', '---\nname: 猫\n--¦-\r'],
        ['lone CR opening', '---\rname: 猫\r---\r{"x": 1¦2}'],
        ['lone CR in header content', '---\nname: ab\rc¦d\n---\n{}'],
        ['header text before CRLF opener', '😀\r\n---\r\nabc¦\r\n---\r\n{}'],
        ['CRLF with empty header', '---\r\n---\r\n{"x": 1¦2}'],
        ['CRLF with empty body', '---\r\nname: 猫\r\n--¦-\r\n'],
        ['unclosed CRLF header', '---\r\nname: c¦at\r\n'],
        ['false closer followed by CR', '---\r\nname: cat\r\n--- \r\n{"x": 1¦2}'],
        ['embedded CR in body string', '---\r\nname: cat\r\n---\r\n{"x": "a\rb¦"}'],
    ];
    for (const [name, marked] of cases) {
        const at = marked.indexOf('¦');
        const source = marked.replace('¦', '');
        let state = EditorState.create({doc: source, selection: {anchor: at},
            extensions: [language, EditorState.lineSeparator.of('\n')]});
        assert.equal(state.doc.toString(), source);
        const tree = ensureSyntaxTree(state, source.length, 10000);
        assert(tree && tree.length === source.length);
        const bytes = Buffer.from(source);
        const byteAt = unit => Buffer.byteLength(source.slice(0, unit));
        let depth = 0;
        const nodes = [], mounts = [];
        tree.iterate({mode: IterMode.IgnoreMounts,
            enter(node) {
                const from = byteAt(node.from), to = byteAt(node.to);
                nodes.push([depth++, node.name, from, to]);
                const mounted = node.tree?.prop(NodeProp.mounted);
                if (mounted) mounts.push([node.name, from, to, mounted.tree.type.name]);
            },
            leave() { depth--; },
        });
        const steps = [];
        for (let i = 0; i < 12; i++) {
            const done = selectParentSyntax({state, dispatch: tr => { state = tr.state; }});
            const {anchor, head} = state.selection.main;
            const from = byteAt(anchor), to = byteAt(head);
            const splits = n => bytes[n - 1] === 13 && bytes[n] === 10;
            steps.push([from, to, done, splits(from) || splits(to)]);
            if (!done) break;
        }
        console.log(JSON.stringify({name, source, at: byteAt(at), nodes, mounts, steps}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
