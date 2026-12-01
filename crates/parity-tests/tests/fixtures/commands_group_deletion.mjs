// Run: node crates/parity-tests/tests/fixtures/commands_group_deletion.mjs <archive directory>
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';

assert.equal(process.argv.length, 3, 'expected a directory of SHA-512-pinned npm archives');
const scratch = mkdtempSync(join(realpathSync(tmpdir()), 'cm-group-deletion.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState, EditorSelection, RangeSet, Transaction} = await load('@codemirror/state');
    const {Decoration, Direction, EditorView} = await load('@codemirror/view');
    const {deleteGroupForward, deleteGroupBackward, deleteGroupForwardWin} = await load('@codemirror/commands');
    const commands = {forward: deleteGroupForward, backward: deleteGroupBackward, windows: deleteGroupForwardWin};
    const cases = [
        {name: 'forward into an atom', command: 'forward', source: 'aa [chip] zz', before: [[0, 0]], atoms: [[[0, 9]]]},
        {name: 'backward into an atom', command: 'backward', source: 'aa [chip] zz', before: [[12, 12]], atoms: [[[3, 12]]]},
        {name: 'atom edge is not interior', command: 'forward', source: 'aa [chip] zz', before: [[0, 0]], atoms: [[[2, 9]]]},
        {name: 'ordered deletion visits sets once', command: 'forward', source: 'ab cd ef gh', before: [[0, 0]], atoms: [[[4, 9]], [[1, 6]]]},
        {name: 'reverse the two sets', command: 'forward', source: 'ab cd ef gh', before: [[0, 0]], atoms: [[[1, 6]], [[4, 9]]]},
        {name: 'windows walks then repeats motion skips', command: 'windows', source: 'ab cd ef gh', before: [[0, 0]], atoms: [[[4, 9]], [[1, 6]]]},
        {name: 'windows visual forward can delete backward into an atom', command: 'windows', source: 'a אבג-ד e', before: [[6, 6]], atoms: [[[3, 6]]]},
        {name: 'windows from a bidi run and a later forward caret', command: 'windows', source: 'a אבג-ד e', before: [[6, 6], [8, 8]]},
        {name: 'windows from a right-to-left line', command: 'windows', source: 'אבג one  two', before: [[10, 10]], rtl: true},
        {name: 'windows whitespace stops before next group', command: 'windows', source: 'aa  bb', before: [[2, 2]]},
        {name: 'windows selection needs no cluster walk', command: 'windows', source: 'aa [chip] zz', before: [[7, 5]], atoms: [[[3, 9]]]},
        {name: 'reversed selection expands both endpoints', command: 'backward', source: 'left middle right', before: [[15, 2]], atoms: [[[0, 4], [12, 17]]]},
        {name: 'selections and carets merge their deletions', command: 'forward', source: 'ab [chip] | ef gh', before: [[0, 0], [7, 5], [12, 12]], main: 2, atoms: [[[1, 9]]]},
        {name: 'unicode and positional word characters', command: 'forward', source: '猫-犬 😀 rest', before: [[0, 0]], wordChars: '-'},
        {name: 'single space is skipped in a backward group', command: 'backward', source: 'cat! dog tail', before: [[9, 9]]},
        {name: 'two spaces form their own group', command: 'forward', source: 'cat  dog', before: [[3, 3]]},
        {name: 'forward treats punctuation joined to a word as part of the word', command: 'forward', source: '!\u200dalpha rest', before: [[0, 0]]},
        {name: 'backward treats punctuation joined to a word as part of the word', command: 'backward', source: 'left !\u200dalpha rest', before: [[12, 12]]},
        {name: 'a prepend character does not join the following word', command: 'forward', source: '\u0600alpha rest', before: [[0, 0]]},
        {name: 'a joiner at line end does not consume the break', command: 'forward', source: 'a!\u200d\r\nnext', before: [[1, 1]]},
        {name: 'delete CRLF, keep other breaks', command: 'forward', source: '猫😀\r\nabc\rDEF\nend', before: [[3, 3]]},
        {name: 'expand after deleting a lone CR', command: 'backward', source: '猫😀\r\nabc\rDEF\nend', before: [[8, 8]], atoms: [[[6, 10]]]},
        {name: 'read-only blocks the command', command: 'windows', source: 'one two', before: [[0, 0]], readOnly: true},
        {name: 'no group before start', command: 'backward', source: 'one', before: [[0, 0]], atoms: [[[0, 3]]]},
        {name: 'no visual group after end', command: 'windows', source: 'one', before: [[3, 3]]},
    ];
    const phrase = 'Selected text removed';
    for (const {name, command, source, before, main = 0, atoms = [], rtl = false, readOnly = false, wordChars = ''} of cases) {
        const config = {doc: source, selection: EditorSelection.create(
            before.map(([a, h]) => EditorSelection.range(a, h)), main), extensions: [
            EditorState.allowMultipleSelections.of(true), EditorState.readOnly.of(readOnly),
            EditorState.phrases.of({'Selection deleted': phrase}),
            EditorState.languageData.of(() => [{wordChars}]),
        ]};
        const state = EditorState.create(config);
        const commandState = EditorState.create({...config, extensions: [config.extensions,
            ...atoms.map(ranges => {
                const set = RangeSet.of(ranges.map(([from, to]) => Decoration.mark({}).range(from, to)));
                return EditorView.atomicRanges.of(() => set);
            }),
        ]});
        const {byteAt} = projectedOffsets(source);
        const position = range => [byteAt(range.anchor), byteAt(range.head)];
        const calls = [];
        let transaction;
        // Use the real view prototype for the instanceof test in deleteBy and
        // run its real bidi and cluster walk. Supply only the base direction;
        // these commands do not need a DOM or measured layout.
        const stub = state => Object.assign(Object.create(EditorView.prototype), {
            viewState: {state}, bidiCache: [], textDirectionAt: () => rtl ? Direction.RTL : Direction.LTR,
        });
        const raw = stub(state);
        const superMove = EditorView.prototype.moveByChar;
        const view = Object.assign(stub(commandState), {
            dispatch: tr => { assert.equal(transaction, undefined); transaction = tr; },
            moveByChar(start, forward, predicate) {
                assert.equal(forward, true);
                const clusters = [];
                const endpoint = raw.moveByChar(start, forward, first => {
                    clusters.push([first, true]);
                    const accept = predicate(first);
                    return next => {
                        const accepted = accept(next);
                        clusters.push([next, accepted]);
                        return accepted;
                    };
                });
                calls.push({start: byteAt(start.head), target: byteAt(endpoint.head), clusters});
                return superMove.call(this, start, forward, predicate);
            },
        });
        const handled = commands[command](view);
        assert.equal(handled, !!transaction);
        const row = {name, command, source, before: commandState.selection.ranges.map(position), main,
            atoms: atoms.map(set => set.map(([a, b]) => [byteAt(a), byteAt(b)])), readOnly, wordChars, calls, handled};
        if (transaction) {
            const output = projectInput(source, transaction);
            const afterAt = projectedOffsets(output).byteAt;
            const changes = [];
            transaction.changes.iterChanges((a, b, _from, _to, inserted) => {
                assert.equal(inserted.length, 0);
                changes.push([byteAt(a), byteAt(b)]);
            });
            Object.assign(row, {output, changes, event: transaction.annotation(Transaction.userEvent), scroll: transaction.scrollIntoView,
                announcement: transaction.effects.find(effect => effect.is(EditorView.announce))?.value ?? null,
                after: transaction.newSelection.ranges.map(r => [afterAt(r.anchor), afterAt(r.head)]),
                afterAssoc: transaction.newSelection.ranges.map(r => r.assoc), afterMain: transaction.newSelection.mainIndex});
        }
        console.log(JSON.stringify(row));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
