// See groovy_delimiter_indent.md for the offline replay.
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {dirname, join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'supply the pinned archive directory');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'groovy-delimiter-indent.'));
try {
    const {pins, install, load} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const file = `${name.split('/').at(-1)}-${version}.tgz`;
        const archive = join(archives, name.replace('/', '__'), file);
        assert.ok(existsSync(archive), `missing local archive: ${archive}`);
    }
    assert.equal(pins.get('@codemirror/legacy-modes').version, '6.5.5');
    const root = dirname(install('@codemirror/legacy-modes').path);
    const {groovy} = await import(pathToFileURL(join(root, 'mode', 'groovy.js')));
    const {EditorState} = await load('@codemirror/state');
    const {getIndentation, indentUnit, StreamLanguage} = await load('@codemirror/language');
    const language = StreamLanguage.define(groovy);
    const indents = state => Array.from({length: state.doc.lines}, (_, i) =>
        getIndentation(state, state.doc.line(i + 1).from));

    const call = scalar => `def value = outer(\r\n\t'${scalar}', inner(first,\r\nsecond\r\n),\r\nlast\r\n)\r\n`;
    // Groovy snippets are only editor document text.
    const cases = [
        ['edit-bmp', call('β')],
        ['edit-supplementary', call('🧪')],
        ['aligned-square', "def values = ['🧪', [first,\nsecond\n]]"],
        ['aligned-brace', "def values = ['🧪', { first()\n}\n]"],
        ['tab-absorbs-width', "f('🧪',\tg(first,\nsecond\n)\n)", 8, 3],
        ['tab-crosses-stop', "f('🧪', \tg(first,\nsecond\n)\n)", 8, 3],
        ['unaligned-after-comment', "\tf('🧪', g( // note\nsecond\n)\n)"],
        ['ascii', call('a')],
    ];
    const records = cases.map(([id, source, tabSize = 4, unit = 2]) => {
        const state = EditorState.create({doc: source, extensions: [
            language, EditorState.tabSize.of(tabSize), indentUnit.of(' '.repeat(unit)),
        ]});
        return {state, row: {id, source, tabSize, unit, indents: indents(state)}};
    });
    const [bmp, supplementary] = records;
    const from = bmp.state.doc.toString().indexOf('β');
    let state = bmp.state;
    for (const [old, insert, expected] of [['β', '🧪', supplementary], ['🧪', 'β', bmp]]) {
        state = state.update({changes: {from, to: from + old.length, insert}}).state;
        assert.equal(state.doc.toString(), expected.state.doc.toString());
        assert.deepEqual(indents(state), expected.row.indents, expected.row.id);
    }
    for (const {row} of records) console.log(JSON.stringify(row));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
