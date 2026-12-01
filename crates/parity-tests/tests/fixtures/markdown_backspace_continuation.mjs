// Regenerate with Node 22.14+ and the pinned npm archives:
// node crates/parity-tests/tests/fixtures/markdown_backspace_continuation.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'markdown-backspace-continuation-'));
const {pins, load} = pinnedModules(resolve(process.argv[2]), root);
const emit = row => console.log(JSON.stringify(row));
try {
    const name = '@codemirror/lang-markdown';
    const {markdown, deleteMarkupBackward} = await load(name);
    const {EditorSelection, EditorState, Transaction} = await load('@codemirror/state');
    const {version, integrity, commit} = pins.get(name);
    emit({name, version, integrity, commit});

    for (const [name, marked] of [
        ['nonbreaking space at the marker-width boundary', '- 猫\n \u00a0|tail'],
        ['two multibyte characters can make up the whole prefix', '- 猫\n\u00a0\u00a0|tail'],
        ['excess Unicode padding preserves the prefix', '- 猫\n \u00a0\u2003|tail'],
        ['excess ASCII padding preserves the prefix', '- 猫\n    |tail'],
        ['BOM before the cutoff in a quoted list', '> - 犬\n> \ufeff\u2003 |tail'],
        ['a full prefix with nonblank text declines', '- 猫\nx\u00a0|tail'],
        ['a cutoff within a surrogate pair declines', '- 猫\n 😀 |tail'],
        ['a prefix ending within a surrogate pair declines', '-  猫\n  |😀tail'],
        ['NEL is not command whitespace', '- 猫\n \u00a0\u0085|tail'],
        ['two carets delete Unicode whitespace in one transaction', '- |猫\n- 犬\n \u00a0\u2003|tail'],
        ['one unsupported caret cancels both edits', '- |猫\n- 犬\n \u00a0\u0085|tail'],
    ]) {
        let source = '';
        const heads = [];
        for (const ch of marked) {
            if (ch === '|') heads.push(source.length);
            else source += ch;
        }
        const main = heads.length - 1;
        const state = EditorState.create({doc: source,
            selection: EditorSelection.create(heads.map(at => EditorSelection.cursor(at)), main),
            extensions: [markdown({addKeymap: false}), EditorState.allowMultipleSelections.of(true)]});
        let update;
        const handled = deleteMarkupBackward({state, dispatch(tr) { update = tr; }});
        assert.equal(handled, !!update);
        const byte = (doc, at) => Buffer.byteLength(doc.sliceString(0, at));
        let result = null;
        if (update) {
            const changes = [];
            update.changes.iterChanges((from, to, _fromB, _toB, insert) => {
                changes.push([byte(state.doc, from), byte(state.doc, to), insert.toString()]);
            });
            result = {changes, text: update.newDoc.toString(),
                heads: update.newSelection.ranges.map(range => byte(update.newDoc, range.head)),
                main: update.newSelection.mainIndex, event: update.annotation(Transaction.userEvent),
                scroll: update.scrollIntoView};
        }
        emit({name, source, heads: heads.map(at => byte(state.doc, at)), main, result});
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
