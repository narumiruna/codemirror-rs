// node crates/state/tests/fixtures/change_set_invert_scope.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'change-set-invert-scope.'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), scratch);
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    const {ChangeSet, Text} = await load('@codemirror/state');
    const cases = [
        {name: 'identity on empty text', source: '', edits: [], peers: ['z']},
        {name: 'identity with Unicode', source: 'a😀\r\nx', edits: [], peers: ['a😀\r\n', 'b🦊\r\nyz', 'b🦊\r\ny']},
        {name: 'insertion with a trailing gap', source: 'abcd', edits: [[1, 1, '😀']], peers: ['a🦊bc', 'a🦊bcde', 'a🦊bcy']},
        {name: 'deletion with a trailing gap', source: 'a😀bcd', edits: [[1, 3, '']], peers: ['abc', 'abcde', 'abcy']},
        {name: 'replacements with mixed endings', source: 'a😀\r\nbéz', edits: [[1, 3, '字\r\n'], [6, 7, '🌿']],
            peers: ['a字\r\n\r\nb🌿', 'a字\r\n\r\nb🌿z!', 'a語\r\n\r\nb🌱y']},
        {name: 'decoded split gap', source: 'abcde', wire: [2, 3], peers: ['abcd', 'abcdef', 'uvwxy']},
    ];
    const text = source => Text.of(source.split('\n')); // Keep CR in the content; LF alone is a separator.
    const byteAt = (str, pos) => Buffer.byteLength(str.slice(0, pos));
    for (const {name, source, edits, wire, peers} of cases) {
        const before = text(source);
        const forward = wire ? ChangeSet.fromJSON(wire) : ChangeSet.of(
            edits.map(([from, to, insert]) => ({from, to, insert})), before.length, '\n');
        const after = forward.apply(before);
        const inverse = forward.invert(before);
        assert.equal(inverse.apply(after).toString(), source);
        assert.throws(() => inverse.mapPos(after.length + 1), RangeError);
        const attempts = peers.map(peer => {
            try {
                return [peer, inverse.apply(text(peer)).toString()];
            } catch (error) {
                assert(error instanceof Error && /wrong length/.test(error.message), error);
                return [peer, null];
            }
        });
        console.log(JSON.stringify({name, source,
            edits: edits?.map(([from, to, insert]) => [byteAt(source, from), byteAt(source, to), insert]),
            wire, after: after.toString(), inverse: inverse.toJSON(), attempts}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
