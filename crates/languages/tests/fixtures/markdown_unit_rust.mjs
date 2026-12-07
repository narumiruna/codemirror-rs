// TMPDIR=<scratch> node markdown_unit_rust.mjs <offline-archive-root> > markdown_unit_rust.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'markdown-unit-rust.'));
const units = text => Array.from({length: text.length}, (_, at) => text.charCodeAt(at));
const bounds = ({from, to}) => [from, to];
const emit = row => console.log(JSON.stringify(row));

function nodeRows(tree, origin) {
    let depth = 0;
    const rows = [];
    tree.iterate({enter({type, from, to}) {
        rows.push([depth++, type.id, type.name, origin + from, origin + to]);
    }, leave() { depth--; }});
    return rows;
}

try {
    const {pins, installed, load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {EditorState, Text} = await load('@codemirror/state');
    const {bracketMatching, defineLanguageFacet, ensureSyntaxTree, foldable, getIndentation,
        languageDataProp, matchBrackets, syntaxTree} = await load('@codemirror/language');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {rustLanguage: stock} = await load('@codemirror/lang-rust');
    const {parser: raw} = await load('@lezer/rust');
    const {IterMode, NodeProp} = await load('@lezer/common');
    const {highlightTree, styleTags, tags} = await load('@lezer/highlight');
    emit({packages: [...installed.keys()].sort().map(name => {
        const {version, integrity, commit} = pins.get(name);
        return {name, version, integrity, commit};
    })});

    const strict = raw.configure({strict: true});
    const strictLanguage = stock.parser.configure({strict: true});
    function parseRanges(parser, source, pairs) {
        try {
            return nodeRows(parser.parse(source, [], pairs.map(([from, to]) => ({from, to}))), pairs[0][0]);
        } catch (error) {
            assert(error instanceof SyntaxError);
            return {error: +/^No parse at (\d+)$/.exec(error.message)[1]};
        }
    }
    for (const [name, parts, valid] of [
        ['contextual && and closure delimiters', ['fn f(){ let z = ', '|', 'x', '|', 'x; if l &', '&', ' r { let m = &', '&', 'y; } }'], true],
        ['type delimiters and <=', ['fn f', '<', 'T', '>', '(t: T) { if 0 <', '= 2 {} }'], true],
        ['raw string prefix, pair and suffix across gaps', ['fn f(){ let n = br', '##"\ud83d', '\ude00\ud800"', '#', '#', '; }'], true],
        ['float exponent, suffix and member lookahead', ['fn f(){ let n=1.', '25e', '-2f', '6', '4', '; let m = 2.', 'max(3); }'], true],
        ['keyword specialization across gaps', ['f', 'n f(){ l', 'et test = tr', 'ue; }'], true],
        ['DFA nested comments and line comments', ['/', '* 😀\n', '/* inner *', '/ *', '/fn f(){} /', '/ 😀', '\n'], true],
        ['DFA string with a split pair', ['fn f(){', '\nlet s = "\ud83d', '\ude00\\n', '😀";', '\n}'], true],
        ['missing generic closer at range start', ['/*😀*/ struct S<\'a, \'b ', '{field: &\'a str,}', '\nfn later() {}'], false],
        ['brace consumes across gap', ['struct S<\'a, \'b {', 'field: &\'a str,}', '\nfn later() {}'], false],
        ['strict error in later range', ['fn f(){ \n', 'let n = \ud800; }'], false],
        ['strict error at selected EOF', ['fn f(){ \n', 'let n ='], false],
    ]) {
        let source = '😀\ud800#';
        const ranges = parts.map(part => {
            const from = source.length;
            source += part + '\udc00;😀}\r\n<';
            return [from, from + part.length];
        });
        const result = parseRanges(strict, source, ranges);
        const permissive = parseRanges(raw, source, ranges);
        assert.equal(Array.isArray(result), valid, `${name}: ${JSON.stringify(result)}`);
        assert.deepEqual(parseRanges(strictLanguage, source, ranges), result, name);
        assert.deepEqual(parseRanges(stock.parser, source, ranges), permissive, name);
        let stages;
        if (name.startsWith('missing generic') || name.startsWith('brace consumes')) {
            const brace = source.indexOf('{');
            const origin = ranges[0][0];
            const selected = ranges.map(([from, to]) => ({from, to}));
            stages = [brace - 1, brace, source.indexOf('field') + 1, ranges.at(-1)[1]].map(at => {
                const job = stock.parser.startParse(source, [], selected);
                if (at < ranges.at(-1)[1]) job.stopAt(at);
                let tree;
                while (!(tree = job.advance())) {}
                return [at - origin, nodeRows(tree, origin)];
            });
        }
        emit({name, raw: {units: units(source), ranges, strict: result, permissive, stages}});
    }

    const facet = defineLanguageFacet({probe: 'named'});
    const named = stock.configure({props: [languageDataProp.add({SourceFile: facet}),
        styleTags({BlockComment: tags.labelName})]});
    const custom = named.configure({strict: true});
    const language = markdown({codeLanguages: word => word === 'rust' ? custom : null,
        defaultCodeLanguage: stock}).language;
    const stockData = stock.data.of({probe: 'stock'});
    const tagNames = new Map(Object.entries(tags).filter(([, tag]) => typeof tag === 'object')
        .flatMap(([name, tag]) => [[tag, name], [tags.definition(tag), `${name}.definition`],
            [tags.special(tag), `${name}.special`]]));
    tagNames.set(tags.function(tags.definition(tags.variableName)), 'variableName.definition.function');
    function capture(doc, language) {
        let state = EditorState.create({doc, extensions: [language, stockData, bracketMatching(),
            EditorState.lineSeparator.of('~~')]});
        const tree = ensureSyntaxTree(state, doc.length, 1000);
        assert.equal(tree?.length, doc.length);
        if (tree !== syntaxTree(state)) state = state.update({}).state;
        assert.equal(tree, syntaxTree(state));
        const overlays = [], highlights = [];
        tree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
            const mount = node.tree?.prop(NodeProp.mounted);
            if (!mount) return;
            const ranges = mount.overlay.map(({from, to}) => [node.from + from, node.from + to]);
            assert.deepEqual(ranges, node.node.getChildren('CodeText').map(bounds));
            overlays.push({kind: node.name, host: bounds(node), ranges,
                nodes: nodeRows(mount.tree, ranges[0][0]), named: mount.tree.type.prop(languageDataProp) === facet});
        }});
        highlightTree(tree, {style: values => values.map(tag => {
            assert(tagNames.has(tag), `unknown tag ${tag}`);
            return tagNames.get(tag);
        }).join(' ') || null}, (from, to, style) => {
            if (highlights.at(-1)?.[1] === from && highlights.at(-1)[2] === style) highlights.at(-1)[1] = to;
            else highlights.push([from, to, style]);
        });
        const active = Array.from({length: doc.length + 1}, (_, at) => [-1, 1].map(side => {
            const [probe] = state.languageDataAt('probe', at, side);
            assert.equal(stock.isActiveAt(state, at, side), probe === 'stock');
            assert.equal(state.languageDataAt('commentTokens', at, side)[0]?.line, probe === 'stock' ? '//' : undefined);
            assert.deepEqual(state.languageDataAt('closeBrackets', at, side)[0]?.stringPrefixes,
                probe === 'stock' ? ['b', 'r', 'br'] : undefined);
            assert.deepEqual(state.languageDataAt('autocomplete', at, side), []);
            return ({named: 'N', stock: 'S'})[probe] ?? '-';
        }).join('')).join('');
        const folds = Array.from({length: doc.lines}, (_, i) => {
            const {from, to} = doc.line(i + 1);
            const fold = foldable(state, from, to);
            return fold ? bounds(fold) : null;
        });
        const probes = [];
        const at = doc.toString().indexOf('fn main() {') + 'fn main() '.length;
        if (overlays.some(({ranges}) => ranges.some(([from, to]) => from <= at && at < to))) {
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
        'Intro 😀\ud800', '', '> ```rust\uFEFFopts', '> fn main() {', '>   let name = br##"😀\r',
        '> \udc00tail}"##;', '>   /* notes', '>     😀 */', '>   if left && right {',
        '>     let n = 1.5f32;', '>   }', '> }', '> ```', '', '```other', 'fn plain() {}', '```', '', '> ```other', "> struct S<'a, 'b {", ">   field: &'a str,", '> }', '> fn later() {}', '> ```',
    ]);
    const before = capture(doc, language);
    assert.equal(before.overlays.length, 3);
    assert(before.overlays[0].ranges.length > 4);
    emit({name: 'quoted strict and stock mounts', ...before});
    const at = doc.toString().indexOf('let n');
    const broken = doc.replace(at, at, Text.of(['\ud800 ']));
    assert.throws(() => language.parser.parse(broken.toString()), {
        name: 'SyntaxError', message: `No parse at ${at}`,
    });
    const editor = EditorState.create({doc, extensions: [language, stockData,
        EditorState.lineSeparator.of('~~')]});
    assert.throws(() => editor.update({changes:{from:at,insert:'\ud800 '}}).state, {
        name: 'SyntaxError', message: `No parse at ${at}`,
    });
    emit({name: 'strict edit rejects publication', edit: [at, at, units('\ud800 ')], error: at});
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
