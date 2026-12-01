// Replay through capture_browser_fixture.mjs with @codemirror/view.
import {EditorSelection, EditorState, Transaction} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const enc = new TextEncoder();
function offsets(source) {
    let bytes = 0, index = 0;
    const result = [[bytes, index]];
    for (const part of source.match(/\r\n|[^]/gu) ?? []) {
        if (part.length === 2 && part !== '\r\n') result.push(null);
        bytes += enc.encode(part).length;
        index += part.length;
        result.push([bytes, index]);
    }
    return result;
}

function run(source, cursors, kind, text) {
    const before = offsets(source);
    let operation = null;
    const view = new EditorView({
        doc: source,
        selection: EditorSelection.create(cursors.map(p => EditorSelection.cursor(p))),
        extensions: EditorState.allowMultipleSelections.of(true),
        parent: document.body,
        dispatchTransactions(trs, view) {
            [operation] = trs;
            view.update(trs);
        },
    });
    view.focus();
    const data = new DataTransfer();
    if (kind === 'paste') data.setData('text/plain', text);
    const evt = new ClipboardEvent(kind, {clipboardData: data, bubbles: true, cancelable: true});
    if (view.contentDOM.dispatchEvent(evt)) throw new Error(`Clipboard event was not handled: ${kind}`);
    let after = '', index = 0;
    const edits = [];
    operation?.changes.iterChanges((from, to, _a, _b, insert) => {
        const [a, start] = before[from], [b, end] = before[to];
        const literal = insert.toString();
        after += source.slice(index, start) + literal;
        index = end;
        edits.push([a, b, literal]);
    }, true);
    after += source.slice(index);
    const end = offsets(after);
    const result = {
        source, initial: cursors.map(at => before[at][0]), kind, text: text ?? null,
        clipboard: kind === 'paste' ? null : data.getData('text/plain'),
        after, edits, event: operation?.annotation(Transaction.userEvent) ?? null,
        cursors: view.state.selection.ranges.map(range => [end[range.head][0], range.assoc]),
        scroll: operation?.scrollIntoView ?? false,
    };
    view.destroy();
    return result;
}

const rows = [
    run('a\r猫\r\nend', [3], 'cut'),
    run('👋\rbbb\r\nzzz', [4], 'paste', '猫'),
    run('a\r海\r\n星\rrest', [2, 4], 'copy'),
    run('🐋\rx\ry\nrest', [4, 6], 'paste', '海\r星'),
    run('☃\r\n二\rthree\r\nlast', [2, 3, 6], 'copy'),
    run('🌙\r\nAA\rBBB', [4, 5, 7], 'paste', '二\nthree'),
];
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
