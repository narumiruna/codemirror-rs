// Replay: node crates/legacy-modes/tests/fixtures/pug_regexp_flags.mjs <archive directory>
// Pug asks Function to compile attribute text for syntax; it never invokes the result.
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {dirname, join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'supply a directory of pinned npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'legacy-pug-regexp-flags.'));
try {
    const {pins, install, load} = pinnedModules(archives, scratch);
    for (const name of ['@codemirror/legacy-modes', '@codemirror/streamparser']) {
        const {version} = pins.get(name);
        const archive = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert.ok(existsSync(archive), `missing local archive: ${archive}`);
    }
    const root = dirname(install('@codemirror/legacy-modes').path);
    const {pug} = await import(pathToFileURL(join(root, 'mode', 'pug.js')));
    const {StringStream} = await load('@codemirror/streamparser');
    const attribute = expression => `p(data=(${expression}) title=label)`;
    const editable = flags => `| prefix 🧪\r\np(data=(/item/${flags})\r\n  title=label)\nspan(hidden)`;
    for (const [id, source] of [
        ['duplicate-flag', attribute('/item/gg')],
        ['duplicate-nonadjacent-flag', attribute('/item/gig')],
        ['unknown-flag', attribute('/item/z')],
        ['uppercase-flag', attribute('/item/G')],
        ['conflicting-unicode-flags', attribute('/item/uv')],
        ['unicode-sets-flag', attribute('/item/v')],
        ['indices-flag', attribute('/item/d')],
        ['distinct-flags-and-escaped-slash', attribute(String.raw`/a\/b/ig`)],
        ['slash-in-character-class', attribute('/[/]/gi')],
        ['no-flags', attribute('/item/')],
        ['division-control', attribute('count / width / size')],
        ['string-control', attribute('"/item/gg"')],
        ['edit-invalid', editable('gg')],
        ['edit-valid', editable('gi')],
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
