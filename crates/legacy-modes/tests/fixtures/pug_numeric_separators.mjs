// Replay: node crates/legacy-modes/tests/fixtures/pug_numeric_separators.mjs <archive directory>
// Pug compiles attribute text with Function to check syntax. It does not call the result.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {dirname, join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'supply a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'legacy-pug-numeric-separators.'));
try {
    const {install, load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const root = dirname(install('@codemirror/legacy-modes').path);
    const {pug} = await import(pathToFileURL(join(root, 'mode', 'pug.js')));
    const {StringStream} = await load('@codemirror/streamparser');
    const attr = expression => `p(data=(${expression}) title=label)`;
    const editable = number => `| prefix 🧪\r\np(data=("é🧪", ${number})\r\n  title=label)\nspan(hidden)`;
    for (const [id, source] of [
        ['adjacent-separators', attr('1__2')],
        ['trailing-separator', attr('12_')],
        ['after-leading-zero', attr('0_1')],
        ['legacy-octal', attr('07_7')],
        ['leading-zero-with-nine', attr('08_9')],
        ['fraction-after-legacy-octal', attr('07.1_2')],
        ['exponent-after-legacy-octal', attr('07e1_2')],
        ['before-decimal-point', attr('1_.5')],
        ['after-decimal-point', attr('1._5')],
        ['before-exponent', attr('1_e2')],
        ['after-exponent', attr('1e_2')],
        ['after-exponent-sign', attr('1e+_2')],
        ['after-hex-prefix', attr('0x_FF')],
        ['after-binary-prefix', attr('0b_10')],
        ['after-octal-prefix', attr('0o_12')],
        ['before-bigint-suffix', attr('12_n')],
        ['before-hex-bigint-suffix', attr('0xA_n')],
        ['decimal-control', attr('1_234.5_6e+7_8 + .1_2')],
        ['radix-control', attr('0xA_E + 0b1_0 + 0o1_7')],
        ['bigint-control', attr('1_2n + 0xA_Bn')],
        ['leading-zero-control', attr('077 + 08.9 + 0.1_2 + 0e1_2')],
        ['non-octal-fraction', attr('08.1_2')],
        ['non-octal-exponent', attr('09e1_2')],
        ['string-comment-and-regexp-control', attr('"1__2" /* 0x_FF */ + /12_n/.source')],
        ['edit-invalid', editable('1__2')],
        ['edit-valid', editable('1_42')],
    ]) {
        const state = pug.startState(2);
        const tokens = [];
        let offset = 0;
        for (const segment of source.split(/(?<=\n)/)) {
            const line = segment.replace(/\r?\n$/, '');
            const stream = new StringStream(line, 4, 2);
            const byte = index => offset + Buffer.byteLength(line.slice(0, index));
            while (!stream.eol()) {
                stream.start = stream.pos;
                const style = pug.token(stream, state);
                assert.ok(stream.pos > stream.start, `${id}: tokenizer did not advance`);
                tokens.push([byte(stream.start), byte(stream.pos), style ?? null]);
            }
            offset += Buffer.byteLength(segment);
        }
        console.log(JSON.stringify({id, source, tokens}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
