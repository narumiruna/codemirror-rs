// node crates/languages/tests/fixtures/strict_stock_viewport.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'strict-stock-'));
const savedNow = Date.now;
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const {EditorState} = await load('@codemirror/state');
    Date.now = () => 0;
    for (const [language, valid, invalid, broken, repaired] of [
        ['go', 'package p\nvar x = 1\n', ')', '\nvar y =', '\nvar y = 2'],
        ['cpp', 'int p;\n', '@', 'int x =', 'int x = 2;'],
        ['lezer', '@top Main { "😀" }\n', '=', 'Other {', 'Other { "x" }'],
        ['xml', '<r/>😀', '&', '<s', '<s/>'],
        ['yaml', 'key: ["😀", ok]\n', '@', 'more: [', 'more: []'],
    ]) {
        const stock = (await load(`@codemirror/lang-${language}`))[`${language}Language`];
        const extensions = stock.configure({strict: true}).extension;
        for (const [name, source, change, padding] of [
            ['invalid creation', valid + invalid, null, 0],
            ['invalid edit', valid, [valid.length, valid.length, invalid], 0],
            ['incomplete edit at EOF', valid, [valid.length, valid.length, broken], 0],
            ['valid edit', valid, [valid.length, valid.length, repaired], 0],
            ['unread invalid tail on creation', valid + invalid, null, 3500],
        ]) {
            let result;
            try {
                const text = padding ? valid + ' '.repeat(padding) + invalid : source;
                let state = EditorState.create({doc: text, extensions});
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
            console.log(JSON.stringify({language, name, source, change, padding, result}));
        }
    }
} finally {
    Date.now = savedNow;
    rmSync(root, {recursive: true, force: true});
}
