// node crates/state/tests/fixtures/unit_change_groups.mjs <archive-root>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-unit-change-groups.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {ChangeSet, Text} = await load('@codemirror/state');
    for (const [name, before, wire] of [
        ['identity', ['A😀Z'], [4]],
        ['split identity', ['A😀Z'], [2, 2]],
        ['stored break and content CRLF', ['A😀Z'], [[1, 'é\r\n'], [1, '', 'z'], [1], 1]],
        ['lone surrogate halves meet within one line', ['A😀Z'], [1, [1, '\ud83d'], [1, '\ude00'], 1]],
        ['stored break separates surrogate halves', ['A😀Z'], [1, [1, '\ud83d', ''], [1, '\ude00'], 1]],
        ['zero unchanged section separates groups', ['A😀Z'], [1, [1, 'a'], 0, [1, 'b'], 1]],
        ['same-position inserts group in order', [''], [[0, '\n'], [0, '', 'x'], [0, 'y']]],
        ['zero replacement retains changed row', ['abc'], [2, [0], 1]],
        ['grouped deletion covers stored breaks', ['x', 'y', 'z'], [1, [1], [1], [1], 1]],
    ]) {
        const set = ChangeSet.fromJSON(wire);
        const rows = (individual) => {
            const result = [];
            set.iterChanges((fromA, toA, fromB, toB, text) => {
                result.push([fromA, toA, fromB, toB, JSON.stringify(text.toJSON())]);
            }, individual);
            return result;
        };
        const output = set.apply(Text.of(before));
        console.log(JSON.stringify({name, wire: JSON.stringify(wire), before: JSON.stringify(before),
            individual: rows(true), grouped: rows(false), after: JSON.stringify(output.toJSON())}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
