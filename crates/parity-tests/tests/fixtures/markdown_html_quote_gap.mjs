// Regenerate from the repository root with Node 22.14+:
// node crates/parity-tests/tests/fixtures/markdown_html_quote_gap.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'markdown-html-quote-gap-'));
try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), root);
    const {markdown, markdownLanguage, insertNewlineContinueMarkup, deleteMarkupBackward} =
        await load('@codemirror/lang-markdown');
    const {EditorState, EditorSelection, Transaction} = await load('@codemirror/state');
    const packages = ['@codemirror/lang-markdown', '@codemirror/lang-html', '@codemirror/language',
        '@codemirror/state', '@lezer/markdown', '@lezer/html'].map(packageName => {
        const {name, version, integrity, commit} = pins.get(packageName);
        return {name, version, integrity, commit};
    });
    console.log(JSON.stringify({packages}));

    for (const [name, marked, command = 'enter'] of [
        ['after a quote marker inside an HTML block', '> <div>\n>¦ alpha\n> </div>'],
        ['after a quote marker before an HTML closing tag', '> <div>\n> alpha\n>¦ </div>'],
        ['after a quote marker inside a comment block', '> <!-- 猫\r\n>¦ café 😀\r\n> -->'],
        ['after a quote marker inside an inline HTML tag', '> prose <span\n>¦ title="猫">text</span>'],
        ['after the outer of two nested quote markers', '> > <div>\n>¦ > alpha\n> > </div>'],
        ['after both nested quote markers in an HTML block', '> > <div>\n> >¦ alpha\n> > </div>'],
        ['after the quote marker of an HTML script block', '> <script>\n>¦ const x = 1\n> </script>'],
        ['two quote gaps in one transaction', '> <div>\n>¦ alpha\n>¦ beta\n> </div>'],
        ['one quote gap and one point in mounted content', '> <div>\n>¦ alpha\n> be¦ta\n> </div>'],
        ['after the space inside the overlay', '> <div>\n> ¦alpha\n> </div>'],
        ['backspace cannot reach across an HTML overlay', '> <div>\n> ¦alpha\n> </div>', 'delete'],
        ['backspace at a quote gap with no opening space', '>\n> <div>\n>¦ alpha\n> </div>', 'delete'],
        ['backspace at a quote gap after a spaced opener', '> <div>\n>¦ alpha\n> </div>', 'delete'],
    ]) {
        const separator = marked.includes('\r\n') ? '\r\n' : '\n';
        const pieces = marked.split('¦');
        const source = pieces.join('');
        let editorOffset = 0;
        const ranges = pieces.slice(0, -1).map(part => {
            editorOffset += part.split(separator).join('\n').length;
            return EditorSelection.cursor(editorOffset);
        });
        const main = ranges.length - 1;
        const state = EditorState.create({doc: source, selection: EditorSelection.create(ranges, main),
            extensions: [markdown({addKeymap: false}), EditorState.allowMultipleSelections.of(true),
                EditorState.lineSeparator.of(separator)]});
        const byteAt = (state, at) => Buffer.byteLength(state.sliceDoc(0, at));
        const heads = ranges.map(({head}) => byteAt(state, head));
        const markdownSides = ranges.map(({head}) => [-1, 1].map(side =>
            markdownLanguage.isActiveAt(state, head, side)));
        let update;
        const run = command === 'enter' ? insertNewlineContinueMarkup : deleteMarkupBackward;
        const handled = run({state, dispatch(tr) { update = tr; }});
        assert.equal(handled, !!update);
        let result = null;
        if (update) {
            const changes = [];
            update.changes.iterChanges((from, to, _fromB, _toB, insert) => {
                changes.push([byteAt(state, from), byteAt(state, to), insert.sliceString(0, insert.length, separator)]);
            });
            const next = update.state;
            result = {changes, text: next.sliceDoc(), main: next.selection.mainIndex,
                heads: next.selection.ranges.map(({head}) => byteAt(next, head)),
                event: update.annotation(Transaction.userEvent), scroll: update.scrollIntoView};
        }
        console.log(JSON.stringify({name, source, command, heads, main, markdownSides, result}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
