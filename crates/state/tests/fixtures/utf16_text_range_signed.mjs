// node crates/state/tests/fixtures/utf16_text_range_signed.mjs <archive-root>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-text-range-signed.'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const {Text} = await load('@codemirror/state');
    const {name, version, integrity} = pins.get('@codemirror/state');
    console.log(JSON.stringify({name, version, integrity}));

    const mixed = ['', '\ud83d\ude00\r\n', '', '\ud800x', '\udc00', ''];
    const end = Text.of(mixed).length;
    const steps = Array(10).fill(0);
    const tree = [...Array(31).fill(''), '\ud83d\ude00\n', '\r\udc00', ''];
    const treeEnd = Text.of(tree).length;
    for (const [name, lines, from, to, skips] of [
        ['past EOF reverse, initial skip enters surrogate pair', mixed, end + 10, 0, [10, 0, -2, 0, 0, 0]],
        ['past EOF reverse, initial negative skip', mixed, end + 4, 2, [-3, 0, 0, 0, 0]],
        ['past EOF forward, rewind after done at physical EOF', mixed, 8, end + 5, [0, 0, 0, 0, 0, -3, -2, 0, 0]],
        ['negative start forward, split surrogate pair at end', mixed, -4, 2, [0, 0, -2, 0]],
        ['negative end reverse, continue at physical BOF', mixed, 3, -4, [0, 0, 0, -1, 0, 10, 0]],
        ['range extends past both edges', mixed, -2, end + 2, steps],
        ['entirely before BOF, forward', mixed, -5, -1, [0, -2, 10]],
        ['entirely before BOF, reverse with an initial skip', mixed, -1, -4, [1, 0, 0, 0, 0, 0, 0]],
        ['entirely after EOF, reverse', mixed, end + 4, end + 1, [0, -2, 10]],
        ['equal negative endpoints', mixed, -2, -2, [0, -1, 5]],
        ['empty document with signed endpoints', [''], 1, -1, [0, -1, -100, 0, 4]],
        ['cross a pinned child seam from outside EOF', tree, treeEnd + 3, 32, [0, 0, -2, 0, 0, 0, 0, 0]],
        ['in-bounds control', mixed, 2, 5, steps],
    ]) {
        const cursor = Text.of(lines).iterRange(from, to);
        const record = () => [units(cursor.value), cursor.lineBreak, cursor.done];
        const initial = record();
        const steps = skips.map(skip => {
            cursor.next(skip);
            return [skip, ...record()];
        });
        console.log(JSON.stringify({name, lines: lines.map(units), from, to, initial, steps}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
