// node markdown_stock_html_utf16.mjs <offline archive root> > markdown_stock_html_utf16.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'markdown-stock-html.'));
const emit = row => console.log(JSON.stringify(row));
const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
try {
    const {pins, installed, load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {markdown, commonmarkLanguage} = await load('@codemirror/lang-markdown');
    const {htmlLanguage} = await load('@codemirror/lang-html');
    const {DocInput, IndentContext, foldable, getIndentation, syntaxTree} = await load('@codemirror/language');
    const {highlightTree, tags} = await load('@lezer/highlight');
    const tagNames = new Map(Object.entries(tags).map(([name, tag]) => [tag, name]));
    const {EditorState, Text, Transaction} = await load('@codemirror/state');
    const {selectParentSyntax, cursorSyntaxLeft, cursorSyntaxRight, selectSyntaxLeft, selectSyntaxRight} = await load('@codemirror/commands');
    const {Direction} = await load('@codemirror/view');
    const {IterMode, NodeProp} = await load('@lezer/common');
    const stock = markdown().language.parser;
    emit({packages: [...installed.keys()].sort().map(name => {
        const {version, integrity} = pins.get(name);
        return {name, version, integrity};
    })});

    function capture(name, lines, services = true) {
        const doc = Text.of(lines);
        const input = new DocInput(doc);
        const tree = stock.parse(input);
        const bare = commonmarkLanguage.parser.parse(input);
        assert.equal(tree.length, input.length);
        const outer = [], overlays = [], byTree = new Map();
        let depth = 0;
        tree.iterate({mode: IterMode.IgnoreMounts, enter(host) {
            outer.push([depth++, host.name, host.from, host.to]);
            const mount = host.tree?.prop(NodeProp.mounted);
            if (!mount) return;
            assert.ok(mount.overlay?.length);
            const ranges = mount.overlay.map(({from, to}) => [host.from + from, host.from + to]);
            const origin = ranges[0][0], nodes = [];
            let inner = 0;
            // Inspect HTML itself, not the nested JS/CSS trees of stock markdown().
            mount.tree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
                nodes.push([inner++, node.type.id, node.name, origin + node.from, origin + node.to]);
            }, leave() { inner--; }});
            byTree.set(mount.tree, overlays.length);
            overlays.push({host: [host.name, host.from, host.to], ranges, nodes});
        }, leave() { depth--; }});
        const bareNodes = [];
        bare.iterate({enter(node) {
            assert.equal(node.tree?.prop(NodeProp.mounted), undefined);
            bareNodes.push([depth++, node.name, node.from, node.to]);
        }, leave() { depth--; }});
        assert.deepEqual(bareNodes, outer, name);

        // Query every original unit boundary, including between surrogate units.
        // Start from the root each time, not Tree.resolveInner's cached cursor.
        const owners = Array.from({length: input.length + 1}, (_, at) => [-1, 1].map(side => {
            for (let node = tree.topNode.resolveInner(at, side); node; node = node.parent) {
                if (byTree.has(node.tree)) return byTree.get(node.tree);
            }
            return null;
        }));
        let queries;
        if (services) {
            const state = EditorState.create({doc, extensions: [
                markdown(), commonmarkLanguage.data.of({probe: 'markdown'}), htmlLanguage.data.of({probe: 'html'}),
            ]});
            const metadata = Array.from({length: doc.length + 1}, (_, at) => [-1, 1].map(side => ({
                active: htmlLanguage.isActiveAt(state, at, side),
                values: state.languageDataAt('probe', at, side),
            })));
            const regions = htmlLanguage.findRegions(state).map(({from, to}) => [from, to]);
            const folds = Array.from({length: doc.lines}, (_, n) => {
                const {from, to} = doc.line(n + 1);
                const fold = foldable(state, from, to);
                return fold ? [fold.from, fold.to] : null;
            });
            const windows = [[0, doc.length]];
            const surrogate = units(doc.toString()).findIndex(unit => unit >= 0xd800 && unit <= 0xdfff);
            if (surrogate >= 0) windows.push([surrogate, surrogate + 1]);
            const gap = overlays.find(overlay => overlay.ranges.length > 1)?.ranges[0][1];
            if (gap != null) windows.push([gap - 1, gap + 2]);
            const highlights = windows.map(([from, to]) => {
                const spans = [];
                highlightTree(syntaxTree(state), {style: list => list.map(tag => {
                    assert(tagNames.has(tag));
                    return tagNames.get(tag);
                }).join(' ') || null}, (start, end, paint) => {
                    const prev = spans.at(-1);
                    if (prev?.[1] === start && prev[2] === paint) prev[1] = end;
                    else spans.push([start, end, paint]);
                }, from, to);
                return [[from, to], spans];
            });
            const bundle = markdown();
            const competing = [[commonmarkLanguage, bundle], [bundle, commonmarkLanguage]].map(extensions => {
                const candidate = EditorState.create({doc, extensions});
                return htmlLanguage.findRegions(candidate).map(({from, to}) => [from, to]);
            });
            const indentation = Array.from({length: doc.length + 1}, (_, at) => [
                getIndentation(state, at),
                getIndentation(new IndentContext(state, {simulateBreak: at, simulateDoubleBreak: true}), at),
            ]);
            const offsets = [...new Set([0, doc.length, surrogate + 1,
                ...regions.flatMap(([start, end]) => [start, Math.floor((start + end) / 2), end])])];
            const probes = offsets.map(anchor => [anchor, anchor]);
            if (surrogate >= 0) probes.push([surrogate + 2, surrogate + 1]);
            if (gap != null) probes.push([gap + 1, gap - 1]);
            const parents = probes.map(([anchor, head]) => {
                let editor = EditorState.create({doc, selection: {anchor, head}, extensions: markdown()});
                const steps = [];
                for (let i = 0; i < 6; i++) {
                    let tr;
                    if (!selectParentSyntax({state: editor, dispatch(value) { tr = value; }})) {
                        steps.push(null);
                        break;
                    }
                    assert(tr.changes.empty);
                    steps.push({range: [tr.newSelection.main.anchor, tr.newSelection.main.head],
                        undirectional: tr.newSelection.main.undirectional,
                        event: tr.annotation(Transaction.userEvent), scroll: tr.scrollIntoView});
                    editor = tr.state;
                }
                return {selection: [anchor, head], steps};
            });
            const motion = probes.map(([anchor, head]) => {
                const steps = [cursorSyntaxLeft, cursorSyntaxRight, selectSyntaxLeft, selectSyntaxRight].map(run => {
                    const state = EditorState.create({doc, selection: {anchor, head}, extensions: markdown()});
                    let tr;
                    if (!run({state, textDirectionAt: () => Direction.LTR, dispatch(value) { tr = value; }})) return null;
                    assert(tr.changes.empty);
                    const next = tr.newSelection.main;
                    return {range: [next.anchor, next.head], assoc: next.assoc,
                        event: tr.annotation(Transaction.userEvent), scroll: tr.scrollIntoView};
                });
                return {selection: [anchor, head], steps};
            });
            queries = {metadata, regions, folds, highlights, competing, indentation, parents, motion};
        }
        emit({name, lines: lines.map(units), outer, overlays, owners, queries});
    }

    capture('block with noMatch closing tag and exact units', [
        '😀 before', '', '<div title="\uD800😀\uDC00">', '<p>é &amp;\r', '</aside>', '</div>', '', '# after',
    ]);
    capture('inline tags use separate overlays beside Markdown', [
        '😀 *a <i data-x="\uDC00" data-y=😀>text</i>*<b>\uD800</b> &copy;',
    ]);
    capture('quoted block keeps markers out of multiline attribute and text', [
        '> <div title="\uD83D\r', '> \uDE00\r\n\uD800">', '> <b>😀</b>', '>', '> </div>', '', 'tail',
    ]);
    capture('nested quote trailing markers have no HTML ownership', [
        '> > <section>', '> > \uDC00', '> >',
    ]);
    capture('tag-only underscore opener includes following Markdown blocks', [
        '<My_Tag>', '# heading', '*literal* \uD800', '</My_Tag>', '', '# after',
    ]);
    capture('quoted tag-only opener includes a blank quote line', [
        '> <My_Tag data_key="😀">', '>', '> *literal*', '> </My_Tag>', '', 'tail',
    ]);
    capture('tag-only opener in a list ends when its prefix stops', [
        '- </My_Tag>', '  - literal', 'outside', '', 'tail',
    ]);
    capture('tag-only syntax does not interrupt a paragraph', [
        'text', '<My_tag>', '*still Markdown*', '', '    <My_tag>',
    ]);
    capture('self-closing custom tags are inline, but div still opens a block', [
        '<widget data-x="😀"/>', '# heading', '*emphasis*', '',
        '<div/>', '# literal', '', 'tail',
    ]);
    capture('quotes and lists keep self-closing custom tags inline', [
        '> <widget unique/>', '> # heading', '', '- <widget data-x="\uDC00"/>', '  - item',
    ]);
    capture('raw text block takes precedence over the self-closing shape', [
        '<script type="application/x-text" />', '# literal', '</script>', 'tail',
    ], false);
    capture('unfinished element at document end', ['<div>', '  <p>😀\uD800']);
    capture('unfinished quoted element with an excluded final marker', ['> <div>', '>   \uDC00', '>']);
    capture('quoted block comment and unmounted inline comment', [
        '> <!-- 😀', '> \uD800\r', '> \uDC00 -->', '>', '> prose <!-- inline -->',
    ]);
    capture('script and style outer HTML only', [
        '<script>', '/* 😀\uD800 */', '</script>', '',
        '<style>', '/* \uDC00 */', '</style>',
    ], false);
    capture('instructions and code do not select HTML', [
        '<?probe', '?>', '', '    <i>é</i>', '', '```html', '<div>x</div>', '```', '',
        'a <?inline?> <https://example.test/> `<!-- code -->`',
    ]);
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
