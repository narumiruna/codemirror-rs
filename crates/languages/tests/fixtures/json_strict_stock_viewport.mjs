// node crates/languages/tests/fixtures/json_strict_stock_viewport.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'json-strict-stock-'));
const savedNow = Date.now;
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const {EditorState} = await load('@codemirror/state');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const extensions = jsonLanguage.configure({strict: true}).extension;
    Date.now = () => 0;
    for (const [name, source, change] of [
        ['malformed at installation', '!', null],
        ['malformed after a pair', '["😀",!]', null],
        ['invalid tail beyond the initial cutoff', '[' + ' '.repeat(3500) + '!', null],
        ['invalid first token edited into a valid document', '[]', [0, 1, '!']],
        ['required closing delimiter removed at EOF', '{}', [1, 2, '']],
        ['valid edit', '[]', [1, 1, '0']],
    ]) {
        let result;
        try {
            let state = EditorState.create({doc: source, extensions});
            if (change) {
                const [from, to, insert] = change;
                state = state.update({changes: {from, to, insert}}).state;
            }
            result = {length: state.doc.length};
        } catch (error) {
            assert.equal(error.name, 'SyntaxError');
            const match = /^No parse at (\d+)$/.exec(error.message);
            assert.ok(match, error.message);
            result = {offset: Number(match[1])};
        }
        console.log(JSON.stringify({name, source, change, result}));
    }
} finally {
    Date.now = savedNow;
    rmSync(root, {recursive: true, force: true});
}
