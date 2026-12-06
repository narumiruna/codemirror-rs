// node crates/languages/tests/fixtures/strict_stock_system_viewport.mjs <offline archive root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const root = mkdtempSync(join(tmpdir(), 'strict-stock-system-'));
const savedNow = Date.now;
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const {EditorState} = await load('@codemirror/state');
    Date.now = () => 0;
    for (const [language, top, valid, broken, repaired] of [
        ['java', 'Program', '// 😀\nclass A {}\n', 'class B {', 'class B {}'],
        ['java', 'ClassContent', '// 😀\nint n;\n', 'int m =', 'int m = 0;'],
        ['rust', null, '// 😀\nfn f() {}\n', 'fn g() {', 'fn g() {}'],
        ['wast', null, ';; 😀\n(module)\n', '(module', '(module)'],
    ]) {
        const stock = (await load(`@codemirror/lang-${language}`))[`${language}Language`];
        const extensions = stock.configure(top ? {top, strict: true} : {strict: true}).extension;
        const end = valid.length;
        const tail = valid + ' '.repeat(3500);
        for (const [name, source, change, padding, expected] of [
            ['invalid creation', valid + ')', null, 0, {offset: end}],
            ['invalid edit', valid, [end, end, ')'], 0, {offset: end}],
            ['incomplete edit at EOF', valid, [end, end, broken], 0, {offset: end + broken.length}],
            ['valid edit', valid, [end, end, repaired], 0, {length: end + repaired.length}],
            ['unread invalid tail on creation', valid + ')', null, 3500, {length: tail.length + 1}],
        ]) {
            let result;
            try {
                const doc = padding ? tail + ')' : source;
                let state = EditorState.create({doc, extensions});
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
            assert.deepEqual(result, expected, `${language} ${top}: ${name}`);
            console.log(JSON.stringify({language, top, name, source, padding, change, result}));
        }
    }
} finally {
    Date.now = savedNow;
    rmSync(root, {recursive: true, force: true});
}
