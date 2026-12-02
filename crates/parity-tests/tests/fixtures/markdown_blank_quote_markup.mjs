// Replay with Node 22.14+:
// node crates/parity-tests/tests/fixtures/markdown_blank_quote_markup.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'markdown-blank-quote-markup-'));
const emit = row => console.log(JSON.stringify(row));
try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), root);
    const {markdown, insertNewlineContinueMarkup, insertNewlineContinueMarkupCommand,
        deleteMarkupBackward} = await load('@codemirror/lang-markdown');
    const {syntaxTree} = await load('@codemirror/language');
    const {EditorState, EditorSelection, Transaction} = await load('@codemirror/state');
    const packages = ['@codemirror/lang-markdown', '@lezer/markdown', '@codemirror/state'].map(packageName => {
        const {name, version, integrity, commit} = pins.get(packageName);
        return {name, version, integrity, commit};
    });
    emit({packages});

    const commands = {
        enter: insertNewlineContinueMarkup,
        tight: insertNewlineContinueMarkupCommand({nonTightLists: false}),
        delete: deleteMarkupBackward,
    };
    const byte = (state, at) => Buffer.byteLength(state.sliceDoc(0, at));
    for (const [name, marked, command = 'enter'] of [
        ['Enter on padding between bullet items', '> - 猫\n> |  \n> - 犬'],
        ['Enter past padding at the end of a quoted list', '> - 猫\n>   |'],
        ['Enter after a lazy continuation and blank quote', '> - 猫\nlazy 😀\n>   |'],
        ['Enter in CRLF leaves ordered siblings alone', '> 8. 猫\r\n> 9. 犬\r\n>   |\r\n> 10. 尾'],
        ['Enter in the innermost quote', '> > - 猫\n> >   |'],
        ['Enter after nested list items', '> - - 猫\n>     |'],
        ['Enter on tab padding in a quote', '> - 猫\n> \t|\n> - 犬'],
        ['Enter exits two aligned blank quote lines', '> - 猫\n> \n>   |'],
        ['tight Enter still exits two aligned blank quote lines', '> - 猫\n> \n>   |', 'tight'],
        ['Enter continues a list and quote in one transaction', '> - 猫|\n>   |\n> - 犬'],
        ['Backspace removes the quote prefix between items', '> - 猫\n> |    \n> - 犬', 'delete'],
        ['Backspace trims extra quote padding between items', '> - 猫\n>     |\n> - 犬', 'delete'],
        ['Backspace after a final blank quote keeps list lookup', '> - 猫\n>   |', 'delete'],
        ['no padding at the exact quote marker boundary', '> - 猫\n>|'],
        ['nonblank list continuation keeps its indentation', '> - 猫\n>   犬|  '],
        ['empty opening list marker keeps its trailing space', '> - |'],
        ['non-quote blank line remains outside the list', '- 猫\n   |\n- 犬'],
    ]) {
        const separator = marked.includes('\r\n') ? '\r\n' : '\n';
        let source = '';
        const ranges = [];
        for (const ch of marked) {
            if (ch === '|') ranges.push(EditorSelection.cursor(source.split(separator).join('\n').length));
            else source += ch;
        }
        const main = ranges.length - 1;
        const state = EditorState.create({doc: source, selection: EditorSelection.create(ranges, main),
            extensions: [EditorState.allowMultipleSelections.of(true), EditorState.lineSeparator.of(separator),
                markdown({addKeymap: false})]});
        const nodes = [];
        syntaxTree(state).iterate({enter({name, from, to}) {
            nodes.push([name, byte(state, from), byte(state, to)]);
        }});
        let update;
        const handled = commands[command]({state, dispatch(tr) { update = tr; }});
        assert.equal(handled, !!update);
        let result = null;
        if (update) {
            const next = update.state;
            const changes = [];
            update.changes.iterChanges((from, to, _fromB, _toB, insert) => {
                changes.push([byte(state, from), byte(state, to), insert.sliceString(0, insert.length, separator)]);
            });
            result = {changes, text: next.sliceDoc(), main: next.selection.mainIndex,
                heads: next.selection.ranges.map(({head}) => byte(next, head)),
                event: update.annotation(Transaction.userEvent), scroll: update.scrollIntoView};
        }
        emit({name, source, command, heads: ranges.map(({head}) => byte(state, head)), main, nodes, result});
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
