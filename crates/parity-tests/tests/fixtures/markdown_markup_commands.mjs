// Regenerate with Node 22.14+:
// node crates/parity-tests/tests/fixtures/markdown_markup_commands.mjs <archive-root> > crates/parity-tests/tests/fixtures/markdown_markup_commands.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = realpathSync(mkdtempSync(join(tmpdir(), 'markdown-markup-commands-')));
const {pins, load} = pinnedModules(resolve(process.argv[2]), root);
const emit = row => console.log(JSON.stringify(row));
try {
    const packageName = '@codemirror/lang-markdown';
    const {markdown, insertNewlineContinueMarkup, insertNewlineContinueMarkupCommand,
        deleteMarkupBackward} = await load(packageName);
    const {EditorState, EditorSelection, Transaction} = await load('@codemirror/state');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {runScopeHandlers} = await load('@codemirror/view');
    const {name, version, integrity, commit} = pins.get(packageName);
    emit({name, version, integrity, commit});

    const commands = {
        enter: insertNewlineContinueMarkup,
        tight: insertNewlineContinueMarkupCommand({nonTightLists: false}),
        delete: deleteMarkupBackward,
    };
    for (const [name, marked, command, mode = 'no-keymap', nonempty = false] of [
        ['stock planner', '> note|', 'enter', 'stock'],
        ['catalog planner', '> note|', 'enter', 'catalog'],
        ['empty second item makes a tight list loose', '1. α 😀\r\n2. |', 'enter'],
        ['tight option exits and renumbers', '1. α 😀\r\n2. |\r\n3. tail', 'tight'],
        ['tight option does not tighten a loose list', '- one\n\n- 二|', 'tight'],
        ['two carets continue in one transaction', '- cafés|\n- 猫|', 'enter'],
        ['nonbreaking space in a continuation prefix', '- 猫 😀|\n \u00a0tail|', 'enter', 'stock'],
        ['BOM in a continuation prefix', '- 猫|\n\ufeff\u00a0tail|', 'enter'],
        ['vertical tabs in a continuation prefix', '- 猫|\n\v\vtail|', 'enter'],
        ['nested continuation counts a tab after nonbreaking space', '- outer\n  - 猫|\n\u00a0\t\u00a0\u00a0tail|', 'enter'],
        ['one em space is still one prefix character', '- 猫|\n\u2003tail|', 'enter'],
        ['NEL is not command whitespace', '- 猫|\n \u0085tail|', 'enter'],
        ['a split surrogate does not make a continuation empty', '- 猫|\n 😀|', 'enter'],
        ['backspace at two markers', '- |猫\n-    |犬', 'delete'],
        ['nonempty selection declines', '- item|', 'enter', 'no-keymap', true],
        ['second caret outside markup declines', '- item|\n\nplain|', 'enter'],
        ['inside an HTML mount declines for both carets', '> first|\n> inline <span cl|ass="猫">text</span>', 'enter'],
        ['enter can use Markdown on either HTML edge', '> inline |<span>猫</span>|', 'enter'],
        ['JSON fence mount declines for both carets', '> item|\n>\n> ```data\n> |{"猫":1}\n> ```', 'enter', 'mounted'],
        ['no Markdown extension declines', '- item|', 'enter', 'none'],
    ]) {
        const separator = marked.includes('\r\n') ? '\r\n' : '\n';
        let source = '';
        const ranges = [];
        for (const ch of marked) {
            if (ch === '|') {
                const at = source.split(separator).join('\n').length;
                ranges.push(EditorSelection.range(at - (nonempty ? 1 : 0), at));
            } else {
                source += ch;
            }
        }
        const main = ranges.length - 1;
        const extensions = [EditorState.allowMultipleSelections.of(true), EditorState.lineSeparator.of(separator)];
        if (mode !== 'none') {
            extensions.push(markdown({addKeymap: ['stock', 'catalog'].includes(mode),
                defaultCodeLanguage: mode === 'mounted' ? jsonLanguage : undefined}));
        }
        const state = EditorState.create({doc: source, selection: EditorSelection.create(ranges, main), extensions});
        const key = command === 'delete' ? 'Backspace' : 'Enter';
        let update;
        const handled = commands[command]({state, dispatch(tr) { update = tr; }});
        assert.equal(handled, !!update);
        const bound = runScopeHandlers({state, dispatch() {}}, {key}, 'editor');
        const byteAt = (scopedState, at) => Buffer.byteLength(scopedState.sliceDoc(0, at));
        const selection = ranges.map(({anchor, head}) => [byteAt(state, anchor), byteAt(state, head)]);
        let result = null;
        if (update) {
            const next = update.state;
            const changes = [];
            update.changes.iterChanges((from, to, _fromB, _toB, insert) => {
                changes.push([byteAt(state, from), byteAt(state, to), insert.sliceString(0, insert.length, separator)]);
            });
            result = {changes, text: next.sliceDoc(), main: next.selection.mainIndex,
                heads: next.selection.ranges.map(({head}) => byteAt(next, head)),
                event: update.annotation(Transaction.userEvent), scroll: update.scrollIntoView};
        }
        emit({name, source, command, mode, selection, main, bound, result});
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
