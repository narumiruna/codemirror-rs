// Capture with capture_browser_fixture.mjs and @codemirror/autocomplete.
import {EditorView} from '@codemirror/view';
import {
    autocompletion, closeCompletion, completionStatus, currentCompletions, startCompletion,
} from '@codemirror/autocomplete';

const cases = [
    ['idle', true, 'input.type'],
    ['idle', true, 'input.type.compose'],
    ['idle', false, 'input.type'],
    ['idle', true, 'input.typewriter'],
    ['queued', true, 'input.type'],
    ['running', true, 'input.type'],
    ['closed-running', true, 'input.type'],
    ['closed-running', false, 'input.type'],
    ['open', false, 'input.type'],
    ['open', true, 'delete.backward'],
    ['valid', true, 'input.type'],
    ['valid', false, 'delete.backward.compose'],
    ['at-start', true, 'delete.backward'],
    ['open', true, 'input.typewriter'],
];
const wait = ms => new Promise(resolve => setTimeout(resolve, ms));
const byteAt = (state, pos) => new TextEncoder().encode(state.sliceDoc(0, pos)).length;
const rows = [];
for (const [phase, activateOnTyping, event] of cases) {
    const calls = [], validations = [];
    let release;
    const view = new EditorView({doc: '前 a', selection: {anchor: 3}, parent: document.body,
        extensions: [autocompletion({activateOnTyping, activateOnTypingDelay: 24, override: [query => {
            calls.push([query.state.doc.toString(), byteAt(query.state, query.pos), query.explicit]);
            const result = {from: phase === 'at-start' ? 3 : 2, options: [{label: 'alpha'}]};
            if (['valid', 'running', 'closed-running'].includes(phase)) {
                result.validFor = (text, from, to, state) => {
                    validations.push([text, byteAt(state, from), byteAt(state, to)]);
                    return true;
                };
            }
            return calls.length === 1 && ['running', 'closed-running'].includes(phase)
                ? new Promise(resolve => { release = () => resolve(result); }) : result;
        }]})],
    });
    const read = () => [completionStatus(view.state), currentCompletions(view.state).map(item => item.label)];
    try {
        if (phase !== 'idle') {
            startCompletion(view);
            await wait(phase === 'queued' ? 35 : 55);
            if (phase === 'closed-running') closeCompletion(view);
        }
        const before = read();
        view.dispatch({userEvent: event});
        const after = read();
        if (release) release();
        if (phase === 'queued') await wait(20);
        const callsAtFirstDeadline = phase === 'queued' ? calls.length : null;
        await wait(30);
        rows.push({phase, activateOnTyping, event, before, after, callsAtFirstDeadline, settled: read(), calls, validations});
    } finally {
        view.destroy();
    }
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
