// Capture with capture_browser_fixture.mjs and @codemirror/autocomplete.
import {EditorView} from '@codemirror/view';
import {autocompletion, completionStatus, currentCompletions, startCompletion} from '@codemirror/autocomplete';

const wait = ms => new Promise(resolve => setTimeout(resolve, ms));
async function until(predicate) {
    for (let i = 0; i < 100; i++) {
        if (predicate()) return;
        await wait(5);
    }
    throw Error('Completion did not reach the expected state');
}

const rows = [], typingDelay = 93;
for (const name of ['implicit_result', 'explicit_result', 'implicit_empty']) {
    const explicit = name === 'explicit_result', empty = name === 'implicit_empty';
    const doc = explicit ? '前 f' : '前 ';
    const calls = [];
    let first, resolveFirst, resolveNext, aborts = 0;
    const view = new EditorView({doc, selection: {anchor: doc.length}, parent: document.body,
        extensions: [autocompletion({activateOnTypingDelay: typingDelay, override: [cx => {
            calls.push([cx.state.doc.toString(), new TextEncoder().encode(cx.state.sliceDoc(0, cx.pos)).length, cx.explicit]);
            return new Promise(resolve => {
                if (first) resolveNext = resolve;
                else {
                    first = cx;
                    resolveFirst = resolve;
                    cx.addEventListener('abort', () => aborts++);
                }
            });
        }]})],
    });
    const read = () => [completionStatus(view.state), currentCompletions(view.state).map(o => o.label)];
    function type(insert) {
        const from = view.state.selection.main.head;
        view.dispatch({changes: {from, insert}, selection: {anchor: from + insert.length}, userEvent: 'input.type'});
    }
    try {
        if (explicit) startCompletion(view);
        else type('f');
        await until(() => first);
        const handled = startCompletion(view);
        await wait(typingDelay);
        const whileRunning = {calls: calls.slice(), status: read(), aborted: first.aborted, aborts};
        resolveFirst(empty ? null : {from: 2, options: [{label: 'fox'}]});
        await Promise.resolve();
        const afterReply = {calls: calls.slice(), status: read()};
        const nextDelays = [];
        if (empty) {
            await wait(typingDelay);
            afterReply.callsAfterWaiting = calls.slice();
            const schedule = globalThis.setTimeout;
            globalThis.setTimeout = function(callback, delay, ...args) {
                nextDelays.push(delay);
                return schedule.call(this, callback, delay, ...args);
            };
            try {
                type('o');
            } finally {
                globalThis.setTimeout = schedule;
            }
        }
        await until(() => resolveNext);
        resolveNext({from: 2, options: [{label: 'follow'}]});
        await until(() => completionStatus(view.state) === 'active');
        rows.push({name, typingDelay, handled, whileRunning, afterReply, nextDelays, calls, final: read()});
    } finally {
        view.destroy();
    }
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
