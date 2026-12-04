// node crates/state/tests/fixtures/utf16_text_clip.mjs <archive-root>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-unit-text-clip.'));
const lines = doc => JSON.stringify(doc.toJSON());
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {Text} = await load('@codemirror/state');
    const insert = Text.of(['\udc00X', '', 'Y\r']);
    for (const doc of [Text.empty, Text.of(['😀\ud800\r\nX']), Text.of(['\ud800', '', 'A\nB']),
        Text.of(Array.from({length: 41}, (_, i) => i % 7 === 0 ? '' : `L${i}\ud800`)),
        Text.of(['x'.repeat(1023) + '😀', '\udc00', ''])]) {
        const end = doc.length;
        const ranges = [[-5, -7], [-5, 0], [-5, end + 5], [0, -4], [0, end], [1, 0], [1, 2],
            [2, 1], [end - 1, end + 30], [end + 1, end - 1], [end + 6, end + 99],
            [Math.floor(end / 2), -1], [1024, 1025], [1024, 1026]];
        console.log(JSON.stringify({source: lines(doc), insert: lines(insert), cases: ranges.map(([from, to]) => ({
            from, to, slice: lines(doc.slice(from, to)), replace: lines(doc.replace(from, to, insert)),
            delete: lines(doc.replace(from, to, Text.empty)),
        }))}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
