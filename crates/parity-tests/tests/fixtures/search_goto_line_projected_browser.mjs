// Capture with capture_browser_fixture.mjs and the SHA-512-pinned codemirror package.
import {basicSetup} from 'codemirror';
import {EditorState} from '@codemirror/state';
import {EditorView, getDialog} from '@codemirror/view';
import {gotoLine} from '@codemirror/search';

const rows = [];
const byteLength = value => new TextEncoder().encode(value).length;
for (const [name, separator, anchor, input] of [
    ['lone CR creates another line', null, 'lead', '3:2'],
    ['relative motion reads projected origin', null, 'second', '-1:2'],
    ['absolute percentage uses projected line count', null, 'lead', '60%'],
    ['blank line remains a target', null, 'second', '+1'],
    ['invalid input leaves the head unchanged', null, 'last', '1:'],
    ['explicit CRLF leaves a content CR', '\r\n', 'second', '2:5'],
]) {
    const source = separator === null ? 'lead\r\n😀A\rsecond\n\nlast' : 'lead\r\n😀A\rsecond\r\n\r\nlast';
    const rawToEditor = raw => separator === null ? raw.replace(/\r\n|\r/g, '\n') : raw.split(separator).join('\n');
    const prefix = source.slice(0, source.indexOf(anchor));
    const offsets = [0];
    let bytes = 0;
    const parts = source.match(/\r\n|[^]/gu);
    for (const part of parts) {
        if (part !== '\r\n' && part.length === 2) offsets.push(null);
        offsets.push(bytes += byteLength(part));
    }
    const parent = document.body.appendChild(document.createElement('div'));
    let scroll = null;
    const view = new EditorView({parent, state: EditorState.create({doc: source,
        selection: {anchor: rawToEditor(prefix).length},
        extensions: [basicSetup, separator === null ? [] : EditorState.lineSeparator.of(separator),
            EditorView.updateListener.of(update => {
                for (const tx of update.transactions) {
                    for (const effect of tx.effects) {
                        if (effect.value?.range && effect.value?.y) scroll = effect.value.y;
                    }
                }
            }),
        ],
    })});
    try {
        if (!gotoLine(view)) throw new Error('expected a dialog');
        const form = getDialog(view, 'cm-goto-line').dom.querySelector('form');
        const field = form.querySelector('input');
        const initial = field.value;
        field.value = input;
        form.dispatchEvent(new Event('submit', {bubbles: true, cancelable: true}));
        await Promise.resolve();
        await Promise.resolve();
        const head = view.state.selection.main.head;
        if (offsets[head] == null) throw new Error(`unrepresentable cursor ${head}`);
        rows.push(JSON.stringify({name, source, separator, anchor: byteLength(prefix), input, initial,
            head: offsets[head], scroll, closed: !getDialog(view, 'cm-goto-line')}));
    } finally {
        view.destroy();
        parent.remove();
    }
}
globalThis.nativeSupport = rows;
