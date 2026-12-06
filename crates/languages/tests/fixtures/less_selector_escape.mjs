// node less_selector_escape.mjs <local-archive-root> > less_selector_escape.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'less-selector-escape-'));
try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    assert.equal(pins.get('@codemirror/lang-less').version, '6.0.2');
    const {less, lessLanguage} = await load('@codemirror/lang-less');
    const {EditorState, Text} = await load('@codemirror/state');
    const {syntaxTree} = await load('@codemirror/language');
    const lines = ['/* 😀\rinside */', '.card {', '  x\\31 { width: 1px; }', '  content: "a\\31";', '}'];
    const doc = Text.of(lines);
    const state = EditorState.create({doc, extensions: [less(), EditorState.lineSeparator.of('|')]});
    const from = doc.toString().indexOf('\\31'), to = from + 3;
    const strict = lessLanguage.parser.configure({strict: true});
    assert.throws(() => strict.parse(doc.toString()), {name: 'SyntaxError', message: `No parse at ${from}`});
    function snapshot(state, error) {
        let depth = 0;
        const rows = [];
        syntaxTree(state).iterate({
            enter(node) { rows.push([depth++, node.name, node.from, node.to]); },
            leave() { depth--; },
        });
        assert.deepEqual(rows.filter(row => row[1] === '⚠'), error);
        return rows;
    }
    const edited = state.update({changes: {from, to}}).state;
    assert.equal(strict.parse(edited.doc.toString()).length, edited.doc.length);
    console.log(JSON.stringify({lines, edit: [from, to],
        before: snapshot(state, [[6, '⚠', from, to]]), after: snapshot(edited, [])}));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
