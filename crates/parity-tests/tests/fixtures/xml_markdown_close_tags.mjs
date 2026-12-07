// Replay: node xml_markdown_close_tags.mjs <offline SHA-512 archive root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'supply the offline archive root');
const scratch = mkdtempSync(join(tmpdir(), 'xml-markdown-close-tags-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState, EditorSelection, Transaction} = await load('@codemirror/state');
    const {EditorView} = await load('@codemirror/view');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {autoCloseTags, xmlLanguage} = await load('@codemirror/lang-xml');
    const configured = xmlLanguage.configure({}, 'xml-mounted');
    const language = markdown({
        codeLanguages: label => label === 'mx' ? configured : null,
        defaultCodeLanguage: configured,
        completeHTMLTags: false,
    });
    const named = text => `\`\`\`mx options\r\n${text}\r\n\`\`\``;
    const quoted = text => `> \`\`\`other\r\n> ${text.replaceAll('\r\n', '\r\n> ')}\r\n> \`\`\``;
    const prefix = '😀 Markdown\r\n\r\n';

    function selection(source, state) {
        const {byteAt} = projectedOffsets(source);
        return {main: state.selection.mainIndex, ranges: state.selection.ranges.map(range =>
            [byteAt(range.anchor), byteAt(range.head), range.assoc])};
    }

    for (const [name, marked, typed, main, completed] of [
        ['named-open', prefix + named('<ns:鳥|'), '>', 0, true],
        ['named-replace-following-gt', prefix + named('<𐀀|>text'), '>', 0, true],
        ['named-existing-close', prefix + named('<root|</root>'), '>', 0, false],
        ['quoted-fallback-open', prefix + quoted('<root id="😀"\r\n  |'), '>', 0, true],
        ['quoted-fallback-slash', prefix + quoted('<ns:鳥>\r\n😀<|>tail'), '/', 0, true],
        ['quoted-fallback-in-attribute', prefix + quoted('<root id="<|"/>'), '/', 0, false],
        ['mixed-carets', prefix + named('<鳥|') + '\r\n\r\nplain|\r\n\r\n' + quoted('<𐀀|'), '>', 2, true],
        ['xml and Markdown HTML block', named('<鳥|') + '\r\n\r\n<div|', '>', 0, true],
        ['outside-main-caret', '😀 Markdown|\r\n\r\n' + named('<鳥|'), '>', 0, false],
        ['handler-not-installed', prefix + named('<root|'), '>', 0, false],
    ]) {
        let source = '';
        const carets = [];
        for (const [index, part] of marked.split('|').entries()) {
            if (index) carets.push(EditorSelection.cursor(source.replaceAll('\r\n', '\n').length));
            source += part;
        }
        const start = EditorState.create({doc: source, selection: EditorSelection.create(carets, main),
            extensions: [language, EditorState.allowMultipleSelections.of(true),
                name === 'handler-not-installed' ? [] : autoCloseTags]});
        const initial = selection(source, start);
        const at = start.selection.main.head;
        let base, transactions;
        const view = {state: start, composing: false, dispatch: steps => { transactions = steps; }};
        const getDefault = () => base ??= start.update(start.replaceSelection(typed),
            {userEvent: 'input.type', scrollIntoView: true});
        const handled = start.facet(EditorView.inputHandler).some(run => run(view, at, at, typed, getDefault));
        assert.equal(handled, completed, name);
        const steps = (transactions ?? [getDefault()]).map(transaction => {
            const {byteAt} = projectedOffsets(source);
            const changes = [];
            transaction.changes.iterChanges((from, to, _fromB, _toB, insert) =>
                changes.push([byteAt(from), byteAt(to), insert.toString()]));
            source = projectInput(source, transaction);
            return {source, selection: selection(source, transaction.state), changes,
                event: transaction.annotation(Transaction.userEvent), scroll: transaction.scrollIntoView};
        });
        console.log(JSON.stringify({name, source: marked.replaceAll('|', ''), initial, typed, steps}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
