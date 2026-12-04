// Capture with crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs
// and SHA-512-verified pins for @codemirror/autocomplete and its dependencies.
import {
    acceptCompletion, autocompletion, insertCompletionText, pickedCompletion,
    selectedCompletion, startCompletion,
} from '@codemirror/autocomplete';
import {EditorSelection, EditorState, StateField, Text} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const event = 'input.complete';
const units = text => text === undefined ? '-' : Array.from({length: text.length},
    (_, i) => text.charCodeAt(i).toString(16)).join(',') || '~';
const selection = sel => [sel.mainIndex, ...sel.ranges.map(r =>
    [r.anchor, r.head, r.assoc, r.bidiLevel ?? '-', r.goalColumn ?? '-'].join(','))].join(';');
const document = text => text.toJSON().map(units).join(';');
const picked = item => item ? [item.label, item.apply, item.detail].map(units).join('/') : '-';
const observe = tr => [JSON.stringify(tr.changes.toJSON()), document(tr.state.doc),
    selection(tr.state.selection), picked(tr.annotation(pickedCompletion)),
    tr.isUserEvent(event) ? event : tr.isUserEvent('test.replace') ? 'test.replace' : '-',
    Number(tr.scrollIntoView)].join('|');
const at = (pos, assoc = 0, bidiLevel, goal) => EditorSelection.cursor(pos, assoc, bidiLevel, goal);
const rows = [];

async function run(name, lines, ranges, main, from, to, insert, {
    separator, readOnly = false, label, hooks = '-',
} = {}) {
    const trace = [];
    let updates = 0;
    const first = doc => doc.sliceString(0, 1).charCodeAt(0);
    const witness = StateField.define({
        create: state => first(state.doc),
        update(_, tr) {
            if (tr.isUserEvent(event) || tr.isUserEvent('test.replace')) updates++;
            return first(tr.newDoc);
        },
    });
    const doc = Text.of(lines);
    const sel = EditorSelection.create(ranges, main);
    const item = label === undefined ? undefined : {label, apply: insert, detail: '\ud801'};
    const extensions = [EditorState.allowMultipleSelections.of(true), EditorState.readOnly.of(readOnly)];
    if (separator !== undefined) extensions.push(EditorState.lineSeparator.of(separator));
    if (hooks !== '-') {
        extensions.push(witness, EditorState.transactionFilter.of(tr => {
            if (!tr.isUserEvent(event)) return tr;
            trace.push('transaction:' + observe(tr));
            return hooks === 'replace' && tr.state.field(witness) === 0xd800 ? {
                changes: {from: 0, to: 1, insert: '!'}, selection: EditorSelection.single(1, 1),
                userEvent: 'test.replace',
            } : tr;
        }));
        if (hooks === 'protect') extensions.push(EditorState.changeFilter.of(tr => {
            if (!tr.isUserEvent(event)) return true;
            trace.push('change:' + observe(tr));
            return tr.state.field(witness) === 0xd800 ? [0, 1] : true;
        }));
    }
    if (item) extensions.push(autocompletion({interactionDelay: 0,
        override: [() => ({from, to, options: [item], filter: false})]}));
    const state = EditorState.create({doc, selection: sel, extensions});
    let result;
    if (item) {
        let accepting = false, tr;
        const view = new EditorView({state, parent: globalThis.document.body,
            dispatchTransactions(transactions, editor) {
                if (accepting) [tr] = transactions;
                editor.update(transactions);
            },
        });
        try {
            if (!startCompletion(view)) throw new Error('startCompletion did not run');
            for (let i = 0; !selectedCompletion(view.state) && i < 100; i++)
                await new Promise(resolve => setTimeout(resolve, 5));
            if (selectedCompletion(view.state) !== item) throw new Error(`Completion not ready: ${name}`);
            accepting = true;
            const start = view.state;
            if (acceptCompletion(view)) {
                if (!tr || tr.state !== view.state || tr.startState !== start) throw new Error('No applied pick');
                result = observe(tr);
            } else {
                if (tr || view.state !== start) throw new Error('Rejected pick dispatched');
                result = 'blocked';
            }
        } finally {
            view.destroy();
        }
    } else {
        try {
            const spec = insertCompletionText(state, insert, from, to);
            if (trace.length || updates) throw new Error('Insertion helper ran filters');
            result = observe(state.update(spec));
        } catch (error) {
            if (!(error instanceof RangeError) || !/^Invalid change range/.test(error.message)) throw error;
            result = 'invalid-range';
        }
    }
    rows.push([name, hooks, Number(readOnly), units(separator), document(doc), selection(sel),
        `${from},${to}`, units(insert), units(label), trace.join('#') || '-', result, updates].join('\t'));
}

await run('split-pair-mirror-and-skip', ['😀X 😀Y \ud834Z'], [at(1, 1), at(5, -1), at(9, 1, 3, 12)],
    1, 4, 5, '\udc00Q');
await run('consume-reversed-selections', ['aXY aUV bMN'], [EditorSelection.range(3, 1),
    EditorSelection.range(5, 7), EditorSelection.range(11, 9, 4, 2)], 0, 0, 1, 'ok');
await run('source-after-main-start', ['abc abc'], [at(0, 1), at(4, -1)], 0, 1, 3, '\udc34');
await run('overlapping-mirrors', ['aaaa'], [at(2, -1), at(3, 1)], 1, 1, 3, '\udc00');
await run('zero-width-mirrors-without-matching', ['a? b!'], [at(1), at(4)], 1, 5, 5, '\ud800');
await run('zero-width-at-main-from-consumes', ['a? b!'], [EditorSelection.range(2, 0),
    EditorSelection.range(5, 3)], 1, 3, 3, 'x');
await run('default-separator', ['a'], [at(1, -1)], 0, 0, 1, '\ud800\r\nQ\r\udc00\n');
await run('literal-separator-and-serialized-match', ['X', 'YZ X|YQ'], [at(3), at(8)],
    1, 5, 8, '\ud800\r\n|\udc00', {separator: '|'});
await run('multi-unit-separator', ['a'], [at(1)], 0, 0, 1, 'a\n\ud800|b\ud800|', {separator: '\ud800|'});
await run('empty-separator-default', ['a'], [at(1)], 0, 0, 1, 'a\r\nb', {separator: ''});
await run('out-of-doc-mismatch-skips', ['X abc'], [at(0, 1, 3, 4), at(5)], 1, 2, 5, 'Q');
await run('clipped-equality-then-invalid-change', ['', 'Xab'], [at(0), at(3)], 1, 2, 4, 'Q', {separator: 'ab'});
await run('zero-width-out-of-doc-errors', ['abcd'], [at(0), at(4)], 0, 1, 1, 'Q');
await run('invalid-primary', ['a'], [at(1)], 0, 0, 2, 'Q');
await run('empty-helper-text-deletes', ['a'], [at(1, 1)], 0, 0, 1, '');
await run('read-only-direct', ['a'], [at(1, 1)], 0, 0, 1, '\ud800', {readOnly: true, hooks: 'keep'});
await run('read-only-accept', ['a'], [at(1, 1)], 0, 0, 1, '\ud800', {readOnly: true, label: 'A', hooks: 'keep'});
await run('accept-label-fallback', ['a'], [at(1, 1)], 0, 0, 1, undefined, {label: '\ud800L', hooks: 'keep'});
await run('accept-empty-apply-fallback', ['a'], [at(1, 1)], 0, 0, 1, '', {label: '\ud800L', hooks: 'keep'});
await run('accept-apply-and-protect-from-result', ['a a'], [at(1, 1), at(3, -1)], 1, 2, 3, '\ud800Q',
    {label: '\udc00L', hooks: 'protect'});
await run('accept-apply-and-replace-from-result', ['a'], [at(1, 1)], 0, 0, 1, '\ud800Q',
    {label: '\udc00L', hooks: 'replace'});

globalThis.nativeSupport = rows;
