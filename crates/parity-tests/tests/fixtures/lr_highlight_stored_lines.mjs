// node crates/parity-tests/tests/fixtures/lr_highlight_stored_lines.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-lr-stored-highlights.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {EditorState, Text} = await load('@codemirror/state');
    const {forceParsing, syntaxTree} = await load('@codemirror/language');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {cppLanguage} = await load('@codemirror/lang-cpp');
    const {highlightTree, tags} = await load('@lezer/highlight');
    const separator = '||';
    for (const [name, language, lines, tag] of [
        ['json', jsonLanguage, ['[0,\r', '22]'], 'number'],
        ['cpp', cppLanguage, ['// é🐙\r', '// next'], 'lineComment'],
    ]) {
        const doc = Text.of(lines), source = doc.toString();
        const byte = at => Buffer.byteLength(source.slice(0, at));
        const state = EditorState.create({doc, extensions: [language, EditorState.lineSeparator.of(separator)]});
        const view = {state, dispatch(tr) { this.state = this.state.update(tr).state; }};
        assert(forceParsing(view, doc.length, 5000));
        const seam = doc.line(1).to;
        const checks = [[0, seam], [seam, doc.length]].map(([from, to]) => {
            const spans = [];
            highlightTree(syntaxTree(view.state), {style: values => values.includes(tags[tag]) ? tag : null},
                (a, b) => spans.push([byte(a), byte(b)]), from, to);
            assert(spans.length > 0);
            return [[byte(from), byte(to)], spans];
        });
        console.log(JSON.stringify({name, lines, tag, separator, checks}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
