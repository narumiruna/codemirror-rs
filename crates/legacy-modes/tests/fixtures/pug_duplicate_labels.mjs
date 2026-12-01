// Capture: node crates/legacy-modes/tests/fixtures/pug_duplicate_labels.mjs <archive directory>
// Pug uses the Function constructor to check syntax. It never calls the resulting function.
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {dirname, join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'supply a directory of pinned npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'legacy-pug-duplicate-labels.'));
try {
    const {pins, install, load} = pinnedModules(archives, scratch);
    for (const name of ['@codemirror/legacy-modes', '@codemirror/streamparser']) {
        const archive = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${pins.get(name).version}.tgz`);
        assert.ok(existsSync(archive), `missing local archive: ${archive}`);
    }
    const root = dirname(install('@codemirror/legacy-modes').path);
    const {pug} = await import(pathToFileURL(join(root, 'mode', 'pug.js')));
    const {StringStream} = await load('@codemirror/streamparser');
    const attr = body => `p(data=function(){ ${body} } title=label)`;
    const editable = name => `| prefix 🧪\r\np(data=function(){ outer: { ${name}: {} } }\r\n  title=label)\r\nspan(hidden)`;
    for (const [id, source] of [
        ['duplicate-chain', attr('outer: outer: {}')],
        ['duplicate-in-block', attr('outer: { outer: {} }')],
        ['duplicate-in-conditional', attr('outer: { if (ok) outer: {} }')],
        ['duplicate-with-jump', attr('outer: outer: while (ok) { continue outer; }')],
        ['distinct-labels', attr('outer: inner: {}')],
        ['reuse-after-block', attr('outer: {} outer: {}')],
        ['reuse-in-sibling-branches', attr('if (ok) outer: {} else outer: {}')],
        ['reuse-in-function', attr('outer: { function f() { outer: {} } }')],
        ['reuse-in-arrow', attr('outer: while (ok) { let x = () => { outer: {} }; }')],
        ['reuse-in-object-method', attr('outer: { let x = { run() { outer: {} } }; }')],
        ['reuse-in-class-method', attr('outer: { class X { run() { outer: {} } } }')],
        ['reuse-in-static-block', attr('outer: { class X { static { outer: {} } } }')],
        ['duplicate-within-static-block', attr('class X { static { outer: outer: {} } }')],
        ['property-is-not-label', attr('outer: { let x = {outer: "outer:", other: 1}; }')],
        ['duplicate-unicode', attr('élan: élan: {}')],
        ['distinct-unicode', attr('élan: èlan: {}')],
        ['edit-duplicate', editable('outer')],
        ['edit-distinct', editable('β')],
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
