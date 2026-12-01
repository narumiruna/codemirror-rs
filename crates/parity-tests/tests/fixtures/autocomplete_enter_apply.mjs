// Capture with capture_browser_fixture.mjs and @codemirror/autocomplete.
import {EditorView} from '@codemirror/view';
import {Transaction} from '@codemirror/state';
import {
    autocompletion, completionStatus, pickedCompletion, startCompletion,
} from '@codemirror/autocomplete';

const rows = [];
const utf8 = new TextEncoder();
const byteAt = (doc, pos) => utf8.encode(doc.sliceString(0, pos)).length;
for (const [name, item] of [
    ['empty apply', {label: 'café', displayLabel: 'Coffee', apply: ''}],
    ['absent apply', {label: 'café'}],
    ['custom apply', {label: 'café', apply: 'cafés 🥐'}],
    ['space apply', {label: 'café', apply: ' '}],
    ['empty label and apply', {label: '', displayLabel: 'Remove prefix', apply: ''}],
]) {
    const source = '🧪 ca!';
    const from = 3, at = 5, filter = item.label !== '';
    let picked;
    const view = new EditorView({doc: source, selection: {anchor: at}, parent: document.body,
        extensions: [
            autocompletion({interactionDelay: 0, override: [() => ({from, options: [item], filter})]}),
            EditorView.updateListener.of(update => {
                for (const transaction of update.transactions)
                    if (transaction.annotation(pickedCompletion)) picked = transaction;
            }),
        ],
    });
    try {
        const input = {from: byteAt(view.state.doc, from), at: byteAt(view.state.doc, at)};
        if (!startCompletion(view)) throw new Error('Could not start completion');
        for (let i = 0; completionStatus(view.state) === 'pending' && i < 40; i++)
            await new Promise(resolve => setTimeout(resolve, 5));
        if (completionStatus(view.state) !== 'active') throw new Error('Completion did not open');
        const key = new KeyboardEvent('keydown', {key: 'Enter', bubbles: true, cancelable: true});
        view.contentDOM.dispatchEvent(key);
        const {doc, selection} = view.state;
        rows.push({name, source, ...input, filter, item, handled: key.defaultPrevented,
            result: doc.toString(), caret: byteAt(doc, selection.main.head),
            originalItem: picked?.annotation(pickedCompletion) === item,
            userEvent: picked?.annotation(Transaction.userEvent), scroll: picked?.scrollIntoView});
    } finally {
        view.destroy();
    }
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
