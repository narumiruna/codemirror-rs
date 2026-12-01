// Capture: node crates/legacy-modes/tests/fixtures/pug_exponentiation.mjs <archive directory>
// The pinned Pug tokenizer compiles attribute text for syntax only. It does not call it.
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {dirname, join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'supply a directory of pinned npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'legacy-pug-exponentiation.'));
try {
    const {pins, install, load} = pinnedModules(archives, scratch);
    for (const name of ['@codemirror/legacy-modes', '@codemirror/streamparser']) {
        const pin = pins.get(name);
        const archive = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${pin.version}.tgz`);
        assert.ok(existsSync(archive), `missing local archive: ${archive}`);
    }
    const root = dirname(install('@codemirror/legacy-modes').path);
    const {pug} = await import(pathToFileURL(join(root, 'mode', 'pug.js')));
    const {StringStream} = await load('@codemirror/streamparser');
    const attr = expr => `p(data=${expr} title=label)`;
    const editable = base => `| prefix 🧪\r\np(data=function(){ return ${base} ** power; }\r\n  title=label)\r\nspan(hidden)`;
    for (const [id, source] of [
        ['negative-base', attr('-x ** y')],
        ['positive-base', attr('+x ** y')],
        ['not-base', attr('!x ** y')],
        ['bitwise-not-base', attr('~x ** y')],
        ['typeof-base', attr('typeof x ** y')],
        ['void-base', attr('void x ** y')],
        ['delete-base', attr('delete x.y ** y')],
        ['await-base', attr('(async function(){ return await x ** y; })')],
        ['await-name', attr('await ** y')],
        ['parenthesized-await', attr('(async function(){ return (await x) ** y; })')],
        ['await-exponent', attr('(async function(){ return x ** await y; })')],
        ['parenthesized-base', attr('(-x) ** y')],
        ['parenthesized-power', attr('-(x ** y)')],
        ['unary-exponent', attr('x ** -y')],
        ['unary-in-chain', attr('x ** -y ** z')],
        ['parenthesized-unary-in-chain', attr('x ** (-y) ** z')],
        ['unary-before-multiplication', attr('x ** -y * z ** w')],
        ['prefix-increment-base', attr('++x ** y')],
        ['prefix-decrement-in-chain', attr('x ** --y ** z')],
        ['postfix-update-base', attr('x++ ** y')],
        ['comment-before-power', attr('-x /* math */ ** y')],
        ['comment-after-power', attr('x ** -y /* math */ ** z')],
        ['operator-in-string', attr('"-x ** y"')],
        ['edit-invalid', editable('-base')],
        ['edit-valid', editable('(-base)')],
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
                assert.ok(stream.pos > stream.start, `${id}: Pug tokenizer did not advance`);
                tokens.push([byte(stream.start), byte(stream.pos), style ?? null]);
            }
            offset += Buffer.byteLength(segment);
        }
        console.log(JSON.stringify({id, source, tokens}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
