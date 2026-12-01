// Capture with capture_browser_fixture.mjs and @codemirror/autocomplete.
import {EditorView} from '@codemirror/view';
import {
    acceptCompletion, autocompletion, completionStatus, currentCompletions,
    moveCompletionSelection, pickedCompletion, selectedCompletion, startCompletion,
} from '@codemirror/autocomplete';

async function until(test) {
    for (let i = 0; i < 200; i++) {
        if (test()) return;
        await new Promise(resolve => setTimeout(resolve, 5));
    }
    throw Error('Completion did not reach the expected state');
}

const rows = [];
const typingDelay = 113, updateSyncTime = 23, interactionDelay = 75;
for (const name of ['commands', 'surviving_pointer', 'updated_pointer', 'pending_pointer', 'reply', 'sync', 'empty']) {
    const calls = [], picks = [];
    let release;
    function source(label, get) {
        return cx => {
            const pos = new TextEncoder().encode(cx.state.sliceDoc(0, cx.pos)).length;
            calls.push([label, cx.state.doc.toString(), pos, cx.explicit]);
            return get(cx);
        };
    }
    const stable = source('stable', cx => name === 'empty' && cx.pos !== 3 ? null : ({
        from: 2, options: [{label: 'format', commitCharacters: ['.']}, {label: 'follow'}],
        ...(name === 'updated_pointer' ? {
            update: (_, _from, to) => ({from: 3, to, filter: false, options: [{label: 'other'}]}),
        } : {validFor: name === 'empty' ? /^f$/ : /^fo?$/}),
    }));
    const refresh = source('refresh', cx => cx.pos === 3
        ? {from: 2, options: [{label: 'fox'}]}
        : new Promise(resolve => { release = resolve; }));
    const view = new EditorView({
        doc: 'é f!', selection: {anchor: 3}, parent: document.body,
        extensions: [autocompletion({
            override: name === 'empty' ? [stable] : [stable, refresh],
            activateOnTypingDelay: typingDelay, updateSyncTime, interactionDelay,
        }), EditorView.updateListener.of(update => {
            for (const tr of update.transactions) {
                const pick = tr.annotation(pickedCompletion);
                if (pick) picks.push(pick.label);
            }
        })],
    });
    const popup = () => view.dom.querySelector('.cm-tooltip-autocomplete');
    const elements = () => Array.from(popup()?.querySelectorAll('.cm-completionLabel') ?? []);
    const read = () => {
        const state = view.state;
        return [completionStatus(state), currentCompletions(state).map(item => item.label),
            selectedCompletion(state)?.label ?? null];
    };
    const display = () => popup() ? [popup().classList.contains('cm-tooltip-autocomplete-disabled'),
        elements().map(element => element.textContent)] : null;
    try {
        startCompletion(view);
        await until(() => completionStatus(view.state) === 'active');
        await new Promise(resolve => setTimeout(resolve, interactionDelay));
        // Select the option with a commit character and prove the interaction delay elapsed.
        const ready = moveCompletionSelection(true)(view);
        const initial = read();
        view.dispatch({changes: {from: 3, insert: 'o'}, selection: {anchor: 4}, userEvent: 'input.type'});
        const disabled = [read(), display()];
        let action;
        if (name === 'commands') {
            const accept = acceptCompletion(view), move = moveCompletionSelection(true)(view);
            view.contentDOM.dispatchEvent(new KeyboardEvent('keydown', {key: '.', bubbles: true, cancelable: true}));
            action = [accept, move];
        } else if (name.endsWith('_pointer')) {
            const label = name === 'pending_pointer' ? 'fox' : 'format';
            const target = elements().find(element => element.textContent === label);
            action = !target.dispatchEvent(new MouseEvent('mousedown', {bubbles: true, cancelable: true}));
        } else if (name === 'reply' || name === 'sync') {
            await until(() => release);
            if (name === 'reply') {
                release({from: 2, options: [{label: 'foobar'}]});
                await until(() => completionStatus(view.state) === 'active');
            } else {
                // The sync timer can republish surviving results before the refresh finishes.
                await until(() => currentCompletions(view.state).length > 0);
            }
            action = [read(), display(), acceptCompletion(view)];
        } else {
            await until(() => calls.length === 2);
            await until(() => completionStatus(view.state) === null);
            action = display();
        }
        rows.push({name, typingDelay, updateSyncTime, interactionDelay, ready, initial, disabled,
            action, calls: calls.slice(), doc: view.state.doc.toString(), picks: picks.slice(), final: read()});
    } finally {
        view.destroy();
    }
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
