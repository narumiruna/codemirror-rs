// node crates/state/tests/fixtures/utf16_text_cursor.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const archives = resolve(process.argv[2]);
realpathSync(join(archives, '@codemirror__state', 'state-6.7.6.tgz'));
realpathSync(join(archives, '@marijn__find-cluster-break', 'find-cluster-break-1.0.4.tgz'));
const root = mkdtempSync(join(tmpdir(), 'codemirror-utf16-cursor.'));
try {
    const {load} = pinnedModules(archives, root);
    const {Text} = await load('@codemirror/state');
    const H = 0xd83d, L = 0xde00, CR = 13, LF = 10;
    const lines = (...chunks) => chunks.map(chunk => [0, chunk]);
    const makeDoc = recipe => Text.of(recipe.map(([count, tail]) =>
        'a'.repeat(count) + String.fromCharCode(...tail)));
    const zeros = count => Array(count).fill(0);
    const record = cursor => [Array.from({length: cursor.value.length}, (_, i) =>
        cursor.value.charCodeAt(i)), cursor.lineBreak, cursor.done];

    const empty = lines([]);
    const breaks = lines([], [], []);
    const mixed = lines([], [H, L, CR, LF], [], [H, 65], [L, LF], []);
    const pairs = lines([97, H, L, 98, H, L, 99]);
    const three = lines([97, 98], [99, 100], [101, 102]);
    const leaf = [[1023, [H, L, CR, LF]], [0, []], [0, [LF, H]], [0, []]];
    const tree = Array.from({length: 70}, (_, i) => [0, i % 11 === 0 ? [65 + i, H] : []]);
    tree[31] = [0, [L, LF]];
    tree[32] = [0, [CR, H, L]];
    const branch = makeDoc(tree).line(32).to;

    for (const [name, recipe, mode, skips] of [
        ['empty forward', empty, 1, [0, -8, 9]],
        ['empty reverse', empty, -1, [0, -8, 9]],
        ['breaks only forward', breaks, 1, zeros(4)],
        ['breaks only reverse', breaks, -1, zeros(4)],
        ['stored breaks and lone surrogates forward', mixed, 1, zeros(10)],
        ['stored breaks and lone surrogates reverse', mixed, -1, zeros(10)],
        ['content LF next to stored LF', lines([], [LF], []), 1, zeros(5)],
        ['raw forward split, finish, rewind', mixed, 1, [2, -2, 99, -2, -100, 0, 0]],
        ['raw reverse split, finish, rewind', mixed, -1, [10, -1, 99, -2, -100, 0, 0]],
        ['range forward split at both ends', pairs, [2, 5], [0, 0, -1]],
        ['range reverse split at both ends', pairs, [5, 2], [0, -1, 0]],
        ['range forward across stored breaks', mixed, [2, 12], zeros(10)],
        ['range reverse across stored breaks', mixed, [12, 2], zeros(10)],
        ['range with a stored break only', mixed, [5, 6], [0, 0, -1]],
        ['range with a content LF only, reverse', mixed, [5, 4], [0, 0, -1]],
        ['collapsed range inside a pair', pairs, [2, 2], [-1, 0, 5]],
        ['range forward initial positive skips into pair', pairs, [1, 6], [1, 0, -2]],
        ['range forward initial negative doubles start', pairs, [1, 6], [-20, 0, -1]],
        ['range forward negative after entry', mixed, [2, 10], [0, -2, 1, 0, 0, -3]],
        ['range forward skip at endpoint', three, [1, 4], [0, 0, 0, -3, 0]],
        ['range reverse positive starts at doc end', three, [4, 0], [1, 0, 9, 0, 0, 0, -1]],
        ['range reverse negative skips into pair', pairs, [3, 1], [-2, 0, 0, -1]],
        ['range reverse positive skip capped after entry', three, [7, 1], [0, 99, 0, -2, 0, 0]],
        ['range reverse rewind at upper bound', three, [4, 0], [-1, 1, 0, 0, 0, 0]],
        ['range reverse negative logical position past EOF', mixed, [12, 1], [-100, -100, 0, 1, -1, 0]],
        ['range reverse can continue after done before endpoint', three, [1, 0], [-12, -12, 0, -1, 0]],
        ['range forward across a unit-tree leaf seam', leaf, [1024, 1032], zeros(8)],
        ['range reverse across a unit-tree leaf seam', leaf, [1032, 1024], zeros(8)],
        ['whole line spanning unit-tree leaves is one chunk', leaf, 1, [0, 0]],
        ['range forward across a pinned tree seam', tree, [branch - 2, branch + 5], zeros(7)],
        ['range reverse across a pinned tree seam', tree, [branch + 5, branch - 2], zeros(7)],
        ['raw skip and rewind across a pinned tree seam', tree, 1, [branch, 0, -5, 0, 4, -11, 0]],
    ]) {
        const doc = makeDoc(recipe);
        const cursor = Array.isArray(mode) ? doc.iterRange(...mode) : doc.iter(mode);
        const initial = record(cursor);
        assert.deepEqual(initial, [[], false, false], name);
        const steps = skips.map(skip => [skip, ...record(cursor.next(skip))]);
        console.log(JSON.stringify({name, recipe, mode, initial, steps}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
