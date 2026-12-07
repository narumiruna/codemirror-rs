// capture_browser_fixture.mjs <archive-root> <chrome> @codemirror/lang-json,@codemirror/lint <this file> capture_static_browser_driver.mjs
// Use real platform time, EditorView layout, idle callbacks and lint dispatch.
import {Compartment, EditorState} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import {Language, foldable, syntaxParserRunning, syntaxTree, syntaxTreeAvailable} from '@codemirror/language';
import {json, jsonLanguage, jsonParseLinter} from '@codemirror/lang-json';
import {diagnosticCount, forceLinting, forEachDiagnostic, linter} from '@codemirror/lint';

const slot = new Compartment();
const doc = '[\n' + ' 0,\n'.repeat(820) + '[\n"\ud800😀"\n],\n?]';
const events = [];
const view = new EditorView({parent: document.body, state: EditorState.create({doc, extensions: [
    slot.of(json()), linter(jsonParseLinter()),
    EditorView.theme({'&': {height: '120px'}, '.cm-scroller': {overflow: 'auto'}}),
    EditorView.updateListener.of(u => {
        if (u.transactions.some(tr => tr.effects.some(e => e.is(Language.setState)))) events.push(syntaxTree(u.state));
    }),
]})});
const delay = ms => new Promise(resolve => setTimeout(resolve, ms));
async function until(check) {
    const end = performance.now() + 8000;
    while (!check()) {
        if (performance.now() > end) throw Error('EditorView did not finish');
        await delay(10);
    }
}
try {
    const first = view.state, old = syntaxTree(first);
    const queued = syntaxParserRunning(view);
    // Replace the parser before delivery. The worker must use the new context.
    const next = jsonLanguage.configure({}, 'replacement');
    view.dispatch({effects: slot.reconfigure(next)});
    const replacement = view.state, prefix = syntaxTree(replacement);
    const separate = replacement.field(Language.state).context !== first.field(Language.state).context;
    await until(() => !syntaxParserRunning(view) && syntaxTreeAvailable(view.state, doc.length));
    forceLinting(view);
    await until(() => diagnosticCount(view.state) === 1);
    const line = view.state.doc.lineAt(doc.lastIndexOf('['));
    const fold = foldable(view.state, line.from, line.to), diagnostics = [];
    forEachDiagnostic(view.state, (d, from, to) => diagnostics.push([from, to, d.message.includes('\ud800😀')]));
    const published = events.includes(syntaxTree(view.state));
    view.dispatch({effects: slot.reconfigure(json())});
    const wakeMatchesViewport = syntaxParserRunning(view) === (view.viewport.to > view.state.field(Language.state).context.treeLen);
    view.dispatch({selection: {anchor: 3}});
    const selectionQueued = syntaxParserRunning(view);
    view.dispatch({effects: slot.reconfigure([])});
    const count = events.length;
    await delay(550);
    globalThis.nativeSupport = [JSON.stringify({queued, separate, published, fold, diagnostics, wakeMatchesViewport, selectionQueued,
        retained: syntaxTree(first) === old && old.length < doc.length && syntaxTree(replacement) === prefix && prefix.length < doc.length,
        detached: !syntaxParserRunning(view) && syntaxTree(view.state).length === 0 && events.length === count})];
} finally { view.destroy(); }
