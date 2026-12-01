// Capture: node crates/legacy-modes/tests/fixtures/pug_optional_chain.mjs <archive directory>
// The pinned mode constructs functions to check syntax. It never calls them.
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {dirname, join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'supply a directory of pinned npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'legacy-pug-optional-chain.'));
try {
    const {pins, install, load} = pinnedModules(archives, scratch);
    for (const name of ['@codemirror/legacy-modes', '@codemirror/streamparser']) {
        const file = `${name.split('/').at(-1)}-${pins.get(name).version}.tgz`;
        const archive = join(archives, name.replace('/', '__'), file);
        assert.ok(existsSync(archive), `missing local archive: ${archive}`);
    }
    const root = dirname(install('@codemirror/legacy-modes').path);
    const {pug} = await import(pathToFileURL(join(root, 'mode', 'pug.js')));
    const {StringStream} = await load('@codemirror/streamparser');
    const attr = expr => `p(data=function(){ return ${expr}; } title=label)`;
    const editable = question => `| prefix 🧪\r\np(data=function(){ return obj${question}.value = 1; }\r\n  title=label)\r\nspan(hidden)`;
    for (const [id, source] of [
        ['assign', attr('obj?.value = 1')],
        ['assign-through-call', attr('obj?.fn().value ||= 1')],
        ['assign-through-index', attr('obj?.[key].value += 1')],
        ['assign-from-chain', attr('obj.value = other?.value')],
        ['assign-grouped-base', attr('(obj?.inner).value = 1')],
        ['assign-in-index', attr('obj[other?.key] = 1')],
        ['assign-in-call-argument', attr('get(obj?.inner).value = 1')],
        ['postfix', attr('obj?.value /* comment */ ++')],
        ['postfix-grouped-target', attr('((obj?.value))++')],
        ['prefix', attr('-- /* comment */ obj?.value')],
        ['prefix-grouped-base', attr('++(obj?.inner).value')],
        ['ordinary-unary', attr('delete obj?.value')],
        ['new', attr('new /* comment */ obj?.Ctor()')],
        ['new-optional-call', attr('new obj?.()')],
        ['new-grouped', attr('new (obj?.Ctor)()')],
        ['optional-after-new', attr('new Ctor()?.field')],
        ['new-with-optional-index', attr('new constructors[obj?.key]()')],
        ['tag', attr('obj?.tag`text`')],
        ['tag-through-call', attr('obj?.fn().tag`text`')],
        ['tag-grouped', attr('(obj?.tag)`text`')],
        ['optional-in-template', attr('tag`text ${obj?.value}`')],
        ['edit-invalid', editable('?')],
        ['edit-valid', editable('')],
    ]) {
        const state = pug.startState(2);
        const tokens = [];
        let offset = 0;
        for (const segment of source.split(/(?<=\n)/)) {
            const line = segment.replace(/\r?\n$/, '');
            const stream = new StringStream(line, 4, 2);
            while (!stream.eol()) {
                stream.start = stream.pos;
                const style = pug.token(stream, state);
                assert.ok(stream.pos > stream.start, `${id}: Pug tokenizer did not advance`);
                const byte = index => offset + Buffer.byteLength(line.slice(0, index));
                tokens.push([byte(stream.start), byte(stream.pos), style ?? null]);
            }
            offset += Buffer.byteLength(segment);
        }
        console.log(JSON.stringify({id, source, tokens}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
