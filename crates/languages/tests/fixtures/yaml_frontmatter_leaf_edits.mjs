// node crates/languages/tests/fixtures/yaml_frontmatter_leaf_edits.mjs target/cm-reference/archives
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {resolve, join} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'yaml-leaf-edits-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {yamlFrontmatter, yaml} = await load('@codemirror/lang-yaml');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {ensureSyntaxTree, foldable, getIndentation} = await load('@codemirror/language');
    const {EditorState, Text} = await load('@codemirror/state');
    for (const [mode, lines, edits] of [
        ['markdown', ['---', 'meta: [a,', '  b]', '---', 'old'], [
            ['old', ['Title\n===', 'body']], ['Title\n===', ['Title','===']],
            ['meta: [a,', ['meta: [a,\r']], ['---\nTitle', ['--x', 'Title']], ['--x', ['---']],
        ]],
        ['yaml', ['---', 'head: { : :', ']', '---', 'body: { : :', ']'], [
            ['body: { : :', ['body: [x,']], ['head: { : :', ['head: [a,']],
            ['body: [x,', ['body: { ?  : :']],
        ]],
        ['yaml', ['---', 'key: [\r', '  one', '---', 'key: [\r', '  two,'], [
            ['  two,', ['  two,\r', '  three]']], ['  three]', ['  three']],
            ['---\nkey: [\r\n  two', ['---\r', 'key: [\r', '  two']],
        ]],
    ]) {
        let state = EditorState.create({doc: Text.of(lines), extensions: yamlFrontmatter({content: mode === 'yaml' ? yaml().language : markdown().language})});
        const capture = () => {
            const source = state.doc.toString(), byte = at => Buffer.byteLength(source.slice(0, at));
            const tree = ensureSyntaxTree(state, state.doc.length, 10000);
            const nodes = [], folds = [], indent = [];
            let depth = 0;
            tree.iterate({enter(n) {nodes.push([depth++,n.name,byte(n.from),byte(n.to)]);}, leave(){depth--;}});
            for (let i=1;i<=state.doc.lines;i++) {
                const l = state.doc.line(i), f = foldable(state, l.from, l.to);
                folds.push([byte(l.from),byte(l.to),f ? [byte(f.from),byte(f.to)] : null]);
                if (mode === 'yaml') {
                    // At a content CR before a stored LF this is a valid caret.
                    if (l.text.endsWith('\r') || /^(head|body):/.test(l.text)) indent.push([byte(l.to), getIndentation(state,l.to)]);
                    if (l.text === ']') indent.push([byte(l.from), getIndentation(state,l.from)]);
                }
            }
            return {nodes,folds,indent};
        };
        const initial = capture(), steps = [];
        for (const [needle, insert] of edits) {
            const from = state.doc.toString().indexOf(needle), to = from + needle.length;
            if (from < 0) throw new Error(needle);
            state = state.update({changes: {from,to,insert: Text.of(insert)}}).state;
            steps.push({from,to,insert,expected: capture()});
        }
        console.log(JSON.stringify({mode,lines,initial,steps}));
    }
} finally { rmSync(scratch, {recursive: true, force: true}); }
