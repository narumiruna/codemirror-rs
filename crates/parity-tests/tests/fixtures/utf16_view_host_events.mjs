// From this directory: node capture_browser_fixture.mjs <archive-root> <chromium> @codemirror/view utf16_view_host_events.mjs > utf16_view_host_events.jsonl
import {Compartment, EditorState, Prec, Text} from '@codemirror/state';
import {EditorView, ViewPlugin} from '@codemirror/view';

const log = [], rows = [];
const units = text => text.split('').map(unit => unit.charCodeAt(0));
const slot = new Compartment();
let accepted;
function make(name) {
    return ViewPlugin.define((_view, arg) => {
        log.push([name, 'create', arg]);
        return {arg, count: 0, updates: 0,
            update() { this.updates++; },
            destroy() { log.push([name, 'destroy', this.count]); },
        };
    }, {
        eventObservers: {fixture(event) {
            log.push([name, 'observe', this.arg, ++this.count, this.updates, event.defaultPrevented]);
            if (name === 'a' && event.value === 2) throw Error('observer callback');
        }},
        eventHandlers: {fixture(event) {
            log.push([name, 'handle', this.arg, this.count, this.updates, event.value]);
            if (name === 'a' && event.value === 2) throw Error('handler callback');
            if (name === 'b' && [3, 5].includes(event.value)) event.preventDefault();
            if (name === 'b' && event.value === 5) throw Error('canceled callback');
            if (name === 'a' && event.value === 4) return accepted = true;
            return false;
        }},
    });
}
const a = make('a'), b = make('b');
const extensions = {
    a: a.of('first'), otherA: a.of('second'), b: b.of('kept'),
    obs: EditorView.domEventObservers({fixture: (event, view) => {
        log.push(['static', 'observe', event.defaultPrevented, units(event.data), units(view.state.sliceDoc())]);
    }}),
    handle: EditorView.domEventHandlers({fixture: event => {
        log.push(['static', 'handle', event.value]);
        return false;
    }}),
    high: Prec.high(EditorView.domEventObservers({fixture: event => {
        log.push(['high', 'observe', event.defaultPrevented]);
    }})),
};
// A trailing handler stands in for the native host default. The real browser
// runner calls it only if earlier callbacks neither accept nor cancel.
const hostDefault = event => {
    log.push(['default', 'handle', event.value]);
    return accepted = event.value !== 6;
};
const view = new EditorView({parent: document.body, state: EditorState.create({
    doc: Text.of(['\ud800x\udc00']), extensions: [slot.of([]),
        EditorView.exceptionSink.of(error => log.push(['error', error.message])),
        Prec.lowest(EditorView.domEventHandlers({fixture: hostDefault, other: hostDefault})),
    ],
})});
for (const action of [
    ['configure', ['obs', 'a', 'handle', 'b', 'high']],
    ['event', 0, true, false], ['event', 2, true, false], ['event', 0, true, true],
    ['event', 4, true, false], ['event', 4, false, false],
    ['configure', ['b', 'handle', 'a', 'obs', 'high']],
    ['event', 3, true, false], ['event', 3, false, false], ['event', 5, true, false],
    ['configure', ['b', 'handle', 'obs']], ['event', 4, true, false],
    ['configure', ['b', 'otherA', 'obs']], ['event', 6, true, false],
    ['event', 0, true, false, 'other'], ['drop'],
]) {
    let result = null;
    if (action[0] === 'configure') {
        view.dispatch({effects: slot.reconfigure(action[1].map(id => extensions[id]))});
    } else if (action[0] === 'drop') {
        view.destroy();
    } else {
        const [, value, cancelable, prevented, name = 'fixture'] = action;
        accepted = false;
        const event = Object.assign(new InputEvent(name, {cancelable, data: '\udc00A\ud800'}), {value});
        if (prevented) event.preventDefault();
        // Already routed. Do not test DOM targets, listeners, or deferral.
        view.inputState.runHandlers(name, event);
        result = [accepted, event.defaultPrevented];
    }
    rows.push(JSON.stringify({action, result, logs: log.splice(0)}));
}
globalThis.nativeSupport = rows;
