// Capture with capture_browser_fixture.mjs and the verified @codemirror/lint archives.
import {forceLinting, linter} from '@codemirror/lint';
import {EditorView} from '@codemirror/view';

const starts = [], checks = [], steps = [];
const view = new EditorView({doc: 'word', parent: document.body, extensions: [
    linter(view => {
        starts.push(view.state.doc.toString());
        return new Promise(() => {});
    }, {delay: 10000, needsRefresh(update) {
        checks.push(update.docChanged);
        return update.selectionSet;
    }}),
]});
function step(operation, edits, selection) {
    if (edits) {
        let state = view.state;
        const transactions = edits.map(([from, to, insert], index) => {
            const tr = state.update({changes: {from, to, insert},
                selection: index === edits.length - 1 && selection != null ? {anchor: selection} : undefined});
            state = tr.state;
            return tr;
        });
        view.update(transactions);
    }
    forceLinting(view);
    steps.push({operation, edits, selection, starts: starts.splice(0), checks: checks.splice(0)});
}
step('initial');
step('cancelled edits do not schedule a run', [[0, 0, '!'], [0, 1, '']]);
step('a cancelled edit still checks selection refresh', [[0, 0, '!'], [0, 1, '']], 2);
step('edits with a composed change schedule a run', [[0, 0, '!'], [2, 5, 'ave']]);
view.destroy();
globalThis.nativeSupport = steps.map(step => JSON.stringify(step));
