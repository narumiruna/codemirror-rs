// node markdown_unit_syntax.mjs <offline-archive-root> > markdown_unit_syntax.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'markdown-unit-syntax-'));
try {
    const {pins, installed, load} = pinnedModules(archives, scratch, {offline: true});
    const {commonmarkLanguage, markdown} = await load('@codemirror/lang-markdown');
    const {parser} = await load('@lezer/markdown');
    const {DocInput, foldable, getIndentation} = await load('@codemirror/language');
    const {EditorState, EditorSelection, Text, Transaction} = await load('@codemirror/state');
    const {selectParentSyntax} = await load('@codemirror/commands');
    const {IterMode} = await load('@lezer/common');
    const {highlightTree, tags} = await load('@lezer/highlight');
    const tagNames = new Map(Object.entries(tags).map(([name, tag]) => [tag, name]));
    const stock = markdown().language.parser;
    const packages = [...installed.keys()].sort().map(key => {
        const {name, version, integrity} = pins.get(key);
        return {name, version, integrity};
    });
    console.log(JSON.stringify({packages}));

    function snapshot(parser, input) {
        const tree = parser.parse(input);
        assert.equal(tree.length, input.length);
        const nodes = [];
        let depth = 0;
        tree.iterate({
            mode: IterMode.IgnoreMounts,
            enter({name, from, to}) { nodes.push([depth++, name, from, to]); },
            leave() { depth--; },
        });
        return nodes;
    }

    const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
    function capture(name, source) {
        const stored = Array.isArray(source);
        const input = () => stored ? new DocInput(Text.of(source)) : source;
        const nodes = snapshot(parser, input());
        assert.deepEqual(snapshot(commonmarkLanguage.parser, input()), nodes, name);
        assert.deepEqual(snapshot(stock, input()), nodes, name);
        const original = stored ? {lines: source.map(units)} : {raw: units(source)};
        const tree = parser.parse(input());
        const joined = units(stored ? source.join('\n') : source);
        const windows = [[0, joined.length]];
        const surrogate = joined.findIndex(unit => 0xd800 <= unit && unit <= 0xdfff);
        if (surrogate >= 0) windows.push([surrogate, surrogate + 1]);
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
        const doc = Text.of(stored ? source : source.split('\n'));
        const state = EditorState.create({doc, extensions: markdown()});
        const bare = EditorState.create({doc, extensions: commonmarkLanguage});
        const lineQueries = fn => Array.from({length: doc.lines}, (_, n) => fn(doc.line(n + 1)));
        const foldsFor = editor => lineQueries(({from, to}) => {
            const fold = foldable(editor, from, to);
            return fold ? [fold.from, fold.to] : null;
        });
        const folds = foldsFor(state);
        const bareFolds = foldsFor(bare);
        const indents = lineQueries(({from}) => getIndentation(state, from));
        const bareIndents = lineQueries(({from}) => getIndentation(bare, from));
        const comments = bare.languageDataAt('commentTokens', doc.length, -1);
        const at = surrogate >= 0 ? surrogate + 1 : Math.floor(doc.length / 2);
        const selections = [EditorSelection.single(at), EditorSelection.single(doc.length)];
        if (at > 0 && at < doc.length) {
            selections.push(EditorSelection.create([EditorSelection.cursor(0), EditorSelection.range(at + 1, at)], 1));
        }
        const parents = selections.map(selection => {
            let editor = EditorState.create({doc, selection,
                extensions: [commonmarkLanguage, EditorState.allowMultipleSelections.of(true)]});
            const steps = [];
            for (let i = 0; i < 6; i++) {
                let tr = null;
                const handled = selectParentSyntax({state: editor, dispatch(value) { tr = value; }});
                assert.equal(handled, tr !== null);
                if (!tr) { steps.push(null); break; }
                assert(tr.changes.empty);
                steps.push({selection: tr.newSelection.toJSON(), directions: tr.newSelection.ranges.map(r => r.undirectional),
                    event: tr.annotation(Transaction.userEvent), scroll: tr.scrollIntoView});
                editor = tr.state;
            }
            return {selection: selection.toJSON(), steps};
        });
        console.log(JSON.stringify({name, ...original, nodes, highlights, folds, bareFolds, indents, bareIndents, comments, parents}));
    }

    capture('empty raw', '');
    capture('empty stored line', ['']);
    capture('UTF-16 units in ATX, Setext and thematic break',
        '# 😀 *\ud800* #\n\n**é\udc00** and `😀`\n===\n\n---\n');
    capture('remaining ATX heading levels', ' ## h\n### h ###\n#### h\n##### h\n###### h');
    capture('Setext level two with a continuation', 'first\n猫 *line*\n---  \n');
    capture('lone high is text at a delimiter edge', 'a*\ud800*b');
    capture('lone low is text at a delimiter edge', 'a*\udc00*b');
    capture('U+FFFD is a symbol, not a surrogate', 'a*\ufffd*b');
    capture('supplementary symbol is two units', 'a*😀*b');
    capture('real private use and projected units coexist', '\ue000 *\ud800* \ue000 *😀* \udc00');
    capture('inline code, escapes, entities and hard breaks', '`\ud800\udc00` \\* &copy;  \nnext\\\n\ud800 *é*');
    capture('raw CRLF retains CR in line and EOF coordinates', '# one\ud800\r\n\r\n## *two*\r\n');
    capture('raw CRLF does not form a two-space hard break', 'one  \r\ntwo');
    capture('stored LF forms a two-space hard break', ['one  ', 'two']);
    capture('raw lone CR does not start a heading', 'one\r# two\n# three');
    capture('raw LF can start a heading', 'one\n# two');
    capture('same units, literal LF does not start a heading', ['one\n# two']);
    capture('stored logical breaks, including a final empty line', ['one  ', '## \ud800*é*', '', 'text', '']);
    capture('stored CR before a break, and literal CRLF inside a line', ['# a\r', 'b\r\n### c', '---', '']);
    capture('literal LF is visible to the inline scanner', ['a\\\nb', 'c']);
    capture('blank stored lines with LF content', ['\n', '', '# a', '']);
    capture('closed raw fence with exact CRLF ranges', '```l\ud800\r\n😀\r\n\r\n```\r\n');
    capture('closed stored fence with content CR and LF', ['~~~txt', 'é\r\n\ud800', '😀', '~~~', '']);
    capture('unclosed raw fence through EOF', '```\n\udc00\n');
    capture('empty line in fence', '```\n\n```');
    capture('indented code preserves CRLF and EOF', '    😀\r\n    \ud800\r\n\n    end\n');
    capture('indented code with tabs and blank lines', '\tlet x\n  \n    \n\tend');
    capture('quoted indented code keeps markers outside code text', ['>     a\udc00', '>  ', '> \t😀', '>     b']);
    capture('indented code nested in a list', ['- alpha', '', '      😀', '      \ud800', '', '- end']);
    capture('stored break and literal CRLF inside indented code', ['    a\r\nb', '    \udc00', '']);
    capture('indented code does not interrupt a paragraph', 'first\n    text');

    capture('bullets with indentation, nested items and Unicode', ' - 😀\n   - \ud800\n - end');
    capture('ordered list with continuation', '1. a\n   more\n2. *b*');
    capture('the quote marker stays separate on each stored line', ['> alpha', '> *b\udc00*']);
    capture('one space is consumed after the quote marker', '> - x');
    capture('extra indent stays in the first quoted list item', '>   - x');
    capture('raw CR before a quoted list', '>\r- x');
    capture('literal LF before a quoted list', ['>\n- x']);
    capture('the first space, not the raw CR, is consumed', '> \r- x');
    capture('a tab is not consumed when the quote opens', '>\t- x');
    capture('two quote markers before a literal LF', ['>>\n- x']);
    capture('link and image spans with exact titles and surrogates', 'before [😀](https://example.test "\ud800") ![é](img\udc00 "cap") after');
    capture('nested markup in a link label', '[a *b*](<path>)');
    capture('reference with a stored break in the definition', ['[ref][link]', '', '[link]: https://example.test', '  "title"']);
    capture('autolinks, emoji and a lone surrogate', '\ud800 <https://example.test/> <a@example.test> 😀');
    capture('link with a backslash escape', '[a\\]b](x\\))');
    capture('HTML comment and processing instruction', ['<!-- 😀', ' \ud800 -->', '', '<?x', ' ?>']);
    capture('inline HTML beside emphasis and entities', 'a <i data-x="\udc00">*b*</i> &copy;');
    capture('raw HTML script uses original CRLF offsets', '<script>\r\n// \ud800\r\n</script>\r\n');
    capture('quoted HTML block with stored breaks', ['> <div>', '> 😀\r\n\ud800', '> </div>', '>']);
    capture('unterminated HTML comment through EOF', '<!--x\n\udc00\n');
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
