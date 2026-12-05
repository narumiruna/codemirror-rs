// node markdown_unit_extended.mjs <offline-archive-root> > markdown_unit_extended.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'markdown-unit-extended-'));
try {
    const {pins, installed, load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {markdownLanguage, markdown, pasteURLAsLink, insertNewlineContinueMarkup,
        deleteMarkupBackward} = await load('@codemirror/lang-markdown');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {keymap} = await load('@codemirror/view');
    const {EditorSelection, EditorState, Text, Transaction} = await load('@codemirror/state');
    const {DocInput, foldable, getIndentation, syntaxTree} = await load('@codemirror/language');
    const {IterMode} = await load('@lezer/common');
    const {highlightTree, tags} = await load('@lezer/highlight');
    const tagNames = new Map(Object.entries(tags).map(([name, tag]) => [tag, name]));
    tagNames.set(tags.special(tags.content), 'special(content)');
    const emit = row => console.log(JSON.stringify(row));
    emit({packages: [...installed.keys()].sort().map(key => {
        const {name, version, integrity} = pins.get(key);
        return {name, version, integrity};
    })});

    const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
    function snapshot(tree) {
        const nodes = [];
        let depth = 0;
        tree.iterate({mode: IterMode.IgnoreMounts,
            enter({name, from, to}) { nodes.push([depth++, name, from, to]); },
            leave() { depth--; }});
        return nodes;
    }
    function capture(name, source, {markupAt = [], completeAt = [], pasteAt = []} = {}) {
        const raw = typeof source === 'string';
        const doc = Text.of(raw ? source.split('\n') : source);
        const tree = markdownLanguage.parser.parse(raw ? source : new DocInput(doc));
        assert.equal(tree.length, doc.length);
        const nodes = snapshot(tree);
        const state = EditorState.create({doc, extensions: markdownLanguage});
        assert.deepEqual(snapshot(syntaxTree(state)), nodes, name);
        const windows = [[0, doc.length]];
        const text = doc.toJSON().join('\n');
        for (const match of text.matchAll(/[\ud800-\udbff][\udc00-\udfff]|[\ud800-\udfff]/g)) {
            for (let i = match.index; i < match.index + match[0].length; i++) windows.push([i, i + 1]);
        }
        const highlights = windows.map(([from, to]) => {
            const spans = [];
            highlightTree(tree, {style: matched => matched.map(tag => {
                assert(tagNames.has(tag));
                return tagNames.get(tag);
            }).join(' ') || null}, (start, end, paint) => {
                const last = spans.at(-1);
                if (last?.[1] === start && last[2] === paint) last[1] = end;
                else spans.push([start, end, paint]);
            }, from, to);
            return [[from, to], spans];
        });
        const lines = Array.from({length: doc.lines}, (_, i) => doc.line(i + 1));
        const folds = lines.map(({from, to}) => {
            const fold = foldable(state, from, to);
            return fold ? [fold.from, fold.to] : null;
        });
        const indents = lines.map(({from}) => getIndentation(state, from));
        const comments = state.languageDataAt('commentTokens', doc.length, -1);
        assert.deepEqual(state.facet(keymap), [], name);
        assert.deepEqual(state.languageDataAt('autocomplete', doc.length, -1), [], name);
        const markup = markupAt.map(([key, head]) => {
            const state = EditorState.create({doc, selection: EditorSelection.single(head), extensions: markdownLanguage});
            let tr = null;
            const command = key === 'Enter' ? insertNewlineContinueMarkup : deleteMarkupBackward;
            assert.equal(command({state, dispatch(value) { tr = value; }}), tr !== null);
            return {key, head, result: tr && {lines: tr.newDoc.toJSON().map(units),
                head: tr.newSelection.main.head, event: tr.annotation(Transaction.userEvent), scroll: tr.scrollIntoView}};
        });
        // The parser handle installs neither service. Probe them separately,
        // with the stock Markdown completion source and the exported paste handler.
        const completion = completeAt.map(pos => {
            const editor = EditorState.create({doc, extensions: markdown({base: markdownLanguage})});
            const [source] = editor.languageDataAt('autocomplete', pos, -1);
            const result = source(new CompletionContext(editor, pos, false));
            return {pos, result: result && {from: result.from, to: result.to, count: result.options.length,
                first: result.options.slice(0, 3).map(({label, type}) => [label, type])}};
        });
        const paste = pasteAt.map(([anchor, head, clipboard]) => {
            const state = EditorState.create({doc, selection: EditorSelection.single(anchor, head), extensions: markdownLanguage});
            let tr = null;
            const event = {clipboardData: {getData(type) { assert.equal(type, 'text/plain'); return clipboard; }}};
            const view = {state, dispatch(spec) { assert.equal(tr, null); tr = state.update(spec); }};
            assert.equal(pasteURLAsLink.domEventHandlers.paste(event, view), tr !== null);
            return {anchor, head, clipboard: units(clipboard), result: tr && {lines: tr.newDoc.toJSON().map(units),
                head: tr.newSelection.main.head, event: tr.annotation(Transaction.userEvent), scroll: tr.scrollIntoView}};
        });
        emit({name, ...(raw ? {raw: units(source)} : {lines: source.map(units)}),
            nodes, highlights, folds, indents, comments, markup, completion, paste});
    }

    capture('inline stock extensions around exact surrogate units',
        '# 😀 ~~*a\ud800*~~ H~2~O x^2^ :wave_1: \udc00');
    capture('script escapes and script contents are not parsed as prose',
        'H~2\\~3~ x^\\^😀^ ~a*b~ :x9: `~~not~~ :no:`');
    capture('tasks and explicit markup commands at pair interior',
        ['- [X] 😀 ~~done~~', '- [ ] \ud800 :wave:', '- [x] tail'], {markupAt: [['Enter', 7], ['Backspace', 6]]});
    capture('ordered quoted tasks and continued body', ['> 1. [x] 😀', '>    continued ~2~', '> 2. [ ] \udc00']);
    capture('table cells, empty cells, escaped pipe and extended inline nodes',
        ['| 😀 | \ud800 | z |', '| :-- | --: | --- |', '| a\\|b | | :ok: |', '| ~~x~~ | ^y^ | \udc00 |', '', 'tail']);
    capture('quoted table', ['> a | 😀', '> -- | --', '> ~x~ | \ud800']);
    capture('bare and angle autolinks and surrogate in URL path',
        '😀 (https://example.test/\ud800p(q)). www.example.test/😀 :ok: a@example.test <https://ex.test/\udc00>');
    capture('autolink in bracket label, email schemes, and punctuation trimming',
        '[https://example.test/x[y]](dest) mailto:a@example.test xmpp:b@example.test/res https://example.test/q&amp;');
    capture('raw CRLF, a literal CR and Unicode separators',
        '- [x] 😀\r\n- [ ] \ud800\r\n\r\n:x:\rtext\u2028~2~\u2029^\udc00^');
    capture('stored line breaks and literal CR LF content',
        ['- [x] 😀\r\ntext', '- [ ] \ud800', '', ':x:\rtext\n# not a header\u2028~2~\u2029^\udc00^', '']);
    capture('stored literal LF is not a table separator', ['a | b\n-- | --', 'row']);
    capture('raw LF is a table separator', 'a | b\n-- | --\nrow');
    capture('outer HTML and fence only', ['<div>', '😀', '</div>', '', '```json', '{"x": "\ud800"}', '```', '', ':ok:']);
    capture('script escape ends between surrogate halves', 'a ~\\😀~ b ^\\\ud800^ c ~\\\udc00~');
    capture('tilde runs, emphasis nesting, and skipped inline forms',
        '~~~a~~~ x~~b~~y ~~ c ~~ ~a\\ b~ *~~a~~* ^^a^^ ~~`a`~~ \\:not:');
    capture('marker-only item requires a literal space or tab', ['- [x] ', '- [ ]', '- [X]\t', '- [x]\r', '- [x]\n']);
    capture('literal CR and LF at table cell edges are not padding', ['|\r😀\n| \ud800 |', '| --- | --- |', '| \r | \n |']);
    capture('raw CR remains a table cell character at end of line', 'a | 😀\r\n-- | --\r\n~x~ | \ud800\r\n');
    capture('task starts on a subsequent paragraph in the item', ['- intro', '', '  [x] later', '  ~2~']);
    capture('table loses to setext underline', ['a | b', '-- | --', '---']);
    capture('table interruption after a prose line', ['para', 'a | b', '-- | --', 'x | y']);
    capture('list task competes with table parser', ['- [x] a | 😀', '  -- | --', '  ~2~ | :ok:']);
    capture('task followed by a table candidate', ['- [x] item', '  a | b', '  -- | --', '  x | y']);
    capture('prose completion in a task stops at a link boundary',
        ['- [x] 😀 <d', '- [ ] [<d](url)'], {completeAt: [11, 21]});
    capture('explicit URL paste can wrap a surrogate half but not a bare autolink',
        ['- [x] 😀 and https://ex.test/\ud800q'], {pasteAt: [[7, 8, 'www.example.test/\udc00'], [16, 18, 'https://example.test/']]});
    capture('non-one nested ordered list can interrupt prose', ['1. outer', '   8) [x] inner', '   9) [ ] next']);
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
