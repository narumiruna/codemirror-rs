// Replay with node change_desc_range_groups.mjs ARCHIVE_ROOT.
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const archives = resolve(process.argv[2]);
// Require both archives locally so the pin loader cannot download them.
realpathSync(join(archives, '@codemirror__state', 'state-6.7.6.tgz'));
realpathSync(join(archives, '@marijn__find-cluster-break', 'find-cluster-break-1.0.4.tgz'));
const root = mkdtempSync(join(realpathSync(tmpdir()), 'change-desc-range-groups-'));
try {
    const {ChangeDesc} = await pinnedModules(archives, root).load('@codemirror/state');
    for (const [id, before, after, sections] of [
        ['unchanged', 'abc', 'abc', [3, -1]],
        ['adjacent-deletions-insertions-and-replacements', '12345678', '1BCDEF56I8',
            [1, -1, 2, 0, 0, 2, 1, 3, 2, -1, 0, 1, 1, 0, 1, -1]],
        ['insertions-at-start-and-empty-replacement', 'abcDEF', 'XYZabc',
            [0, 1, 0, 2, 2, -1, 0, 0, 1, -1, 1, 0, 2, 0]],
        ['split-unchanged-sections', 'abcdefgH', 'abcde!?fH',
            [2, -1, 3, -1, 0, 2, 1, -1, 1, 0, 1, -1]],
        ['utf8-byte-widths', 'a🙂βZ🏁!', 'a字🚀Zé!', [1, -1, 2, 0, 1, 3, 1, -1, 2, 1, 1, -1]],
    ]) {
        const desc = ChangeDesc.fromJSON(sections);
        const byte = (text, pos) => Buffer.byteLength(text.slice(0, pos));
        const capture = output => (fromA, toA, fromB, toB) => output.push([
            byte(before, fromA), byte(before, toA), byte(after, fromB), byte(after, toB),
        ]);
        const individual = [], grouped = [];
        desc.iterChangedRanges(capture(individual), true);
        desc.iterChangedRanges(capture(grouped));
        console.log(JSON.stringify({id, before, after, sections, individual, grouped}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
