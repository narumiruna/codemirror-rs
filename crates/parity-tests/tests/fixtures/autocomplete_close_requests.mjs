// Capture with capture_browser_fixture.mjs and @codemirror/autocomplete.
import {EditorView} from '@codemirror/view';
import {autocompletion, closeCompletion, completionStatus, currentCompletions, startCompletion} from '@codemirror/autocomplete';

const wait = ms => new Promise(resolve => setTimeout(resolve, ms));
const rows = [];
const encoder = new TextEncoder();
for (const name of ['close', 'restart', 'restart_empty', 'type', 'move', 'before_timer']) {
    const calls = [], replies = [];
    let aborts = 0;
    const view = new EditorView({doc: '前 f', selection: {anchor: 3}, parent: document.body,
        extensions: [autocompletion({activateOnTypingDelay: 80, override: [context => {
            const pos = encoder.encode(context.state.sliceDoc(0, context.pos)).length;
            calls.push(`${context.state.doc}@${pos}:${Number(context.explicit)}`);
            context.addEventListener('abort', () => aborts++);
            return new Promise(resolve => replies.push(resolve));
        }]})],
    });
    const record = (step, handled = '-') => rows.push([
        name, step, handled, calls.join(',') || '-', aborts, completionStatus(view.state) ?? '-',
        currentCompletions(view.state).map(option => option.label).join(',') || '-',
    ].join('\t'));
    try {
        if (!startCompletion(view)) throw new Error('Could not start completion');
        if (name !== 'before_timer') {
            await wait(55);
            if (calls.length !== 1) throw new Error('Expected one running request');
        }
        record('closed', closeCompletion(view));
        record('close_again', closeCompletion(view));
        if (name === 'before_timer') {
            await wait(100);
            record('after_wait');
            continue;
        }
        if (name.startsWith('restart')) {
            record('start_again', startCompletion(view));
        } else if (name === 'type') {
            view.dispatch({changes: {from: 3, insert: 'o'}, selection: {anchor: 4}, userEvent: 'input.type'});
            record('typed');
        } else if (name === 'move') {
            view.dispatch({selection: {anchor: 2}});
            record('moved');
        }
        await wait(100);
        record('after_wait');
        replies[0](name === 'restart_empty' ? null : {from: 2, options: [{label: 'fox'}], validFor: /\w*/});
        await Promise.resolve();
        record('old_reply');
        if (name === 'restart_empty') {
            await wait(100);
            record('after_empty');
        }
        if (replies.length === 2) {
            replies[1]({from: 2, options: [{label: 'follow'}]});
            await Promise.resolve();
            record('new_reply');
        }
    } finally {
        view.destroy();
    }
}
globalThis.nativeSupport = rows;
