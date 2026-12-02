// Capture with capture_browser_fixture.mjs and @codemirror/view.
import {EditorState, RangeSet, Text} from '@codemirror/state';
import {Decoration, EditorView} from '@codemirror/view';

const rows = [];
for (const [name, separator, lines, actions, atom] of [
    ['content CR just before a stored LF', '||', ['🐙\r', 'tail', 'z'], [[3, 1, -1], [3, 2, -1], [3, 3, -1]]],
    ['default separator with prebuilt content CR', null, ['ab\rcd', 'xy'], [[4, 3, 1], [2, 2, -1]]],
    ['embedded LF does not start a visual line', '||', ['猫\nword', 'last'], [[3, 3, 1], [2, 2, 1]]],
    ['atomic jump counts the content CR', '||', ['a\r', 'xyz'], [[3, 1, 1]], [0, 6]],
]) {
    const doc = Text.of(lines);
    const source = doc.toString();
    const byte = at => new TextEncoder().encode(source.slice(0, at)).length;
    let fired;
    const extensions = [EditorView.updateListener.of(update => {
        if (update.transactions.some(tr => tr.isUserEvent('select.pointer'))) fired = true;
    })];
    if (separator) extensions.push(EditorState.lineSeparator.of(separator));
    if (atom) extensions.push(EditorView.atomicRanges.of(() => RangeSet.of([
        Decoration.mark({class: 'atom'}).range(...atom),
    ])));
    const view = new EditorView({state: EditorState.create({doc, extensions}), parent: document.body});
    const steps = [];
    try {
        view.focus();
        for (const [pos, detail, assoc] of actions) {
            view.posAndSideAtCoords = () => ({pos, assoc});
            fired = false;
            view.contentDOM.dispatchEvent(new MouseEvent('mousedown', {detail, button: 0, buttons: 1,
                bubbles: true, cancelable: true, clientX: -50, clientY: -50}));
            const {anchor, head, assoc: cursorSide, undirectional} = view.state.selection.main;
            steps.push({hit: byte(pos), detail, assoc, fired, selection: [byte(anchor), byte(head), cursorSide, undirectional]});
            view.dom.ownerDocument.dispatchEvent(new MouseEvent('mouseup', {button: 0, buttons: 0,
                bubbles: true, clientX: -50, clientY: -50}));
        }
    } finally {
        view.destroy();
    }
    rows.push({name, separator, lines, atom: atom ? atom.map(byte) : null, steps});
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
