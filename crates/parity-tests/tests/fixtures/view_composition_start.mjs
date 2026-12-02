// Replay with capture_browser_fixture.mjs and the pinned @codemirror/view archive.
import {EditorSelection, EditorState, Text, Transaction} from '@codemirror/state';
import {Decoration, EditorView} from '@codemirror/view';

const capture = [];
globalThis.nativeSupport = capture;
const bytes = (text, position) => new TextEncoder().encode(text.slice(0, position)).length;
const ranges = (text, selection) => selection.ranges.map(range =>
    [bytes(text, range.anchor), bytes(text, range.head)]);

function record(name, source, selected, {type = 'compositionstart', main = 0,
    fold, wrapped = false, readOnly = false} = {}) {
    const lines = Array.isArray(source) ? source : undefined;
    const doc = lines ? lines.join('\n') : source;
    const updates = [];
    const parent = document.body.appendChild(document.createElement('div'));
    if (wrapped) parent.style.width = '90px';
    const view = new EditorView({doc: lines ? Text.of(lines) : doc, parent,
        selection: EditorSelection.create(selected.map(([a, h]) => EditorSelection.range(a, h)), main),
        extensions: [EditorState.allowMultipleSelections.of(true), EditorState.readOnly.of(readOnly),
            fold ? EditorView.decorations.of(Decoration.set([Decoration.replace({}).range(...fold)])) : [],
            wrapped ? EditorView.lineWrapping : [],
            EditorView.updateListener.of(update => updates.push(...update.transactions))],
    });
    try {
        const before = view.state.selection;
        const ends = [before.main.from, before.main.to];
        const blockStarts = ends.map(at => bytes(doc, view.lineBlockAt(at).from));
        if (wrapped && !(view.coordsAtPos(ends[0]).top < view.coordsAtPos(ends[1]).top)) {
            throw new Error('expected the selection to span multiple wrapped rows');
        }
        view.contentDOM.dispatchEvent(new CompositionEvent(type, {bubbles: true}));
        const transactions = updates.map(tr => {
            const edits = [];
            tr.changes.iterChanges((from, to, _fromNew, _toNew, insert) => {
                edits.push([bytes(doc, from), bytes(doc, to), insert.toString()]);
            }, true);
            return {edits, event: tr.annotation(Transaction.userEvent), scroll: tr.scrollIntoView,
                selectionSet: tr.selection != null};
        });
        const after = view.state.doc.toString();
        const afterLines = lines && Array.from({length: view.state.doc.lines}, (_, i) => view.state.doc.line(i + 1).text);
        capture.push(JSON.stringify({name, doc, lines, type, readOnly, selected: ranges(doc, before), main,
            blockStarts, transactions, after, afterLines, ranges: ranges(after, view.state.selection),
            afterMain: view.state.selection.mainIndex}));
    } finally {
        view.destroy();
        parent.remove();
    }
}

const doc = 'é😀\nright\nother\nend';
record('reversed primary, secondary selection and caret', doc, [[6, 1], [10, 12], [18, 18]]);
record('primary is not the first range', doc, [[0, 1], [6, 12]], {main: 1});
record('only the secondary range crosses a line boundary', doc, [[0, 1], [6, 12]]);
record('primary is a caret', doc, [[0, 0], [6, 12]]);
record('read-only', doc, [[1, 6]], {readOnly: true});
record('first update, end at start of next block', doc, [[0, 4]], {type: 'compositionupdate'});
record('joined block across a fold', 'aa hide\nhidden bb\ncc', [[1, 16]], {fold: [3, 14]});
record('same block across wrapped rows', 'some long words that wrap onto several measured rows',
    [[1, 48]], {wrapped: true});
record('delete at a recorded LF and leave another content CR next to a recorded LF',
    ['é\rX', 'b', '😀\r', 'tail'], [[2, 3], [11, 9]], {main: 1});
record('first update starts inside same-line CRLF and stays in its block',
    ['a\r\nb', 'c'], [[2, 4]], {type: 'compositionupdate'});
