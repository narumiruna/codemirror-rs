// node markdown_unit_xml.mjs <offline-archive-root> > markdown_unit_xml.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'markdown-unit-xml-'));
try {
    const {pins, installed, load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {parser} = await load('@lezer/xml');
    const {xmlLanguage: xml} = await load('@codemirror/lang-xml');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {EditorState, Text} = await load('@codemirror/state');
    const {defineLanguageFacet, ensureSyntaxTree, foldable, languageDataProp, matchBrackets,
        syntaxTree} = await load('@codemirror/language');
    const {IterMode, NodeProp} = await load('@lezer/common');
    const {highlightTree, styleTags, tags} = await load('@lezer/highlight');
    const emit = row => console.log(JSON.stringify(row));
    emit({packages: [...installed.keys()].sort().map(key => {
        const {name, version, integrity, commit} = pins.get(key);
        return {name, version, integrity, commit};
    })});

    const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
    const bounds = ({from, to}) => [from, to];
    const toRanges = ranges => ranges.map(([from, to]) => ({from, to}));
    function rows(tree, origin) {
        const result = [];
        let depth = 0;
        tree.iterate({enter({type, from, to}) { result.push([depth++, type.id, type.name, from + origin, to + origin]); },
            leave() { depth--; }});
        return result;
    }
    function run(parser, source, ranges) {
        try {
            return {rows: rows(parser.parse(source, [], toRanges(ranges)), ranges[0][0])};
        } catch (error) {
            if (!(error instanceof SyntaxError)) throw error;
            const match = /^No parse at (\d+)$/.exec(error.message);
            assert(match, error.message);
            return {offset: Number(match[1])};
        }
    }
    const rawStrict = parser.configure({strict: true});
    const strict = xml.configure({strict: true});
    // Artificial seams exercise the stock XML scanners at positions Markdown
    // cannot split, such as between two code units in one tag or delimiter.
    for (const [name, parts] of [
        ['tag context and all external bodies', ['<', '😀', ' a="😀\r\n', 'x"><?p hi', '?', '><!-- hi', '-', '-><![CDATA[hi', ']', ']></', '\ud83d', '\ude00>']],
        ['zero-width ancestor close across two gaps', ['<a><b>', '<', '/', 'a>']],
        ['lone surrogate ancestor context', ['<\ud800><\udc00>', '<', '/', '\ud800>']],
        ['lone surrogates are not replacement characters', ['<\ud800>', '</', '�>']],
        ['strict error on a selected unit after a gap', ['<r a=', '\udc00', '/>']],
        ['strict error at absolute EOF', ['<r>', '<!--\ud800']],
    ]) {
        let source = 'outside 😀 ';
        const ranges = [];
        for (const part of parts) {
            const from = source.length;
            source += part;
            ranges.push([from, source.length]);
            source += '⛔</wrong>\udc00';
        }
        const permissive = run(parser, source, ranges), checked = run(rawStrict, source, ranges);
        assert.deepEqual(run(xml.parser, source, ranges), permissive);
        assert.deepEqual(run(strict.parser, source, ranges), checked);
        emit({kind: 'range', name, source: units(source), ranges, permissive, strict: checked});
    }

    const facet = defineLanguageFacet({probe: 'styled'});
    const styled = xml.configure({props: [languageDataProp.add({Document: facet}),
        styleTags({'OpenTag/TagName': tags.labelName})]});
    const options = {codeLanguages: word => word === 'xml' ? strict : word === 'styled' ? styled : null,
        defaultCodeLanguage: xml};
    const extension = markdown(options);
    const editor = (doc, language = extension) => EditorState.create({doc, extensions: [language,
        EditorState.lineSeparator.of('||'), xml.data.of({probe: 'stock'})]});
    function complete(state) {
        const tree = ensureSyntaxTree(state, state.doc.length, 1000);
        assert.equal(tree?.length, state.doc.length);
        if (tree !== syntaxTree(state)) state = state.update({}).state;
        assert.equal(tree, syntaxTree(state));
        return state;
    }
    const tagNames = new Map(Object.entries(tags).filter(([, tag]) => typeof tag === 'object')
        .flatMap(([name, tag]) => [[tag, name], [tags.special(tag), `${name}.special`]]));
    function capture(state) {
        const doc = state.doc, tree = syntaxTree(state), source = doc.toString();
        const lines = Array.from({length: doc.lines}, (_, i) => units(doc.line(i + 1).text));
        const overlays = [], highlights = [], brackets = [];
        tree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
            const mount = node.tree?.prop(NodeProp.mounted);
            if (!mount) return;
            const ranges = mount.overlay.map(({from, to}) => [node.from + from, node.from + to]);
            assert.deepEqual(ranges, node.node.getChildren('CodeText').map(bounds));
            const nodes = rows(mount.tree, ranges[0][0]);
            overlays.push({host: bounds(node), ranges, nodes});
            for (const [, term, , from, to] of nodes) {
                // Probe punctuation and the separate TagName bracket handles.
                if (term !== 13 && term !== 19 && term !== 14) continue;
                for (const [at, side] of [[from, 1], [to, -1]]) {
                    const hit = matchBrackets(state, at, side);
                    brackets.push([at, side, hit && [bounds(hit.start), hit.end ? bounds(hit.end) : null, hit.matched]]);
                }
            }
        }});
        highlightTree(tree, {style: values => values.map(tag => {
            assert(tagNames.has(tag));
            return tagNames.get(tag);
        }).join(' ') || null}, (from, to, style) => {
            if (highlights.at(-1)?.[1] === from && highlights.at(-1)[2] === style) highlights.at(-1)[1] = to;
            else highlights.push([from, to, style]);
        });
        const regions = xml.findRegions(state).map(bounds);
        const active = Array.from({length: doc.length + 1}, (_, at) => [-1, 1].map(side => {
            const metadata = state.languageDataAt('probe', at, side);
            assert(metadata.length <= 1);
            assert.equal(xml.isActiveAt(state, at, side), metadata[0] === 'stock');
            return ({styled: 'C', stock: 'X'})[metadata[0]] ?? '-';
        }).join('')).join('');
        const folds = lines.map((_, i) => {
            const {from, to} = doc.line(i + 1);
            const fold = foldable(state, from, to);
            return fold ? bounds(fold) : null;
        });
        assert.equal(source.length, doc.length);
        return {lines, overlays, highlights, regions, active, folds, brackets};
    }
    const doc = Text.of([
        '# 😀', '', '> ```xml extra', '> <😀 a="A\r😀', '> B名">', '> <?p\r A', '> B?>',
        '> <![CDATA[hi\udc00\ninside', '> tail]]>', '> <!--hello\ud800', '> tail-->', '> </😀>', '> ```', '',
        '- ```styled', '  <名>', '  <x/>', '  </名>', '  ```', '', '```other', '<z/>', '```',
    ]);
    let state = complete(editor(doc));
    const initial = capture(state);
    assert.deepEqual(initial.overlays.slice(0, 2).map(({ranges}) => ranges.length), [9, 3]);
    assert(initial.folds[4] && initial.folds[15]);
    const quoteRanges = initial.overlays[0].ranges;
    const inFirst = ([from, to]) => from >= quoteRanges[0][0] && to <= quoteRanges[0][1];
    const inLast = ([from, to]) => from >= quoteRanges.at(-1)[0] && to <= quoteRanges.at(-1)[1];
    assert(initial.brackets.some(([, , hit]) => hit?.[2] && inFirst(hit[0]) && inLast(hit[1])));
    emit({kind: 'state', name: 'initial', ...initial});

    const shift = '# Shift 😀\n\n';
    state = complete(state.update({changes: {from: 0, insert: Text.of(shift.split('\n'))}}).state);
    emit({kind: 'state', name: 'shift', edit: [0, 0, units(shift)], ...capture(state)});
    const at = state.doc.toString().indexOf('<?p');
    const invalid = '<r a=\udc00/>';
    const broken = state.doc.replace(at, at, Text.of([invalid]));
    const source = broken.toString();
    const old = capture(state).overlays[0].ranges;
    const ranges = old.map(([from, to]) => [from <= at ? from : from + invalid.length,
        to <= at ? to : to + invalid.length]);
    assert.equal(run(rawStrict, source, ranges).offset, at + 5);
    assert.throws(() => complete(editor(broken)), {name: 'SyntaxError', message: `No parse at ${at + 5}`});
    // A strict inner failure throws upstream. Capture the native host policy
    // by disabling only that one mount, not by using the default instead.
    const omit = markdown({codeLanguages: word => word === 'styled' ? styled : word === 'other' ? xml : null});
    emit({kind: 'state', name: 'strict omission', edit: [at, at, units(invalid)],
        failedRanges: ranges, error: at + 5, ...capture(complete(editor(broken, omit)))});
    emit({kind: 'state', name: 'strict repair', edit: [at, at + invalid.length, []], ...capture(state)});
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
