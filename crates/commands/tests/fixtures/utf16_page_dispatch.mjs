// node crates/commands/tests/fixtures/utf16_page_dispatch.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the SHA-512-pinned npm archive directory');
const scratch = mkdtempSync(join(tmpdir(), 'cm-utf16-page-dispatch.'));
const now = Date.now;
const time = 1800;
try {
    Date.now = () => time;
    const {load, pins} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    assert.equal(pins.get('@codemirror/commands').version, '6.11.2');
    const {EditorState, EditorSelection, Text, Transaction} = await load('@codemirror/state');
    const {EditorView} = await load('@codemirror/view');
    const commands = await load('@codemirror/commands');
    const wire = value => JSON.stringify(value.toJSON());
    const doc = Text.of(['a😀b', 'c\ud800d', 'ef\n\udfff']);
    const effects = tr => tr.effects.map(({value}) => [value.range.head, value.yMargin].join(',')).join('|') || '-';
    const selection = sel => sel.ranges.map(r => [r.anchor, r.head, r.assoc, r.bidiLevel, r.goalColumn].join(',')).join('|');
    for (const [name, command, head, moved, selfScroll, inside, rewrite] of [
        ['aligned page down maps the scroll target through a filtered edit', 'cursorPageDown', 2, 11, true, true, true],
        ['blocked alignment still resolves cursor page twice', 'cursorPageUp', 11, 2, true, false, false],
        ['window page also resolves twice', 'cursorPageDown', 2, 11, false, true, false],
        ['selection extension resolves once', 'selectPageDown', 2, 11, true, true, false],
        ['unchanged cursor resolves nothing', 'cursorPageUp', 2, 2, true, true, false],
    ]) {
        const trace = [];
        const log = (hook, tr) => trace.push([hook, wire(tr.changes), selection(tr.newSelection), effects(tr),
            tr.annotation(Transaction.time)].join(' '));
        let state = EditorState.create({doc, selection: EditorSelection.create([EditorSelection.cursor(head, -1, 1, 7.5)]),
            extensions: [EditorState.lineSeparator.of('::'), EditorView.scrollMargins.of(() => ({top: 12, bottom: 9})),
                EditorState.changeFilter.of(tr => { log('changeFilter', tr); return true; }),
                EditorState.transactionFilter.of(tr => {
                    log('transactionFilter', tr);
                    if (!rewrite || !tr.changes.empty) return tr;
                    // Insert separated halves inside an existing surrogate pair. The
                    // provisional selection is already in the resulting coordinates.
                    const changes = state.changes({from: 2, insert: Text.of(['\udfff', '\ud800'])});
                    const next = EditorSelection.cursor(tr.selection.main.head + 2, -1, 2, 7.5);
                    return Transaction.create(state, changes, EditorSelection.create([next]),
                        tr.effects, tr.annotations, tr.scrollIntoView);
                }),
                EditorState.transactionExtender.of(tr => { log('extender', tr); return null; })]});
        let tx;
        const view = {
            get state() { return state; },
            // Exercise the real dispatch overload. A test double which just
            // takes the first argument would lose the second resolution.
            dispatch: EditorView.prototype.dispatch,
            dispatchTransactions(transactions, source) {
                assert.equal(source, view);
                assert.equal(transactions.length, 1);
                assert.equal(tx, undefined);
                tx = transactions[0];
                state = tx.state;
            },
            scrollDOM: {clientHeight: 80, scrollHeight: selfScroll ? 250 : 82,
                getBoundingClientRect: () => ({top: 100, bottom: 180})},
            dom: {ownerDocument: {defaultView: {innerHeight: 400}}},
            defaultLineHeight: 20,
            coordsAtPos(pos) {
                trace.push(`coords ${pos}`);
                return {top: inside ? 128 : 112, bottom: 145};
            },
            moveVertically(range, forward, distance) {
                trace.push(`move ${range.head} ${forward} ${distance}`);
                return EditorSelection.cursor(moved, 1, 2, 7.5);
            },
        };
        const handled = commands[command](view);
        assert.equal(handled, !!tx);
        const applied = tx ? [wire(tx.changes), wire(tx.changes.invert(doc)), effects(tx),
            tx.scrollIntoView, tx.annotation(Transaction.userEvent), tx.annotation(Transaction.time)].join(' ') : '-';
        console.log([name, command, wire(doc), head, moved, selfScroll, inside, rewrite, time,
            trace.join(';'), handled, wire(state.doc), selection(state.selection), applied].join('\t'));
    }
} finally {
    Date.now = now;
    rmSync(scratch, {recursive: true, force: true});
}
