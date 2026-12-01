// Replay with node change_by_range_base_length.mjs ARCHIVE_ROOT. Both archives must be local.
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const archives = resolve(process.argv[2]);
realpathSync(join(archives, '@codemirror__state', 'state-6.7.6.tgz'));
realpathSync(join(archives, '@marijn__find-cluster-break', 'find-cluster-break-1.0.4.tgz'));
const root = mkdtempSync(join(realpathSync(tmpdir()), 'change-by-range-base-length-'));
try {
    const {pins, load} = pinnedModules(archives, root);
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    assert.equal(pins.get('@marijn/find-cluster-break').version, '1.0.4');
    const {ChangeSet, EditorSelection, EditorState, Text} = await load('@codemirror/state');
    // Split only on LF to preserve the original CR bytes as content.
    const text = source => Text.of(source.split('\n'));
    const byte = (doc, at) => {
        const prefix = doc.sliceString(0, at);
        assert(!/[\uD800-\uDBFF]$/.test(prefix), 'do not split a supplementary scalar');
        return Buffer.byteLength(prefix);
    };
    const errorName = (operation, message) => {
        try {
            operation();
        } catch (err) {
            assert.match(err.message, message);
            return err.name;
        }
        assert.fail(`expected ${message}`);
    };
    // Each edit and replacement cursor uses that range's own result coordinates,
    // except for the edit's endpoints, which use the source document.
    for (const [id, source, peer, cursors, main, edits, heads] of [
        ['single-edit', 'a😀\r\nbc', 'q💡\r\nst', [1], 0, [[1, 3, '界']], [2]],
        ['single-empty', 'abc', 'xyz', [1], 0, [null], [2]],
        ['multi-edit', 'abcdef', 'uvwxyz', [1, 4], 1, [[1, 2, 'XY'], [4, 6, '!']], [3, 5]],
        ['multi-empty', 'é😀\r\nz', 'ö💡\r\nx', [1, 6], 1, [null, null], [3, 6]],
        ['empty-source', '', '', [0], 0, [null], [0]],
        ['bound-split-wire', 'abc', 'xyz', [1], 0, [{wire: [1, [0, 'X'], [0, 'Y'], 1, 1]}], [3]],
    ]) {
        const doc = text(source);
        const state = EditorState.create({doc,
            selection: EditorSelection.create(cursors.map(at => EditorSelection.cursor(at)), main),
            extensions: EditorState.allowMultipleSelections.of(true)});
        const calls = [];
        const spec = state.changeByRange(range => {
            const i = calls.length, edit = edits[i];
            assert.equal(range.head, cursors[i]);
            let changes, input = null;
            if (edit?.wire) {
                changes = ChangeSet.fromJSON(edit.wire);
                input = edit;
            } else if (edit) {
                const [from, to, insert] = edit;
                changes = {from, to, insert: text(insert)};
                input = [byte(doc, from), byte(doc, to), insert];
            }
            const local = state.changes(changes).apply(doc);
            calls.push({at: byte(doc, range.head), edit: input, head: byte(local, heads[i])});
            return {changes, range: EditorSelection.cursor(heads[i])};
        });
        const {changes} = spec;
        const tr = state.update(spec);
        assert(changes.invert(doc).apply(tr.newDoc).eq(doc));
        let offset = 0;
        const wire = changes.toJSON().map(part => {
            const next = offset + (typeof part === 'number' ? part : part[0]);
            const length = byte(doc, next) - byte(doc, offset);
            offset = next;
            return typeof part === 'number' ? length : [length, ...part.slice(1)];
        });
        const shorter = source.replace(/[^]$/u, '');
        const wrong = [source + '_', ...(source.length ? [shorter] : [])].map(source => {
            const other = EditorState.create({doc: text(source)});
            const over = other.changes({from: 0, insert: '?'});
            return {source, apply: errorName(() => other.update(spec).newDoc, /wrong length/),
                map: errorName(() => changes.map(over), /Mismatched change set lengths/)};
        });
        console.log(JSON.stringify({id, source, peer, main, calls, wire, empty: changes.empty,
            mappedEnd: byte(tr.newDoc, changes.mapPos(doc.length)),
            pastEnd: errorName(() => changes.mapPos(doc.length + 1), /out of range/),
            result: tr.newDoc.toString(), peerResult: changes.apply(text(peer)).toString(),
            heads: tr.state.selection.ranges.map(range => byte(tr.newDoc, range.head)),
            resultMain: tr.state.selection.mainIndex, wrong}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
