// node language_indent_lookahead.mjs <archive-root> > language_indent_lookahead.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(realpathSync(tmpdir()), 'codemirror-indent-lookahead.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState} = await load('@codemirror/state');
    const {IndentContext} = await load('@codemirror/language');
    const long = '😀'.repeat(70) + 'tail';
    for (const [name, source, pos, bias, at, double] of [
        ['ASCII limit', 'x'.repeat(103) + ')', 0, 1],
        ['supplementary limit', long, 0, 1],
        ['split surrogate at limit', 'a'.repeat(99) + '😀end', 0, 1],
        ['split surrogate after CRLF', '前\r\n🦊' + 'a'.repeat(99) + '😀end', 4, 1],
        ['trailing tabs and combining marks', 'a'.repeat(96) + '\t組e\u0301😀', 0, 1],
        ['break with negative bias', long, 2, -1, 2],
        ['break with positive bias', long, 2, 1, 2],
        ['break after position', long, 2, 1, 8],
        ['double break', long, 2, 1, 2, true],
        ['break at document start', long, 0, 1, 0, true],
        ['between content and actual break', 'first😀\r\nnext', 7, 1],
        ['short text on second line', 'first😀\r\nnext', 8, 1],
    ]) {
        const state = EditorState.create({doc: source});
        const context = new IndentContext(state, {simulateBreak: at, simulateDoubleBreak: double});
        const expected = context.textAfterPos(pos, bias);
        const units = Array.from({length: expected.length}, (_, i) => expected.charCodeAt(i));
        const last = units.at(-1);
        const scalarPrefix = last >= 0xd800 && last <= 0xdbff ? expected.slice(0, -1) : expected;
        const offsets = new Map([[0, 0]]);
        let unit = 0, byte = 0;
        for (const scalar of source.match(/\r\n|[\s\S]/gu)) {
            unit += scalar === '\r\n' ? 1 : scalar.length;
            offsets.set(unit, byte += Buffer.byteLength(scalar));
        }
        assert(offsets.has(pos) && (at === undefined || offsets.has(at)));
        console.log(JSON.stringify({name, source, position: offsets.get(pos), bias, simulated: offsets.get(at), double, units, scalarPrefix}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
