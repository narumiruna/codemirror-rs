// Capture: node crates/legacy-modes/tests/fixtures/pug_escaped_labels.mjs <archive directory>
// The pinned mode constructs functions to check syntax. It never calls them.
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {dirname, join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'supply a directory of pinned npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'legacy-pug-escaped-labels.'));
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
    const attr = body => `p(data=function(){ ${body} } title=label)`;
    const editable = digit => `| prefix 🧪\r\np(data=function(){ outer: { \\u006${digit}uter: {} } }\r\n  title=label)\r\nspan(hidden)`;
    for (const [id, source] of [
        ['duplicate-fixed', attr(String.raw`outer: \u006Futer: {}`)],
        ['duplicate-braced', attr(String.raw`outer: { o\u{000075}ter: {} }`)],
        ['duplicate-two-spellings', attr(String.raw`\u006futer: { out\u{65}r: {} }`)],
        ['duplicate-bmp', attr(String.raw`élan: \u00E9lan: {}`)],
        ['distinct', attr(String.raw`outer: \u006euter: {}`)],
        ['no-normalization', attr(String.raw`élan: e\u0301lan: {}`)],
        ['sibling-reuse', attr(String.raw`outer: {} \u006futer: {}`)],
        ['function-reuse', attr(String.raw`outer: { function f() { \u006futer: {} } }`)],
        ['escaped-break', attr(String.raw`outer: { break \u006Futer; }`)],
        ['escaped-break-target', attr(String.raw`\u{6f}uter: { break outer; }`)],
        ['escaped-continue', attr(String.raw`\u006futer: while (ok) { continue ou\u0074er; }`)],
        ['different-target', attr(String.raw`outer: while (ok) { continue \u006euter; }`)],
        ['nonloop-target', attr(String.raw`outer: { while (ok) { continue \u006futer; } }`)],
        ['supplementary-label', attr(String.raw`\u{10400}x: { break 𐐀x; }`)],
        ['joiner-continuation', attr(String.raw`x\u200cy: { break x\u200Cy; }`)],
        ['digit-continuation', attr(String.raw`x\u0031: { break x1; }`)],
        ['digit-start', attr(String.raw`\u0031x: {}`)],
        ['joiner-start', attr(String.raw`\u200cx: {}`)],
        ['surrogate-pair-escapes', attr(String.raw`\uD801\uDC00x: {}`)],
        ['out-of-range', attr(String.raw`\u{110000}: {}`)],
        ['escaped-reserved', attr(String.raw`\u0069f: {}`)],
        ['escaped-reserved-enum', attr(String.raw`\u0065num: {}`)],
        ['escaped-statement', attr(String.raw`outer: { br\u0065ak outer; }`)],
        ['escaped-string-and-regexp', attr(String.raw`\u006futer: { let str = '\u0066'; let re = /\u0066/; break outer; }`)],
        ['edit-duplicate', editable('f')],
        ['edit-distinct', editable('e')],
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
