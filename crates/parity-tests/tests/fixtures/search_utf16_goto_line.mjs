// Capture with capture_browser_fixture.mjs and @codemirror/search.
import {EditorState, Text} from '@codemirror/state';
import {EditorView, getDialog} from '@codemirror/view';
import {gotoLine} from '@codemirror/search';

const rows = [];
const lines = ['x😀\r', '', '\ud800abc', 'end'];
const units = text => Array.from({length: text.length}, (_, at) => text.charCodeAt(at));
const reveal = EditorView.scrollIntoView(0).type;
for (const [name, start, input, move, extraLines = 0] of [
    ['exact surrogate interior', 1, '1:2'],
    ['empty line and oversized column', 2, '2:' + '9'.repeat(310)],
    ['relative percentage', 0, '+50%'],
    ['negative percentage', 8, '-25%'],
    ['unsigned percentage rounds an exact half upward', 0, '25%', null, 6],
    ['percent suffix follows the column', 1, '75:3%'],
    ['column without line keeps opening line', 11, ':2%'],
    ['sign without line keeps opening line', 11, '+%'],
    ['zero clips to first line', 11, '0:3%'],
    ['positive Infinity clips to last line', 0, '9'.repeat(310) + ':1'],
    ['negative Infinity clips to first line', 9, '-' + '9'.repeat(310)],
    ['explicit custom line separator does not change stored offsets', 9, '1:4'],
    ['relative input uses opening state after selection moves', 8, '-1:1', 0],
    ['missing column closes without scrolling', 8, '3:', 1],
    ['leading whitespace is invalid', 2, ' +1'],
    ['invalid percent order closes without changing selection', 7, '50%:1'],
]) {
    const doc = [...lines, ...Array(extraLines).fill('more')];
    const parent = document.body.appendChild(document.createElement('div'));
    let scroll = null, destination = null;
    const view = new EditorView({parent, state: EditorState.create({doc: Text.of(doc), selection: {anchor: start}, extensions: [
        EditorState.lineSeparator.of('::'),
        EditorView.updateListener.of(update => {
            for (const transaction of update.transactions) for (const effect of transaction.effects) {
                if (effect.is(reveal)) {
                    scroll = effect.value.y;
                    destination = effect.value.range.from;
                }
            }
        }),
    ]})});
    try {
        if (!gotoLine(view)) throw new Error('expected a dialog');
        const form = getDialog(view, 'cm-goto-line').dom.querySelector('form');
        const field = form.querySelector('input');
        const initial = field.value;
        if (move != null) view.dispatch({selection: {anchor: move}});
        field.value = input;
        form.dispatchEvent(new Event('submit', {bubbles: true, cancelable: true}));
        await Promise.resolve();
        await Promise.resolve();
        rows.push(JSON.stringify({name, lines: doc.map(units), start, move, input, initial,
            head: view.state.selection.main.head, destination, scroll, closed: !getDialog(view, 'cm-goto-line')}));
    } finally {
        view.destroy();
        parent.remove();
    }
}
globalThis.nativeSupport = rows;
