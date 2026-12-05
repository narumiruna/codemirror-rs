// Replay with capture_browser_fixture.mjs, @codemirror/view, and the pinned archives.
import {Compartment, EditorState, Prec, Text, Transaction} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const listeners = new Compartment(), phrases = new Compartment();
const calls = [], records = [];
const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
const see = label => EditorView.updateListener.of(report => {
    calls.push([label, report.docChanged, report.selectionSet,
        report.transactions.map(tr => tr.annotation(Transaction.userEvent) ?? null),
        units(report.state.sliceDoc(0, 1))]);
    if (label === 'first') throw new Error('listener problem');
});
const stock = [see('last'), Prec.high(see('first'))];
const translation = {label: '\udc00'};
const a = EditorState.phrases.of(translation), b = EditorState.phrases.of(translation);
const view = new EditorView({parent: document.body, state: EditorState.create({
    doc: Text.of(['\ud800a']),
    extensions: [listeners.of(stock), phrases.of([]),
        EditorView.exceptionSink.of(error => calls.push(['sink', error.message])),
        Prec.low(EditorView.exceptionSink.of(() => calls.push(['other sink'])))],
})});
function record(name, spec) {
    if (spec === null) view.update([]);
    else if (spec === 'set') view.setState(view.state.update({selection: {anchor: 1}}).state);
    else view.dispatch(spec);
    records.push(JSON.stringify({name, calls: calls.splice(0),
        lines: view.state.doc.toJSON().map(units),
        phraseMaps: view.state.facet(EditorState.phrases).length}));
}
record('plain transaction', {userEvent: 'test'});
record('replace listener', {effects: listeners.reconfigure(see('replacement'))});
record('restore listeners', {effects: listeners.reconfigure(stock)});
record('install phrase map', {effects: phrases.reconfigure(a)});
record('replace registration with same map', {effects: phrases.reconfigure(b)});
record('add another registration for same map', {effects: phrases.reconfigure([a, b])});
record('swap two identical inputs', {effects: phrases.reconfigure([b, a])});
record('remove duplicate registration', {effects: phrases.reconfigure(a)});
record('set state', 'set');
record('accepted edit', {changes: {from: 0, to: 1, insert: '\udc00'}, userEvent: 'input.type'});
record('empty batch', null);
view.destroy();
globalThis.nativeSupport = records;
