// node markdown_unit_python.mjs <offline npm archives> > markdown_unit_python.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local SHA-512-pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'markdown-unit-python.'));
const units = text => text.split('').map(ch => ch.charCodeAt(0));
const bounds = ({from, to}) => [from, to];
const emit = row => console.log(JSON.stringify(row));
function nodes(tree, origin) {
    let depth = 0;
    const rows = [];
    tree.iterate({enter({type, from, to}) {
        rows.push([depth++, type.id, type.name, origin + from, origin + to]);
    }, leave() { depth--; }});
    return rows;
}
function parse(parser, source, ranges) {
    try {
        return nodes(parser.parse(source, [], ranges.map(([from, to]) => ({from, to}))), ranges[0][0]);
    } catch (error) {
        const match = /^No parse at (\d+)$/.exec(error.message);
        if (!(error instanceof SyntaxError) || !match) throw error;
        return {offset: Number(match[1])};
    }
}

try {
    const {pins, installed, load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {pythonLanguage: python} = await load('@codemirror/lang-python');
    const {parser: raw} = await load('@lezer/python');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {IterMode, NodeProp} = await load('@lezer/common');
    const {EditorState, Text} = await load('@codemirror/state');
    const {bracketMatching, defineLanguageFacet, ensureSyntaxTree, foldable, getIndentation,
        languageDataProp, matchBrackets} = await load('@codemirror/language');
    const {highlightTree, styleTags, tags} = await load('@lezer/highlight');
    const strict = python.configure({strict: true});
    const rawStrict = raw.configure({strict: true});
    emit({packages: [...installed.keys()].sort().map(name => {
        const {version, integrity} = pins.get(name);
        return [name, version, integrity];
    })});

    for (const [name, parts, gap = 'x\r😀\ud800'] of [
        ['suite after newline', ['if x:\n', '  pass\n', 'next = 1']],
        ['indent ends at a seam', ['if x:\n  ', 'pass\n', 'next = 1']],
        ['indent spans seams and uses tab stops', ['if x:\n ', '\t', 'pass\n', '        pass\n', 'next = 1']],
        ['split leading whitespace on blank lines and dedents', ['if x:\n', '\tif y:\n', '\t\tpass\n', ' ', ' # comment\r', '\t', 'pass\r', 'next = 1']],
        ['legacy print ends after advancing across the gap', ['print', ' 1\r', 'print', '(2)']],
        ['positive string end and f-string replacement start', ['x = f"{', 'a}"', '; y = 1']],
        ['long string line and escapes', ['x = """a\n', '\\\ud83d', '\ude00\udc00\r\n', '"', '"', '"', '\nnext = 1']],
        ['bracketed CR and LF and matching delimiters', ['x = (\r', '\n', '"\ud800"\r', ')\n']],
        ['strict error at left side of selected seam', ['x =\n', 'pass']],
        ['strict error in later range', ['if x:\n', '  y = \ud800']],
        ['strict error at selected EOF', ['if x:\n', '  y =']],
        ['missing suite', ['if x:\n', 'y = 1']],
    ]) {
        let source = '# 😀\ud800';
        const ranges = parts.map(part => {
            const from = source.length;
            source += part + gap;
            return [from, from + part.length];
        });
        const expected = parse(strict.parser, source, ranges);
        const permissive = parse(python.parser, source, ranges);
        assert.deepEqual(parse(rawStrict, source, ranges), expected, name);
        assert.deepEqual(parse(raw, source, ranges), permissive, name);
        emit({name, raw: {units: units(source), ranges, strict: expected, permissive}});
    }

    // These selections differ only in EXCLUDED text. Lezer's ranged stream
    // may observe an excluded LF in a later lookbehind at a mid-line seam.
    const ranges = [[0, 1], [2, 4]];
    const witness = ['xX\ny', 'x\n\ny'].map(source => {
        const expected = parse(strict.parser, source, ranges);
        assert.deepEqual(parse(rawStrict, source, ranges), expected);
        return {units: units(source), strict: expected};
    });
    assert(Array.isArray(witness[0].strict));
    assert.deepEqual(witness[1].strict, {offset: 3});
    emit({name: 'excluded LF changes a mid-line seam', seam: {ranges, witness}});

    const facet = defineLanguageFacet({probe: 'named'});
    const named = strict.configure({props: [languageDataProp.add({Script: facet}), styleTags({Comment: tags.labelName})]});
    const selected = markdown({codeLanguages: word => word === 'py' ? named : null,
        defaultCodeLanguage: python}).language;
    const editor = (lines, language = selected) => EditorState.create({doc: Text.of(lines), extensions: [
        language, python.data.of({probe: 'stock'}), bracketMatching(), EditorState.lineSeparator.of('~~'),
    ]});
    const tagNames = new Map(Object.entries(tags).filter(([, tag]) => typeof tag === 'object')
        .flatMap(([name, tag]) => [[tag, name], [tags.definition(tag), `${name}.definition`],
            [tags.function(tag), `${name}.function`], [tags.special(tag), `${name}.special`],
            [tags.function(tags.definition(tag)), `${name}.definition.function`]]));
    function capture(name, state, extra = {}) {
        const doc = state.doc, tree = ensureSyntaxTree(state, doc.length, 5000), overlays = [];
        assert.equal(tree?.length, doc.length);
        tree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
            const mount = node.tree?.prop(NodeProp.mounted);
            if (!mount?.overlay) return;
            const ranges = mount.overlay.map(({from, to}) => [node.from + from, node.from + to]);
            assert.deepEqual(ranges, node.node.getChildren('CodeText').map(bounds));
            overlays.push({kind: node.name, host: bounds(node), ranges,
                nodes: nodes(mount.tree, ranges[0][0]), named: mount.tree.type.prop(languageDataProp) === facet});
        }});
        const highlights = [];
        highlightTree(tree, {style: values => values.map(tag => {
            assert(tagNames.has(tag));
            return tagNames.get(tag);
        }).join(' ') || null}, (from, to, style) => {
            if (highlights.at(-1)?.[1] === from && highlights.at(-1)[2] === style) highlights.at(-1)[1] = to;
            else highlights.push([from, to, style]);
        });
        const active = Array.from({length: doc.length + 1}, (_, at) => [-1, 1].map(side => {
            const [probe] = state.languageDataAt('probe', at, side);
            assert.equal(python.isActiveAt(state, at, side), probe === 'stock');
            const [comment] = state.languageDataAt('commentTokens', at, side);
            assert.equal(comment?.line, probe === 'stock' ? '#' : undefined);
            if (probe) assert.deepEqual(state.languageDataAt('autocomplete', at, side), []);
            return ({named: 'N', stock: 'S'})[probe] ?? '-';
        }).join('')).join('');
        const folds = Array.from({length: doc.lines}, (_, i) => {
            const fold = foldable(state, doc.line(i + 1).from, doc.line(i + 1).to);
            return fold ? bounds(fold) : null;
        });
        const source = doc.toString();
        const at = source.indexOf('x = (') + 4;
        const probes = [];
        if (at >= 4 && overlays.some(({ranges}) => ranges.some(([from, to]) => from <= at && at < to))) {
            const hit = matchBrackets(state, at, 1);
            assert(hit?.matched);
            const {from} = doc.lineAt(hit.end.from);
            probes.push({at, bracket: [bounds(hit.start), bounds(hit.end), hit.matched],
                indent: [from, at + 1, hit.end.from].map(at => [at, getIndentation(state, at) ?? null])});
        }
        emit({name, ...extra, lines: doc.toJSON().map(units), overlays, highlights, active, folds, probes,
            regions: python.findRegions(state).map(bounds)});
    }
    const lines = [
        'Lead 😀\ud800', '', '> ```py\ufeffopts', '> def f():', '> \tif x:', '> \t\t# note',
        '> \t\tx = (', '> \t\t\tFR"""😀\ud800\r', '> middle {a[0]!r:>{w}}',
        '> end""", "\\😀\udc00"', '> \t\t)', '> \t\treturn x', '>', '> \tpass', '> next = 1', '> ```', '',
        '- ```other', '  if x:', '    pass', '  next = 1', '  ```', '',
        '```py', '```', '', '```', 'x = 1', '```',
    ];
    let state = editor(lines);
    capture('quoted and list fences, empty and no-info fences', state);
    const edit = (name, from, to, insert) => {
        state = state.update({changes: {from, to, insert: Text.of(insert.split('\n'))}}).state;
        capture(name, state, {edit: [from, to, units(insert)]});
    };
    edit('shifted', 0, 0, 'Shift 😀\n\n');
    const at = state.doc.toString().indexOf('😀\ud800\r') + 1;
    assert(at > 0);
    edit('edit inside a surrogate pair in the quoted long string', at, at + 1, '\udc01😀');
    capture('indented default with a blank line', editor(['    if x:', '      pass', '    ', '    y']));

    const broken = ['> ```py', '> x = 0', '> y =', '> ```', '', '```other', 'x = 1', '```'];
    const source = broken.join('\n');
    const offset = source.indexOf('> ```', 1) - 1;
    assert.throws(() => selected.parser.parse(source), {name: 'SyntaxError', message: `No parse at ${offset}`});
    const permissive = markdown({defaultCodeLanguage: python}).language.parser.parse(source);
    let failedRanges;
    permissive.iterate({mode: IterMode.IgnoreMounts, enter(node) {
        if (!failedRanges && node.name === 'FencedCode') {
            failedRanges = node.tree.prop(NodeProp.mounted).overlay.map(({from, to}) => [node.from + from, node.from + to]);
        }
    }});
    assert.deepEqual(parse(strict.parser, source, failedRanges), {offset});
    // The Rust configuration selects both. Upstream throws instead of omitting
    // a failed mount, so disable only that mount when taking the snapshot.
    const omit = markdown({codeLanguages: word => word === 'other' ? python : null}).language;
    capture('strict omission', editor(broken, omit), {omitted: true, offset, failedRanges});
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
