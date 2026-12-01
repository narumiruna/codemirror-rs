// From the repository root: node crates/state/tests/fixtures/change_spec_base_length.mjs ARCHIVE_ROOT
// Compare stdout byte-for-byte with change_spec_base_length.jsonl.
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const archives = resolve(process.argv[2]);
realpathSync(join(archives, '@codemirror__state', 'state-6.7.6.tgz'));
realpathSync(join(archives, '@marijn__find-cluster-break', 'find-cluster-break-1.0.4.tgz'));
const root = mkdtempSync(join(realpathSync(tmpdir()), 'change-spec-base-length-'));
try {
    const {pins, load} = pinnedModules(archives, root);
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    assert.equal(pins.get('@marijn/find-cluster-break').version, '1.0.4');
    const {ChangeSet, EditorState, Text} = await load('@codemirror/state');
    // Split only on LF so existing CR bytes are retained on both sides of the comparison.
    const state = source => EditorState.create({doc: Text.of(source.split('\n'))});
    const byte = (text, at) => Buffer.byteLength(text.slice(0, at));
    const error = (name, message, operation) => {
        try {
            operation();
        } catch (err) {
            assert.equal(err.name, name);
            assert.match(err.message, message);
            return err.name;
        }
        assert.fail(`expected ${name}`);
    };
    for (const [id, builder, source, specs, incompatible] of [
        ['string-replacement', 'flat', 'é😀\r\nz', [[1, 3, '界\r\nQ']], ['é😀\r\n', 'é😀\r\nzz']],
        ['empty-batch', 'flat', 'abc', [], ['ab', 'abcd']],
        ['nested-no-op', 'group', 'éa', [[1, 1, '']], ['é', 'éab']],
        ['prebuilt-set', 'set', 'abcd', [[1, 2, 'XY']], ['abc', 'abcde']],
        ['empty-document', 'group', '', [], ['a']],
    ]) {
        const base = state(source);
        assert.equal(base.doc.toString(), source);
        const edits = specs.map(([from, to, insert]) => ({from, to, insert}));
        const changes = base.changes(builder === 'set' ? [ChangeSet.of(edits, base.doc.length)]
            : builder === 'group' ? [[], [edits]] : edits);
        const applied = changes.apply(base.doc);
        assert.ok(changes.invert(base.doc).apply(applied).eq(base.doc));
        const wrong = incompatible.map(source => {
            const other = state(source);
            const over = other.changes({from: 0, insert: '_'});
            return {source,
                apply: error('RangeError', /wrong length/, () => changes.apply(other.doc)),
                asSpec: error('RangeError', /Mismatched change set length/, () => other.changes([changes])),
                map: error('Error', /Mismatched change set lengths/, () => changes.map(over))};
        });
        console.log(JSON.stringify({id, builder, source,
            edits: specs.map(([from, to, insert]) => [byte(source, from), byte(source, to), insert]),
            applied: applied.toString(), empty: changes.empty,
            mappedEnd: byte(applied.toString(), changes.mapPos(base.doc.length)),
            pastEnd: error('RangeError', /out of range/, () => changes.mapPos(base.doc.length + 1)),
            wrong}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
