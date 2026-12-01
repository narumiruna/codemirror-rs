// node crates/language/tests/fixtures/indent_context_simulated_break.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'codemirror-indent-break.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState} = await load('@codemirror/state');
    const {IndentContext} = await load('@codemirror/language');
    const source = '\t😀x\r\n  本';
    const offsets = [0];
    let units = 0, bytes = 0;
    for (const scalar of source.match(/\r\n|[\s\S]/gu)) {
        units += scalar === '\r\n' ? 1 : scalar.length;
        offsets[units] = bytes += Buffer.byteLength(scalar);
    }
    const byteAt = pos => {
        if (pos == null) return null;
        assert.notEqual(offsets[pos], undefined);
        return offsets[pos];
    };
    const state = EditorState.create({doc: source});
    for (const [name, position, simulateBreak, bias, simulateDoubleBreak = false] of [
        ['no simulation', 0, undefined, 1],
        ['origin before', 0, 0, -1],
        ['origin after', 0, 0, 1],
        ['origin double before', 0, 0, -1, true],
        ['origin double after', 0, 0, 1, true],
        ['past origin', 3, 0, -1],
        ['mid-line before', 3, 3, -1],
        ['mid-line after', 3, 3, 1],
        ['mid-line double', 3, 3, 1, true],
        ['next line start after CRLF', 5, 5, -1],
        ['next line unaffected', 7, 0, 1, true],
    ]) {
        const context = new IndentContext(state, {simulateBreak, simulateDoubleBreak});
        const line = context.lineAt(position, bias);
        console.log(JSON.stringify({name, source, position: byteAt(position),
            breakAt: byteAt(simulateBreak), bias, double: simulateDoubleBreak,
            expected: {
                exposedBreak: byteAt(context.simulatedBreak),
                from: byteAt(line.from), line: line.text, after: context.textAfterPos(position, bias),
                indent: context.lineIndent(position, bias), column: context.column(position, bias),
            },
        }));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
