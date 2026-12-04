// node crates/parity-tests/tests/fixtures/theme_one_dark_utf16_spans.mjs <archive-root>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-unit-theme-spans.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {EditorState, Text} = await load('@codemirror/state');
    const {syntaxTree} = await load('@codemirror/language');
    const {json} = await load('@codemirror/lang-json');
    const {oneDarkHighlightStyle} = await load('@codemirror/theme-one-dark');
    const {highlightTree} = await load('@lezer/highlight');
    const rules = oneDarkHighlightStyle.module.getRules();
    const colors = new Map([...rules.matchAll(/\.([^\s{]+)\s*\{[^}]*?\bcolor:\s*#([a-f0-9]{6});[^}]*\}/gi)]
        .map(([, name, hex]) => [name, hex.toLowerCase() + 'ff']));
    for (const content of ['\ud800', '\udc00', '😀']) {
        const source = `{"key": "${content}", "limit": 42}`;
        const state = EditorState.create({doc: Text.of([source]), extensions: json()});
        const spans = [];
        highlightTree(syntaxTree(state), oneDarkHighlightStyle, (from, to, cls) => {
            const color = cls.split(' ').map(name => colors.get(name)).findLast(Boolean);
            if (color) spans.push([from, to, color]);
        });
        console.log(JSON.stringify({units: Array.from({length: source.length}, (_, i) => source.charCodeAt(i)), spans}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
