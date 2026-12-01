// Capture with capture_browser_fixture.mjs and the verified @codemirror/lint archives.
import {linter, nextDiagnostic, previousDiagnostic, setDiagnostics} from '@codemirror/lint';
import {EditorView} from '@codemirror/view';

const encoder = new TextEncoder();
const decoder = new TextDecoder('utf-8', {fatal: true});

function trace(name, source, diagnostics, inputs) {
    const transactions = [];
    const view = new EditorView({doc: source, parent: document.body, extensions: [
        linter(null),
        EditorView.updateListener.of(update => {
            for (const tr of update.transactions) {
                if (tr.selection) transactions.push(tr.scrollIntoView);
            }
        }),
    ]});
    const units = byte => decoder.decode(encoder.encode(view.state.doc.toString()).slice(0, byte)).length;
    const bytes = unit => encoder.encode(view.state.sliceDoc(0, unit)).length;
    view.dispatch(setDiagnostics(view.state, diagnostics.map(([from, to], id) => ({
        from: units(from), to: units(to), message: String(id), severity: 'warning',
    }))));
    const steps = inputs.map(input => {
        transactions.length = 0;
        let handled = null;
        if (input.edit) {
            const [from, to, insert] = input.edit;
            view.dispatch({changes: {from: units(from), to: units(to), insert}});
        } else if (input.caret != null) {
            view.dispatch({selection: {anchor: units(input.caret)}});
        } else {
            handled = (input.previous ? previousDiagnostic : nextDiagnostic)(view);
        }
        const {anchor, head} = view.state.selection.main;
        return {...input, handled, selection: [bytes(anchor), bytes(head)], scrolls: [...transactions]};
    });
    view.destroy();
    return JSON.stringify({name, source, diagnostics, steps});
}

globalThis.nativeSupport = [
    trace('last matching marker', '😀abcd', [[4, 8], [6, 6]], [
        {step: 'the later-layer point sets the head'},
        {edit: [6, 6, '🦀'], step: 'insert at the point'},
        {caret: 0, step: 'reset to the start'},
        {step: 'the mapped point still sets the head'},
        {step: 'the next search skips the point and reaches the span end'},
        {step: 'wrap to the clipped range'},
    ]),
    trace('retained marker layer', '𐐀 aabb tail', [[5, 9], [7, 7], [10, 14]], [
        {edit: [5, 7, ''], step: 'delete the segment that put the point in a later layer'},
        {step: 'the surviving span is visited before the point'},
        {step: 'move to the tail'},
        {step: 'wrap to the span rather than the point'},
    ]),
    trace('reversed selection', '😀aabb', [[4, 8], [6, 6]], [
        {edit: [4, 6, ''], step: 'delete the first span segment'},
        {edit: [4, 4, '🦀'], step: 'move the span past the point'},
        {step: 'the later-layer point sets a head before the anchor'},
        {step: 'search from the sorted selection end, not the head'},
        {step: 'wrap back to the reversed selection'},
    ]),
    trace('previous uses retained layers for a tied start', '😀aabb', [[4, 8], [6, 6]], [
        {edit: [4, 6, ''], step: 'delete the first span segment'},
        {previous: true, step: 'wrap to the surviving span'},
        {previous: true, step: 'visit the earlier point with a matching start'},
        {previous: true, step: 'do not wrap to the current start'},
    ]),
    trace('single regular marker', 'abc', [[1, 2]], [
        {step: 'select the only diagnostic'},
        {step: 'do not wrap to the same range'},
    ]),
];
