// TMPDIR=<scratch> node markdown_unit_cpp.mjs <offline-archive-root> > markdown_unit_cpp.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'markdown-unit-cpp.'));
const units = text => Array.from({length: text.length}, (_, at) => text.charCodeAt(at));
const bounds = ({from, to}) => [from, to];
const emit = row => console.log(JSON.stringify(row));

try {
    const {pins, installed, load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {EditorState, Text} = await load('@codemirror/state');
    const {bracketMatching, defineLanguageFacet, ensureSyntaxTree, foldable, foldNodeProp,
        getIndentation, indentNodeProp, languageDataProp, matchBrackets, syntaxTree} =
        await load('@codemirror/language');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {cppLanguage: stock} = await load('@codemirror/lang-cpp');
    const {parser: bare} = await load('@lezer/cpp');
    const {IterMode, NodeProp} = await load('@lezer/common');
    const {highlightTree, styleTags, tags} = await load('@lezer/highlight');
    assert.equal(pins.get('@codemirror/lang-cpp').version, '6.0.3');
    assert.equal(pins.get('@lezer/cpp').version, '1.1.6');
    emit({packages: [...installed.keys()].sort().map(name => {
        const {version, integrity, commit} = pins.get(name);
        return {name, version, integrity, commit};
    })});

    const facet = defineLanguageFacet({probe: 'named'});
    const named = stock.configure({props: [languageDataProp.add({Program: facet}),
        styleTags({BlockComment: tags.labelName}),
        foldNodeProp.add({BlockComment: node => ({from: node.from + 3, to: node.to - 2})}),
        indentNodeProp.add({CompoundStatement: () => 6})]});
    const strict = named.configure({strict: true});
    const stockData = stock.data.of({probe: 'stock'});
    const nodeRows = (tree, origin) => {
        let depth = 0;
        const rows = [];
        tree.iterate({enter({type, from, to}) {
            rows.push([depth++, type.id, type.name, origin + from, origin + to]);
        }, leave() { depth--; }});
        return rows;
    };
    function parseRanges(parser, source, ranges) {
        try {
            return nodeRows(parser.parse(source, [], ranges.map(([from, to]) => ({from, to}))), ranges[0][0]);
        } catch (error) {
            assert(error instanceof SyntaxError);
            return {error: +/^No parse at (\d+)$/.exec(error.message)[1]};
        }
    }
    for (const [name, parts] of [
        ['same isolated delimiter, different isolated unit is not a closer',
            ['auto s = u8R"\ud800(A😀', ')\udc00" fake', ')\ud800"', '; int n;']],
        ['pair delimiter, raw opener and closer across seams',
            ['auto s = L', 'R"\ud83d', '\ude00(\ud800\r', '\udc00)\ud83d', '\ude00"', ';']],
        ['unterminated raw string consumes to selected EOF', ['auto s = R"x(\ud800', '😀\udc00']],
        ['empty raw content at selected EOF', ['auto s = ', 'R"x(']],
        ['nested template fallback ends before the gap', ['std::vector<std::vector<int>', '> value;']],
        ['single capital before a gap is not a macro', ['A', '\nint n;']],
        ['macro spans a gap and ends at the advanced cursor', ['A', '_9', '\nint n;']],
        ['local comment tokens cross and end at seams', ['/*a😀\ud800', '\nrest', '*', '/', ' int n;']],
        ['specializers see only exact selected units', ['sta', 'tic i', 'nt n;']],
        ['strict error at an isolated unit in a later range', ['int n; ', 'int \udc00;']],
        ['strict error at selected EOF', ['int n;', 'int x =']],
    ]) {
        let source = '😀\ud800#';
        const ranges = parts.map(part => {
            const from = source.length;
            source += part + '\ud800\n😀/* >A';
            return [from, from + part.length];
        });
        const raw = {units: units(source), ranges};
        for (const [mode, parser] of [['strict', strict.parser], ['permissive', named.parser]]) {
            const terms = parseRanges(parser, source, ranges);
            assert.deepEqual(terms, parseRanges(bare.configure({strict: mode === 'strict'}), source, ranges));
            raw[mode] = terms;
        }
        emit({name, raw});
    }

    const language = markdown({codeLanguages: word => word === 'cpp' ? strict : null,
        defaultCodeLanguage: stock}).language;
    const permissive = markdown({codeLanguages: word => word === 'cpp' ? named : null,
        defaultCodeLanguage: stock}).language;
    // A strict Lezer inner error throws from the outer parser. Replay the
    // expected omission by disabling only that mount in the reference editor.
    const omit = markdown({codeLanguages: word => word === 'c' ? stock : null}).language;
    const tagNames = new Map(Object.entries(tags).filter(([, tag]) => typeof tag === 'object')
        .flatMap(([name, tag]) => [[tag, name], [tags.definition(tag), `${name}.definition`],
            [tags.standard(tag), `${name}.standard`], [tags.function(tag), `${name}.function`],
            [tags.special(tag), `${name}.special`]]));
    tagNames.set(tags.function(tags.definition(tags.variableName)), 'variableName.definition.function');
    const editor = (doc, language) => EditorState.create({doc,
        extensions: [language, stockData, bracketMatching(), EditorState.lineSeparator.of('~~')]});
    function complete(state) {
        const tree = ensureSyntaxTree(state, state.doc.length, 1000);
        assert.equal(tree?.length, state.doc.length);
        if (tree !== syntaxTree(state)) state = state.update({}).state;
        assert.equal(tree, syntaxTree(state));
        return state;
    }
    function capture(state) {
        state = complete(state);
        const doc = state.doc, tree = syntaxTree(state), overlays = [], highlights = [];
        tree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
            const mount = node.tree?.prop(NodeProp.mounted);
            if (!mount) return;
            const ranges = mount.overlay.map(({from, to}) => [node.from + from, node.from + to]);
            assert.deepEqual(ranges, node.node.getChildren('CodeText').map(bounds));
            overlays.push({kind: node.name, host: bounds(node), ranges,
                nodes: nodeRows(mount.tree, ranges[0][0]), named: mount.tree.type.prop(languageDataProp) === facet});
        }});
        highlightTree(tree, {style: values => values.map(tag => {
            assert(tagNames.has(tag), `missing tag: ${tag}`);
            return tagNames.get(tag);
        }).join(' ') || null}, (from, to, style) => {
            if (highlights.at(-1)?.[1] === from && highlights.at(-1)[2] === style) highlights.at(-1)[1] = to;
            else highlights.push([from, to, style]);
        });
        const active = Array.from({length: doc.length + 1}, (_, at) => [-1, 1].map(side => {
            const [probe] = state.languageDataAt('probe', at, side);
            assert.equal(stock.isActiveAt(state, at, side), probe === 'stock');
            const [comment] = state.languageDataAt('commentTokens', at, side);
            assert.equal(comment?.line, probe === 'stock' ? '//' : undefined);
            assert.deepEqual(state.languageDataAt('autocomplete', at, side), []);
            return ({named: 'N', stock: 'S'})[probe] ?? '-';
        }).join('')).join('');
        const folds = Array.from({length: doc.lines}, (_, i) => {
            const {from, to} = doc.line(i + 1);
            const fold = foldable(state, from, to);
            return fold ? bounds(fold) : null;
        });
        const probes = [];
        const source = doc.toString();
        for (const needle of ['void run() {', 'int main() {']) {
            const from = source.indexOf(needle);
            if (from < 0) continue;
            const at = from + needle.length - 1;
            if (!overlays.some(({ranges}) => ranges.some(([from, to]) => from <= at && at < to))) continue;
            const hit = matchBrackets(state, at, 1);
            assert(hit?.matched);
            const indentAt = doc.lineAt(at + 2).from;
            probes.push({at, bracket: [bounds(hit.start), bounds(hit.end), hit.matched],
                indentAt, indent: getIndentation(state, indentAt)});
        }
        return {lines: doc.toJSON().map(units), overlays, highlights, active, folds, probes,
            regions: stock.findRegions(state).map(bounds)};
    }

    const doc = Text.of([
        'Intro 😀\ud800', '', '> ```cpp\uFEFFopts', '> void run() {',
        '>   auto s = u8R"\ud800(😀\r', '> \udc00 )\udc00" not closed', '>   )\ud800";',
        '>   /* 😀\ud800', '>   \udc00end */', '>   return;', '> }', '> ```', '',
        '- ```c', '  int main() {', '    auto s = R"x(😀', '  \ud800)x";', '    return 0;', '  }', '  ```',
    ]);
    let state = complete(editor(doc, language));
    const before = capture(state);
    assert.deepEqual(before.overlays.map(m => m.ranges.length), [8, 5]);
    assert.deepEqual(before.overlays.map(m => m.named), [true, false]);
    assert.equal(before.probes[0].indent, 6);
    emit({name: 'initial', ...before});
    const edit = (from, to, insert) => {
        state = complete(state.update({changes: {from, to, insert: Text.of(insert.split('\n'))}}).state);
        return [from, to, units(insert)];
    };
    const shift = edit(0, 0, 'Lead 😀\n\n');
    emit({name: 'shifted', edit: shift, ...capture(state)});
    const rawAt = state.doc.toString().indexOf('😀\r') + 1;
    const changed = edit(rawAt, rawAt + 1, '\ude01😀');
    emit({name: 'raw string edit', edit: changed, ...capture(state)});
    const at = state.doc.toString().indexOf('return;');
    const broken = state.doc.replace(at, at, Text.of(['\ud800 ']));
    assert.throws(() => language.parser.parse(broken.toString()), {
        name: 'SyntaxError', message: `No parse at ${at}`,
    });
    const omitted = capture(editor(broken, omit));
    assert.equal(omitted.overlays.length, 1);
    emit({name: 'strict omission', edit: [at, at, units('\ud800 ')], ...omitted});
    emit({name: 'permissive recovery', ...capture(editor(broken, permissive))});
    emit({name: 'strict repair', edit: [at, at + 2, []], ...capture(state)});
    emit({name: 'indented default', ...capture(editor(Text.of(['    int main() {}']), language))});
    assert.deepEqual(capture(editor(doc, language)), before);
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
