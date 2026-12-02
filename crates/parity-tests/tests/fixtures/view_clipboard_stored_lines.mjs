// Capture with capture_browser_fixture.mjs and @codemirror/view.
import {EditorSelection, EditorState, Text, Transaction} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const encoder = new TextEncoder(), rows = [];
const separator = '||';
const byte = (doc, pos) => encoder.encode(doc.toString().slice(0, pos)).length;
function create(lines, heads, listener) {
    return new EditorView({
        state: EditorState.create({doc: Text.of(lines),
            selection: EditorSelection.create(heads.map(pos => EditorSelection.cursor(pos))),
            extensions: [EditorState.allowMultipleSelections.of(true), EditorState.lineSeparator.of(separator)]}),
        parent: document.body,
        dispatchTransactions(trs, view) { for (const tr of trs) listener?.(tr); view.update(trs); },
    });
}
function clipboard(view, kind, input) {
    view.focus();
    if (!view.hasFocus) throw Error('editor did not get focus');
    const data = new DataTransfer();
    if (kind === 'paste') data.setData('text/plain', input);
    const event = new ClipboardEvent(kind, {clipboardData: data, bubbles: true, cancelable: true});
    view.contentDOM.dispatchEvent(event);
    if (!event.defaultPrevented) throw Error(`unhandled ${kind}`);
    return data.getData('text/plain');
}
for (const [name, lines, heads, input, copyLines] of [
    ['ordinary paste keeps unmatched LF and CRLF', ['🐙 tail'], [2], 'a\nb||c\r\nz'],
    ['distributed paste keeps literal breaks in each line', ['🐙 tail end'], [2, 8], 'a\nb||c\r\nz'],
    ['linewise paste matches copied content LF', ['🐙 tail'], [2], null, ['a\nb', 'other']],
]) {
    let copy = null;
    const view = create(lines, heads, tr => {
        if (!tr.docChanged) return;
        const changes = [];
        tr.changes.iterChanges((from, to, _a, _b, text) => {
            changes.push([byte(tr.startState.doc, from), byte(tr.startState.doc, to), text.toJSON()]);
        });
        rows.push({name, lines, heads: heads.map(at => byte(tr.startState.doc, at)), separator,
            input: copy ?? input, copyLines, expected: {changes, lines: tr.newDoc.toJSON(),
                carets: tr.newSelection.ranges.map(r => byte(tr.newDoc, r.head)),
                event: tr.annotation(Transaction.userEvent), scroll: tr.scrollIntoView}});
    });
    try {
        if (copyLines) {
            const origin = create(copyLines, [1]);
            try { copy = clipboard(origin, 'copy'); } finally { origin.destroy(); }
        }
        clipboard(view, 'paste', copy ?? input);
    } finally {
        view.destroy();
    }
}
if (rows.length !== 3) throw Error('expected one accepted paste for each case');
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
