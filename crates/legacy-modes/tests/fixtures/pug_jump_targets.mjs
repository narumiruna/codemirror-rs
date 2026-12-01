// Replay: node crates/legacy-modes/tests/fixtures/pug_jump_targets.mjs <archive directory>
// Pug compiles the attribute as a Function body for syntax validation; it never calls that function.
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {dirname, join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'supply a directory of pinned npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'legacy-pug-jump-targets.'));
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
    const editable = label => `| prefix 🧪\r\np(data=function(){ outer: inner: while (ok) { continue ${label}; } }\r\n  title=label)\r\nspan(hidden)`;
    for (const [id, source] of [
        ['break-missing', attr('break missing;')],
        ['break-wrong-label-in-loop', attr('outer: while (ok) break missing;')],
        ['break-after-label', attr('outer: {} break outer;')],
        ['break-block-label', attr('outer: { if (ok) break outer; }')],
        ['break-enclosing-switch-label', attr('outer: switch (value) { default: break outer; }')],
        ['break-label-chain', attr('outer: inner: { break outer; }')],
        ['break-nested-function', attr('outer: { function f(){ break outer; } }')],
        ['break-local-label-in-nested-function', attr('outer: { function f(){ outer: { break outer; } } }')],
        ['break-unicode-label', attr('élan: { break élan; }')],
        ['break-unicode-mismatch', attr('élan: { break èlan; }')],
        ['continue-no-loop', attr('if (ok) continue;')],
        ['continue-after-loop', attr('while (ok) {} continue;')],
        ['continue-switch-only', attr('switch (value) { default: continue; }')],
        ['continue-switch-in-loop', attr('while (ok) { switch (value) { default: continue; } }')],
        ['continue-do', attr('do continue; while (ok);')],
        ['continue-missing-in-loop', attr('while (ok) continue missing;')],
        ['continue-after-label', attr('outer: while (ok) {} for (;;) continue outer;')],
        ['continue-block-label', attr('outer: { while (ok) continue outer; }')],
        ['continue-switch-label', attr('while (ok) { outer: switch (value) { default: continue outer; } }')],
        ['continue-chain-to-block', attr('outer: inner: { while (ok) continue outer; }')],
        ['continue-chain-to-for-of', attr('outer: /* comment */ inner: for (const x of items) { continue inner; continue outer; }')],
        ['continue-enclosing-do', attr('outer: do { while (ok) continue outer; } while (ready);')],
        ['continue-nested-arrow', attr('outer: while (ok) f = () => { for (;;) continue outer; };')],
        ['continue-nested-object-method', attr('while (ok) obj = { run(){ continue; } };')],
        ['continue-nested-class-method', attr('while (ok) { class C { run(){ continue; } } }')],
        ['continue-static-block', attr('outer: while (ok) { class C { static { continue outer; } } }')],
        ['continue-local-loop-in-nested-function', attr('outer: while (ok) { function f(){ outer: for (;;) continue outer; } }')],
        ['strings-comments-and-properties', attr('/* continue missing; */ return { continue: "break missing;" };')],
        ['edit-missing-label', editable('missing')],
        ['edit-resolved-label', editable('outer')],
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
