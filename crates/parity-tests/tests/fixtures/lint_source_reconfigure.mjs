// Run with capture_browser_fixture.mjs and the verified @codemirror/lint archives.
import {forceLinting, linter} from '@codemirror/lint';
import {Compartment, EditorState} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const starts = [], refreshChecks = [], steps = [];
function source(name) {
    return linter(view => {
        starts.push([name, view.state.doc.toString()]);
        // Do not publish results in this scheduler replay.
        return new Promise(() => {});
    }, {delay: 10000, needsRefresh: () => {
        refreshChecks.push(name);
        return false;
    }});
}
const a = source('a'), b = source('b');
const providers = new Compartment(), unrelated = new Compartment();
const view = new EditorView({doc: 'text', parent: document.body,
    extensions: [providers.of(a), unrelated.of([])]});
function step(operation, update) {
    if (update) update();
    forceLinting(view);
    steps.push({operation, starts: starts.splice(0), refreshChecks: refreshChecks.splice(0)});
}
function cycle(away, back) {
    const before = view.state.update({effects: providers.reconfigure(away)});
    const after = before.state.update({effects: providers.reconfigure(back)});
    // Deliver one view update. The plugin only sees its start and end states.
    view.update([before, after]);
}
step('initial');
step('already started');
step('same registration', () => view.dispatch({effects: providers.reconfigure(a)}));
step('unrelated reconfigure', () => view.dispatch({effects: unrelated.reconfigure(EditorState.tabSize.of(2))}));
step('cycle to a', () => cycle(b, a));
step('already started');
step('switch to b', () => view.dispatch({effects: providers.reconfigure(b)}));
step('cycle to b', () => cycle(a, b));
view.destroy();
globalThis.nativeSupport = steps.map(step => JSON.stringify(step));
