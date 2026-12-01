// Replay with node transaction_spec_base_length.mjs ARCHIVE_ROOT. Both archives must be local.
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from '../../../parity-tests/tests/fixtures/editor_line_offsets.mjs';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const archives = resolve(process.argv[2]);
realpathSync(join(archives, '@codemirror__state', 'state-6.7.6.tgz'));
realpathSync(join(archives, '@marijn__find-cluster-break', 'find-cluster-break-1.0.4.tgz'));
const root = mkdtempSync(join(realpathSync(tmpdir()), 'transaction-spec-base-length-'));
try {
    const {pins, load} = pinnedModules(archives, root);
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    assert.equal(pins.get('@marijn/find-cluster-break').version, '1.0.4');
    const {ChangeSet, EditorState} = await load('@codemirror/state');
    const source = 'a💡\r\nz';
    const edit = {edit: [4, 5, 'é'], head: 5};
    const replace = {edit: [1, 3, 'Ω'], head: 2};

    for (const [id, doc, input, replacement] of [
        ['empty-batch', source, []],
        ['selection-only', source, [{head: 4}]],
        ['raw-edit', source, [edit]],
        ['raw-batch', source, [replace, {...edit, edit: [3, 4, '猫'], head: 4, sequential: true}]],
        ['bound-split-control', source, [{wire: [3, 2], head: 4}]],
        ['filter-empty-batch', source, [edit], []],
        ['filter-raw-edit', source, [edit], [replace]],
        ['empty-document', '', []],
    ]) {
        // Record direct lengths separately from edits. A mapping one unit past
        // the source end must fail even if the transaction makes no edits.
        const outcome = run => {
            try { run(); return 'ok'; }
            catch (error) { return error.name; }
        };
        const peer = doc ? 'b🦊\r\nq' : '';
        const wrong = doc ? ['x', `${doc}!`] : ['x'];
        const {byteAt, units} = projectedOffsets(doc);
        const scope = tr => ({
            length: byteAt(tr.changes.length),
            mappedEnd: projectedOffsets(projectInput(doc, tr)).byteAt(tr.changes.mapPos(units, -1)),
            pastEnd: outcome(() => tr.changes.mapPos(units + 1, -1)),
        });
        const events = [];
        let rewritten;
        function build(specs) {
            let prefix = doc;
            return specs.map(({edit, wire, head, sequential = false}) => {
                const base = sequential ? prefix : doc;
                const offsets = projectedOffsets(base);
                const [from, to, insert] = edit ?? [];
                let result = base;
                let bytes;
                if (edit) {
                    bytes = [offsets.byteAt(from), offsets.byteAt(to), insert];
                    const src = Buffer.from(base);
                    result = Buffer.concat([src.subarray(0, bytes[0]), Buffer.from(insert), src.subarray(bytes[1])]).toString();
                }
                const selection = head == null ? undefined : {anchor: head};
                const spec = {changes: wire ? ChangeSet.fromJSON(wire) : edit ? {from, to, insert} : undefined,
                    selection, sequential};
                const native = {edit: bytes, wire: wire?.map((length, i) => i === 0 ? byteAt(length) : byteAt(units) - byteAt(wire[0])),
                    head: selection && projectedOffsets(result).byteAt(head), sequential};
                prefix = result;
                return {spec, native};
            });
        }
        const original = build(input);
        if (replacement) rewritten = build(replacement);
        const state = EditorState.create({doc, extensions: [
            EditorState.changeFilter.of(tr => { events.push(['change', scope(tr)]); return true; }),
            EditorState.transactionFilter.of(tr => rewritten ? rewritten.map(({spec}) => spec) : tr),
            EditorState.transactionExtender.of(tr => { events.push(['extend', scope(tr)]); return {}; }),
        ]});
        const tr = state.update(...original.map(({spec}) => spec));
        const result = projectInput(doc, tr);
        let start = 0;
        const wire = tr.changes.toJSON().map(section => {
            const change = typeof section !== 'number';
            const end = start + (change ? section[0] : section);
            const length = byteAt(end) - byteAt(start);
            start = end;
            return change ? [length, ...section.slice(1)] : length;
        });
        const peerState = EditorState.create({doc: peer});
        const peerResult = projectInput(peer, peerState.update({changes: tr.changes}));
        console.log(JSON.stringify({id, doc, specs: original.map(({native}) => native),
            replacement: rewritten?.map(({native}) => native),
            result, head: projectedOffsets(result).byteAt(tr.state.selection.main.head), wire, events,
            scope: scope(tr), peer, peerResult, wrong,
            reuse: wrong.map(doc => outcome(() => tr.changes.apply(EditorState.create({doc}).doc))),
            rebase: wrong.map(doc => outcome(() => tr.changes.map(EditorState.create({doc}).changes({from: 0, insert: '_'})))),
        }));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
