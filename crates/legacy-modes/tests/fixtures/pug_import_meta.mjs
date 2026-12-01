// Capture with: node crates/legacy-modes/tests/fixtures/pug_import_meta.mjs <archive directory>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {dirname, join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'supply a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'legacy-pug-import-meta.'));
try {
    const {install, load} = pinnedModules(resolve(process.argv[2]), scratch);
    const root = dirname(install('@codemirror/legacy-modes').path);
    const {pug} = await import(pathToFileURL(join(root, 'mode', 'pug.js')));
    const {StringStream} = await load('@codemirror/streamparser');
    const editable = value => `| prefix 🧪\r\np(data=${value}\r\n  title=label)\r\nspan(hidden)`;
    for (const [id, source] of [
        ['direct', 'p(data=import.meta.url title=label)'],
        ['nested', 'p(data=[import.meta.url] title=label)'],
        ['spaced', 'p(data=import /* origin */ . meta.url title=label)'],
        ['unescaped', 'p(data!=import.meta.url, title=label)'],
        ['function', 'p(data=() => import.meta.url title=label)'],
        ['member', 'p(data=options.import.meta title=label)'],
        ['string', 'p(data="import.meta.url" title=label)'],
        ['comment', 'p(data=42 /* import.meta */ title=label)'],
        ['dynamic-import', 'p(data=import("./values.js") title=label)'],
        ['new-target', 'p(data=new.target title=label)'],
        ['edit-before', editable('import.meta.url')],
        ['edit-after', editable('config.meta.url')],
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
