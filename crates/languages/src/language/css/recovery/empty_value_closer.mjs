// From the repository root, with Node 22.14+:
// node crates/languages/src/language/css/recovery/empty_value_closer.mjs <archive-root>
// Compare stdout with empty_value_closer.jsonl. The loader verifies all npm archives
// against the reference manifest's SHA-512 pins before importing them.
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'css-empty-value-closer-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {css, cssLanguage, cssCompletionSource} = await load('@codemirror/lang-css');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {syntaxTree} = await load('@codemirror/language');
    const {EditorState} = await load('@codemirror/state');
    const {highlightTree, tagHighlighter, tags} = await load('@lezer/highlight');
    // Set deterministic property keys after the modules load in headless Node.
    globalThis.document = {body: {style: {width: '', color: ''}}};
    const highlighter = tagHighlighter(Object.entries(tags)
        .filter(([, tag]) => tag.id != null).map(([cls, tag]) => ({tag, class: cls})));
    const sheet = css();
    const styles = [cssLanguage.configure({top: 'Styles'}), sheet.support];
    for (const [inline, input] of [
        [true, 'color: )§'],
        [true, '/*猫*/\r\nwidth: /*😀*/ ] /*tail*/ §'],
        [true, 'color: ) /*😀*/ ]§'],
        [false, 'a { color: ]§\r\n}'],
        [false, '.猫 {\r\n  --tone: /*😀*/ ) /*tail*/\r\n}\r\nb { wid§th: 2px; }'],
        [false, '.猫 {\r\n  --tone: /*😀*/  /*tail*/\r\n}\r\nb { wid§th: 2px; }'],
        [true, 'color: rgb(1); wid§th: [2px]'],
        [true, 'color: ] /*ta§il*/; width: 2px;'],
    ]) {
        const pos = input.indexOf('§'), source = input.replace('§', '');
        const at = unit => Buffer.byteLength(source.slice(0, unit));
        const state = EditorState.create({doc: source, extensions: [inline ? styles : sheet,
            EditorState.lineSeparator.of('\n')]});
        const tree = syntaxTree(state), nodes = [], highlights = [];
        let depth = 0;
        tree.iterate({enter: n => nodes.push([n.name, at(n.from), at(n.to), depth++]),
            leave: () => { depth--; }});
        highlightTree(tree, highlighter, (from, to, cls) => highlights.push([at(from), at(to), cls]));
        const completions = [false, true].map(explicit => {
            const result = cssCompletionSource(new CompletionContext(state, pos, explicit));
            return result ? [at(result.from), result.to == null ? null : at(result.to),
                result.options.map(({label, type}) => [label, type])] : null;
        });
        console.log(JSON.stringify({inline, input, nodes, highlights, completions}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
