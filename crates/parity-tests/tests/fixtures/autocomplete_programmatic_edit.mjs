// Capture with capture_browser_fixture.mjs and @codemirror/autocomplete.
import {EditorView} from '@codemirror/view';
import {autocompletion, completionStatus, currentCompletions, startCompletion} from '@codemirror/autocomplete';

const wait = ms => new Promise(resolve => setTimeout(resolve, ms));
const bytesAt = (doc, pos) => new TextEncoder().encode(doc.sliceString(0, pos)).length;
const cases = [
    ['grow', 'éad tail', 3, 0, 3, 'extra', false],
    ['shrink', '😀ab tail', 4, 0, 3, '', false],
    ['same UTF-16 length', 'abc tail', 3, 0, 3, '😀é', false],
    ['elsewhere', 'éad tail', 3, 5, 6, 'x', false],
    ['explicit selection', 'éad tail', 3, 5, 6, 'x', true],
];
const rows = [];
for (const running of [false, true]) for (const [name, doc, at, from, to, insert, select] of cases) {
    const calls = [], replies = [];
    let aborts = 0;
    const view = new EditorView({doc, selection: {anchor: at}, parent: document.body,
        extensions: [autocompletion({activateOnTypingDelay: 80, override: [query => {
            calls.push([query.state.doc.toString(), bytesAt(query.state.doc, query.pos), query.explicit]);
            query.addEventListener('abort', () => aborts++);
            return new Promise(resolve => replies.push(resolve));
        }]})],
    });
    try {
        if (!startCompletion(view)) throw Error('Expected explicit start');
        if (running) await wait(55);
        if (calls.length !== Number(running)) throw Error('Unexpected number of initial queries');
        const changes = {from, to, insert};
        const edit = [bytesAt(view.state.doc, from), bytesAt(view.state.doc, to), insert];
        const position = bytesAt(view.state.doc, at);
        view.dispatch(select ? {changes, selection: {anchor: at}} : {changes});
        const after = [view.state.doc.toString(), bytesAt(view.state.doc, view.state.selection.main.from),
            completionStatus(view.state), aborts];
        if (running) replies[0]({from: 0, filter: false, options: [{label: 'stale'}]});
        await wait(90);
        if (replies.length > Number(running)) {
            replies.at(-1)({from: 0, filter: false, options: [{label: 'fresh'}]});
            await Promise.resolve();
        }
        rows.push({name, running, doc, position, edit, select, after, calls,
            status: completionStatus(view.state), labels: currentCompletions(view.state).map(option => option.label)});
    } finally {
        view.destroy();
    }
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
