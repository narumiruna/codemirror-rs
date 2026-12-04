// Capture with capture_browser_fixture.mjs, @codemirror/view, and the pinned archives.
import {Compartment, EditorState, Prec, Text, Transaction} from '@codemirror/state';
import {EditorView, ViewPlugin} from '@codemirror/view';

const log = [], rows = [];
const labelOf = tr => tr.annotation(Transaction.userEvent) ?? null;
const slot = new Compartment(), phrases = new Compartment();
function make() {
    return ViewPlugin.define((view, label) => {
        log.push(['create', label, view.state.selection.main.head, view.state.sliceDoc(0, 1).charCodeAt(0)]);
        if (label === 'broken') throw new Error('constructor problem');
        return {label, count: 0,
            update(report) {
                const event = report.transactions[0] ? labelOf(report.transactions[0]) : null;
                log.push(['update', label, event, ++this.count, report.state.selection.main.head]);
                if (label === 'risky' && event === 'crash') throw new Error('update problem');
            },
            destroy() {
                log.push(['destroy', label]);
                if (label === 'risky') throw new Error('destroy problem');
            },
        };
    });
}
const primary = make(), other = make();
const first = primary.of('first'), shadow = primary.of('shadow'), broken = primary.of('broken'), risky = primary.of('risky');
const view = new EditorView({parent: document.body, state: EditorState.create({
    doc: Text.of(['\ud800a\udc00']), selection: {anchor: 1}, extensions: [
        slot.of(first), other.of('other'), phrases.of([]),
        EditorView.exceptionSink.of(error => log.push(['sink', error.message])),
        EditorView.updateListener.of(report => log.push(['listener',
            report.transactions.map(labelOf), report.state.selection.main.head])),
    ],
})});
function record(name, spec) {
    if (spec === 'set') view.setState(view.state.update({selection: {anchor: 2}}).state);
    else if (spec === 'drop') view.destroy();
    else if (spec) view.dispatch(spec);
    const read = plugin => plugin ? [plugin.label, plugin.count] : null;
    const primaryValue = spec === 'drop' ? null : read(view.plugin(primary));
    const otherValue = spec === 'drop' ? null : read(view.plugin(other));
    rows.push(JSON.stringify({name, log: log.splice(0), primary: primaryValue, other: otherValue}));
}
record('initial');
record('edit', {changes: {from: 1, to: 2, insert: 'A'}, userEvent: 'input.type'});
record('ignore lower duplicate', {effects: slot.reconfigure([first, Prec.low(shadow)])});
record('choose higher duplicate', {effects: slot.reconfigure([first, Prec.high(shadow)])});
record('keep the same binding', {effects: slot.reconfigure(shadow)});
record('constructor fails', {effects: slot.reconfigure(broken)});
record('constructor stays disabled', {userEvent: 'test'});
record('install risky binding', {effects: slot.reconfigure(risky)});
record('update fails', {userEvent: 'crash'});
record('update stays disabled', {userEvent: 'test'});
record('phrase change resets plugins', {effects: phrases.reconfigure(EditorState.phrases.of({x: 'y'}))});
record('update after reset', {userEvent: 'test'});
record('removal sends destroy exception', {effects: slot.reconfigure([])});
record('explicit set state', 'set');
record('destroy view', 'drop');
globalThis.nativeSupport = rows;
