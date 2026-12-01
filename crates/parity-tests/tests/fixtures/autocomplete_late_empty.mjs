// Capture with capture_browser_fixture.mjs and @codemirror/autocomplete.
import {EditorView} from '@codemirror/view';
import {autocompletion, completionStatus, currentCompletions, startCompletion} from '@codemirror/autocomplete';

const sleep = delay => new Promise(resolve => setTimeout(resolve, delay));
async function until(test) {
    for (let i = 0; i < 200; i++) {
        if (test()) return;
        await sleep(5);
    }
    throw Error('Completion did not reach the expected state');
}

const rows = [];
const typingDelay = 117;
for (const [name, edited, activateOnTyping] of [['unedited', false, true], ['typed', true, true], ['typing-disabled', true, false]]) {
    let resolveFirst, resolveSecond;
    const calls = [];
    const source = cx => {
        calls.push([cx.state.doc.toString(), new TextEncoder().encode(cx.state.sliceDoc(0, cx.pos)).length, cx.explicit]);
        return new Promise(resolve => {
            if (resolveFirst) resolveSecond = resolve;
            else resolveFirst = resolve;
        });
    };
    const view = new EditorView({doc: '前 a', selection: {anchor: 3}, parent: document.body,
        extensions: [autocompletion({activateOnTyping, activateOnTypingDelay: typingDelay, override: [source]})]});
    const read = () => [completionStatus(view.state), currentCompletions(view.state).map(o => o.label)];
    const type = text => {
        const pos = view.state.selection.main.head;
        view.dispatch({changes: {from: pos, insert: text}, selection: {anchor: pos + text.length}, userEvent: 'input.type'});
    };
    try {
        startCompletion(view);
        await until(() => resolveFirst);
        if (edited) type('b');
        resolveFirst(null);
        await Promise.resolve();
        const afterReply = read();
        await sleep(2 * typingDelay);
        const withoutUpdate = {calls: calls.slice(), status: read()};
        let afterNext = null;
        if (name === 'typed') {
            type('c');
            await until(() => resolveSecond);
            resolveSecond({from: 2, options: [{label: 'abcdef'}]});
            await until(() => completionStatus(view.state) === 'active');
            afterNext = read();
        }
        rows.push({name, edited, activateOnTyping, typingDelay, afterReply, withoutUpdate, calls, afterNext});
    } finally {
        view.destroy();
    }
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
