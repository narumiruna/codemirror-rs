// Capture: node crates/legacy-modes/tests/fixtures/haskell_character_literals.mjs <archive directory>
// Haskell source is only passed to the tokenizer, never evaluated.
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {dirname, join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'supply a directory of pinned npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'legacy-haskell-characters.'));
try {
    const {pins, install, load} = pinnedModules(archives, scratch);
    for (const name of ['@codemirror/legacy-modes', '@codemirror/streamparser']) {
        const file = `${name.split('/').at(-1)}-${pins.get(name).version}.tgz`;
        const archive = join(archives, name.replace('/', '__'), file);
        assert.ok(existsSync(archive), `missing local archive: ${archive}`);
    }
    const root = dirname(install('@codemirror/legacy-modes').path);
    const {haskell} = await import(pathToFileURL(join(root, 'mode', 'haskell.js')));
    const {StringStream} = await load('@codemirror/streamparser');
    const editable = character => `-- 🧪\r\nvalue = '${character}' -- note\r\nnext = 42`;
    for (const [id, source] of [
        ['ascii', "x = 'a'"],
        ['bmp', "x = 'β'"],
        ['escapes', String.raw`x = ['\n', '\'', '\\']`],
        ['non-bmp', "x = '🧪'"],
        ['escaped-non-bmp', String.raw`x = '\🧪'`],
        ['quote-recovery', "x = '🧪'a'"],
        ['no-closer', "x = '🧪 next"],
        ['double-quoted', String.raw`x = "🧪\🧪"`],
        ['edit-bmp', editable('β')],
        ['edit-non-bmp', editable('🧪')],
    ]) {
        const state = haskell.startState(2);
        const tokens = [];
        let offset = 0;
        for (const segment of source.split(/(?<=\n)/)) {
            const line = segment.replace(/\r?\n$/, '');
            // A token that ends between surrogate halves owns the whole scalar.
            // Drop any range that becomes empty after this UTF-8 projection.
            const bytes = [offset];
            for (const scalar of line) {
                const end = bytes.at(-1) + Buffer.byteLength(scalar);
                for (let i = 0; i < scalar.length; i++) bytes.push(end);
            }
            const stream = new StringStream(line, 4, 2);
            while (!stream.eol()) {
                stream.start = stream.pos;
                const style = haskell.token(stream, state);
                assert.ok(stream.pos > stream.start && stream.pos <= line.length, id);
                const from = bytes[stream.start], to = bytes[stream.pos];
                if (from !== to) tokens.push([from, to, style ?? null]);
            }
            offset += Buffer.byteLength(segment);
        }
        console.log(JSON.stringify({id, source, tokens}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
