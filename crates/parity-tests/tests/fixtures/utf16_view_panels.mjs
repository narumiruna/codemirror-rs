// Capture with capture_browser_fixture.mjs using @codemirror/view
// and capture_static_browser_driver.mjs. Pins are in docs/codemirror-upstream.json.
import {Compartment, EditorState, Prec, Text} from '@codemirror/state';
import {EditorView, getPanel, showPanel} from '@codemirror/view';

const events = [];
const make = (name, top) => () => {
    events.push(`create:${name}`);
    const dom = document.createElement('div');
    dom.textContent = name;
    return {dom, top,
        mount() { events.push(`mount:${name}`); },
        update(update) { events.push(`update:${name}:${update.state.doc.length}`); },
        destroy() { events.push(`destroy:${name}`); },
    };
};
const [a, b, c, d] = [make('a', true), make('b', false), make('c', true), make('d', false)];
const compartment = new Compartment();
const add = factory => showPanel.of(factory);
const view = new EditorView({parent: document.body, state: EditorState.create({
    doc: Text.of(['😀', '\ud800']), extensions: compartment.of([add(a), Prec.high(add(b)), add(c), add(null)]),
})});
const first = getPanel(view, a);
const rows = [];
const summarize = name => {
    const group = side => Array.from(view.dom.querySelectorAll(`.cm-panels-${side} > .cm-panel`),
        panel => panel.textContent);
    const panel = name === 'destroy' ? null : getPanel(view, a);
    rows.push({name, events: events.splice(0), top: group('top'), bottom: group('bottom'),
        a: panel ? panel === first ? 'retained' : 'new' : null});
};
summarize('initial');
view.dispatch({changes:{from:1, insert:'x'}});
summarize('edit');
view.dispatch({effects:compartment.reconfigure([add(a), add(c), add(d)])});
summarize('reconfigure');
view.dispatch({effects:compartment.reconfigure([])});
summarize('clear');
view.dispatch({effects:compartment.reconfigure([add(b), add(a)])});
summarize('restore');
view.destroy();
summarize('destroy');
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
