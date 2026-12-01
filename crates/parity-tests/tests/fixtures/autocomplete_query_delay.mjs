// Capture with capture_browser_fixture.mjs and @codemirror/autocomplete.
import {EditorState} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import {autocompletion, completionStatus, currentCompletions, startCompletion} from '@codemirror/autocomplete';

async function until(test) {
    for (let i = 0; i < 200; i++) {
        if (test()) return;
        await new Promise(resolve => setTimeout(resolve, 5));
    }
    throw Error('Completion did not reach the expected state');
}

const rows = [];
for (const [name, typingDelay] of [
    ['explicit', 23], ['explicit', 117], ['implicit', 23], ['abort', 117],
]) {
    const calls = [], updates = [], steps = [];
    let aborted = 0, release;
    const view = new EditorView({
        state: EditorState.create({doc: 'é f', selection: {anchor: 3}, extensions: [autocompletion({
            activateOnTypingDelay: typingDelay,
            override: [cx => {
                const position = new TextEncoder().encode(cx.state.sliceDoc(0, cx.pos)).length;
                calls.push([cx.state.doc.toString(), position, cx.explicit]);
                if (calls.length > 1) return {from: 2, options: [{label: 'foobar'}]};
                if (name === 'abort') {
                    cx.addEventListener('abort', () => { aborted++; }, {onDocChange: true});
                    return new Promise(resolve => { release = resolve; });
                }
                return {from: 2, options: [{label: 'foo'}], validFor: /fo+/, update: (_, from, to, cx) => {
                    updates.push(cx.state.sliceDoc(from, to));
                    return null;
                }};
            }],
        })]}),
        parent: document.body,
    });
    // Record the debounce scheduled inside the public command or edit, rather
    // than measuring elapsed wall time in Chromium.
    function step(action) {
        const delays = [];
        const schedule = globalThis.setTimeout;
        globalThis.setTimeout = function(callback, delay, ...args) {
            if (delay === 50 || delay === typingDelay) delays.push(delay);
            return schedule.call(this, callback, delay, ...args);
        };
        try {
            action();
        } finally {
            globalThis.setTimeout = schedule;
        }
        steps.push([completionStatus(view.state), delays]);
    }
    const type = text => step(() => {
        const pos = view.state.selection.main.head;
        view.dispatch({changes: {from: pos, insert: text}, selection: {anchor: pos + text.length}, userEvent: 'input.type'});
    });
    try {
        if (name !== 'implicit') step(() => startCompletion(view));
        type('o');
        await until(() => name === 'abort' ? calls.length === 1 : completionStatus(view.state) === 'active');
        type('o');
        if (release) release({from: 2, options: [{label: 'foob stale'}]});
        type('b');
        if (name !== 'abort') type('a');
        await until(() => calls.length === 2 && completionStatus(view.state) === 'active');
        rows.push({name, typingDelay, steps, calls, updates, aborted,
            labels: currentCompletions(view.state).map(option => option.label)});
    } finally {
        view.destroy();
    }
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
