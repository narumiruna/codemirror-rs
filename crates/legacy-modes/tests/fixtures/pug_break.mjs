// Replay: node crates/legacy-modes/tests/fixtures/pug_break.mjs <archive directory>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {dirname, join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'supply a directory of pinned npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'legacy-pug-break.'));
try {
    const {pins, install, load} = pinnedModules(archives, scratch);
    for (const name of ['@codemirror/legacy-modes', '@codemirror/streamparser']) {
        const archive = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${pins.get(name).version}.tgz`);
        assert.ok(existsSync(archive), `missing local archive: ${archive}`);
    }
    const root = dirname(install('@codemirror/legacy-modes').path);
    const {pug} = await import(pathToFileURL(join(root, 'mode', 'pug.js')));
    const {StringStream} = await load('@codemirror/streamparser');
    const attr = value => `p(data=${value} title=label)`;
    const editable = word => `| prefix 🧪\r\np(data=function(){ ${word} (ok) { break; } }\r\n  title=label)\r\nspan(hidden)`;
    for (const [id, source] of [
        ['function', attr('function(){ break }')],
        ['if-is-not-a-target', attr('() => { if (ok) { break; } }')],
        ['label-is-not-an-unlabeled-target', attr('function(){ block: { break; } }')],
        ['valid-labeled-break', attr('function(){ block: { break block; } }')],
        ['valid-while', attr('function(){ while (ok) { if (ready) break; } }')],
        ['valid-for', attr('function(){ for (;;) break; }')],
        ['valid-for-of', attr('function(){ for (const item of items) break; }')],
        ['valid-for-in', attr('function(){ for (const key in obj) break; }')],
        ['valid-do', attr('function(){ do break; while (ok); }')],
        ['valid-switch', attr('function(){ switch (value) { case 0: break; default: break; } }')],
        ['after-loop', attr('function(){ while (ok) {} break; }')],
        ['after-switch', attr('function(){ switch (value) {} break; }')],
        ['nested-arrow', attr('function(){ while (ok) f = () => { break; }; }')],
        ['nested-function-expression', attr('function(){ while (ok) f = function(){ break; }; }')],
        ['nested-function-declaration', attr('function(){ while (ok) { function f(){ break; } } }')],
        ['nested-object-method', attr('function(){ while (ok) obj = { run(){ break; } }; }')],
        ['nested-class-method', attr('function(){ while (ok) { class C { run(){ break; } } } }')],
        ['nested-static-block', attr('function(){ while (ok) { class C { static { break; } } } }')],
        ['valid-nested-targets', attr('function(){ while (ok) { const f = () => { for (;;) break; }; break; } }')],
        ['strings-comments-and-properties', attr('function(){ /* break */ return { break: "break" }; }')],
        ['edit-invalid', editable('if')],
        ['edit-valid', editable('while')],
    ]) {
        const state = pug.startState(2);
        const tokens = [];
        let offset = 0;
        for (const segment of source.split(/(?<=\n)/)) {
            const line = segment.replace(/\r?\n$/, '');
            const stream = new StringStream(line, 4, 2);
            while (!stream.eol()) {
                stream.start = stream.pos;
                // Upstream constructs a Function for syntax validation but does not call it.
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
