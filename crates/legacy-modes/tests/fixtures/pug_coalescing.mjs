// Replay: node crates/legacy-modes/tests/fixtures/pug_coalescing.mjs <archive directory>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {dirname, join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'supply a directory of pinned npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'legacy-pug-coalescing.'));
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
    const editable = op => `| prefix 🧪\r\np(data=a ?? b ${op} c\r\n  title=label)\r\nspan(hidden)`;
    for (const [id, source] of [
        ['mixed-nullish-or', attr('a ?? b || c')],
        ['mixed-or-nullish', attr('a || b ?? c')],
        ['mixed-nullish-and', attr('a ?? b && c')],
        ['mixed-and-nullish', attr('a && b ?? c')],
        ['mixed-nested', attr('wrap(a || b || c ?? d && e)')],
        ['mixed-in-group', attr('a ?? (b ?? c || d)')],
        ['mixed-with-comment', attr('a ?? b /* 🧪 */ || c')],
        ['mixed-unescaped-comma', 'p(data!=a ?? b || c, title=label)'],
        ['nullish-chain', attr('a ?? b ?? c')],
        ['logical-chain', attr('a && b || c')],
        ['grouped-left-nullish', attr('(a ?? b) || c')],
        ['grouped-right-nullish', attr('a && (b ?? c)')],
        ['grouped-left-logical', attr('(a || b) ?? c')],
        ['grouped-right-logical', attr('a ?? (b && c)')],
        ['separate-arguments', attr('wrap(a ?? b, c || d)')],
        ['separate-conditional', attr('a ?? b ? c && d : e')],
        ['logical-assignment', attr('a ||= b ?? c')],
        ['nullish-assignment', attr('a ??= b || c')],
        ['string', attr('"a ?? b || c"')],
        ['comment', attr('a /* ?? */ || b')],
        ['edit-before', editable('||')],
        ['edit-after', editable('??')],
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
