// Capture with capture_browser_fixture.mjs and @codemirror/view.
// Scripted composition events and DOM edits exercise the actual observer path.
// They are not events from a physical IME.
import {EditorSelection, EditorState, Text, Transaction} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const bytes = (doc, at) => new TextEncoder().encode(doc.sliceString(0, at)).length;
const linesOf = doc => Array.from({length: doc.lines}, (_, i) => doc.line(i + 1).text);
const capture = [];

async function record(name, {lines, carets, main = 0, separator, steps}) {
    const parent = document.body.appendChild(document.createElement('div'));
    const offers = [], transactions = [];
    const view = new EditorView({doc: Text.of(lines), parent,
        selection: EditorSelection.create(carets.map(at => EditorSelection.cursor(at)), main),
        extensions: [EditorState.allowMultipleSelections.of(true),
            separator ? EditorState.lineSeparator.of(separator) : [],
            EditorView.inputHandler.of((_view, from, to, text) => { offers.push({from, to, text}); return false; }),
            EditorView.updateListener.of(update => transactions.push(...update.transactions.filter(tr => tr.docChanged)))],
    });
    const fire = (type, data = '') => view.contentDOM.dispatchEvent(new CompositionEvent(type, {bubbles: true, data}));
    try {
        view.focus();
        if (!view.hasFocus) throw Error('could not focus the editor');
        fire('compositionstart');
        for (const [index, [removed, text]] of steps.entries()) {
            const first = index === 0;
            const {doc, selection} = view.state;
            const head = selection.main.head;
            const {node, offset} = view.domAtPos(head - removed);
            if (!(node instanceof CharacterData)) throw Error('expected a text node');
            const nodeFrom = head - removed - offset, nodeTo = nodeFrom + node.length;
            fire('compositionupdate', text);
            node.replaceData(offset, removed, text);
            document.getSelection().collapse(node, offset + text.length);
            // Allow the real MutationObserver to read the DOM and dispatch the edit.
            await new Promise(resolve => setTimeout(resolve, 0));
            if (offers.length !== 1 || transactions.length !== 1) throw Error('expected one observed edit');
            const [{from, to, text: offered}] = offers.splice(0);
            const [tr] = transactions.splice(0);
            if (from !== head - removed || to !== head || offered !== text)
                throw Error(`unexpected DOM diff: ${JSON.stringify({head, from, to, offered, text})}`);
            const primaryDoc = doc.replace(from, to, Text.of([text]));
            const cursor = bytes(primaryDoc, from + text.length);
            const edits = [];
            tr.changes.iterChanges((a, b, _c, _d, insert) => edits.push([bytes(doc, a), bytes(doc, b), insert.toString()]), true);
            capture.push(JSON.stringify({name: `${name}: ${first ? 'start' : 'update'}`,
                raw: doc.toString(), lines: linesOf(doc), anchors: selection.ranges.map(r => bytes(doc, r.head)),
                main: selection.mainIndex, separator, offer: [bytes(doc, from), bytes(doc, to), text], first,
                selection: [cursor, cursor], node: [bytes(doc, nodeFrom), bytes(doc, nodeTo)],
                event: tr.annotation(Transaction.userEvent), scroll: tr.scrollIntoView, edits,
                after: tr.newDoc.toString(), afterLines: linesOf(tr.newDoc),
                ranges: tr.newSelection.ranges.map(r => [bytes(tr.newDoc, r.anchor), bytes(tr.newDoc, r.head)]),
                afterMain: tr.newSelection.mainIndex}));
        }
        fire('compositionend');
        if (view.composing) throw Error('composition did not end');
    } finally {
        view.destroy();
        parent.remove();
    }
}

await record('scripted DOM composition with multiple carets', {
    lines: ['a\r', '前x x', '別\r\nx'], carets: [5, 7, 12], main: 1, steps: [[1, '木'], [1, '文字']],
});
// The default DOM reader interprets CR/LF in a mutated node as line breaks.
// Set a separator that is absent from that node to keep the same-line CRLF.
await record('scripted DOM composition inside same-line CRLF', {
    lines: ['a\r', '前\r\nx', 'tail'], carets: [7], separator: '||', steps: [[2, '木']],
});
globalThis.nativeSupport = capture;
