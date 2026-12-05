// node less_raw_utf16.mjs <local-archive-root> > less_raw_utf16.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const cases = [
    ['empty', '', []],
    ['raw whitespace', ' \r\n\t\r ', []],
    ['comments and raw line breaks', '//😀\r\n/*😀\rX\n*/\r\n.a {x:1px}', []],
    ['line comment keeps lone CR', '//😀\r@hidden: 1;\n.a {x:1}', []],
    ['units with supplementary and lone units', '@n: 1😀\uD800x; a {a:2\uDC00; b:3%; c:4 px; d:#AbC}', []],
    ['unit predicates are not general Unicode whitespace', 'a {x:1\u00A1; y:2\u00A0pc; z:3\u2000em}', []],
    ['descendant, sibling, and child selectors', 'a\r\n.b b + c > d {}', []],
    ['guard extends when but value keeps it', '@base: 2px; .m(@x: @base) when (@x > 0) {width: @x} a {x: when; y: WHEN}', []],
    ['specialized pseudo and call versus ordinary calls', 'a:lang(en) {x:url(a😀); y:URL(a); z:urlx(1); w:fn(1\uD800)}', []],
    ['query and at keyword specialization uses exact spellings', '@MEDIA: 1; @media not screen and (width: 1😀) {a {x:#aBc}} @supports selector(a) {}', []],
    ['import aliases and keyframe specializations', '@import (reference) "x.less"; @plugin "plugin"; @keyframes a { from {x:1} to {x:2} }', []],
    ['interpolation and property subscript', '@foo: color; a { @{foo}: $theme[key]; x: "a@{foo}b"; }', []],
    ['escaped lone unit and literal replacement character', 'a {x:"\\\uD800"; y:"\uFFFD"; z:"😀\rtext"}', []],
    ['lone unit is not a replacement character', '/*😀*/\r\na {x:"\uD800"}', [[13, 16]]],
    ['deletion after supplementary and CRLF', '//😀\r\na {x:1; \0 y:2}', [[14, 15]]],
    ['missing attribute closer', '/*😀*/\r\na[title="x" {x: 1}\r\nb {x: 2}', [[20, 20]]],
    ['missing subscript closer', '/*😀*/\r\na {x: $theme[key; y:1}', [[24, 24]]],
    ['missing operand before call comma', '/*😀*/\r\na {x: fn(1 + , 2); y:3}', [[21, 21]]],
    ['missing operand before declaration semicolon', '//😀\r\na {x: 1 + ; y:3}', [[16, 16]]],
];

function snapshot(parser, units) {
    try {
        const nodes = [];
        let depth = 0;
        parser.parse(String.fromCharCode(...units)).iterate({
            enter(node) {
                nodes.push([depth++, node.type.id, node.name, node.from, node.to, node.type.isError]);
            },
            leave() { depth--; },
        });
        return {nodes};
    } catch (error) {
        const match = /^No parse at (\d+)$/.exec(error.message);
        if (!(error instanceof SyntaxError) || !match) throw error;
        return {offset: Number(match[1])};
    }
}

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'less-raw-utf16-'));
try {
    const {pins, load} = pinnedModules(archives, scratch);
    // The shared loader verifies SHA512. Preflight to disable its download fallback.
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    assert.equal(pins.get('@codemirror/lang-less').version, '6.0.2');
    assert.equal(pins.get('@lezer/lr').version, '1.4.13');
    // lang-less bundles the grammar; it does not import a separate @lezer/less parser.
    const {lessLanguage} = await load('@codemirror/lang-less');
    const {NodeProp} = await load('@lezer/common');
    const {getStyleTags} = await load('@lezer/highlight');
    const {defineLanguageFacet, foldNodeProp, indentNodeProp, languageDataProp} =
        await load('@codemirror/language');
    const stock = lessLanguage.parser;
    assert.deepEqual(stock.topRules, {StyleSheet: [0, 5]});
    assert.equal(stock.context, undefined);
    assert.deepEqual(stock.tokenizers.slice(0, 3).map(t => [t.contextual, t.fallback, t.extend]),
        Array.from({length: 3}, () => [false, false, false]));
    const marker = new NodeProp(), alternate = defineLanguageFacet({probe: true});
    const marked = lessLanguage.configure({props: [
        marker.add(type => type.isTop ? 7 : type.name === 'Unit' ? 8 : undefined),
        languageDataProp.add(type => type.isTop ? alternate : undefined),
    ]});
    assert.equal(stock.parse('').topNode.type.prop(languageDataProp), lessLanguage.data);
    assert.equal(marked.parser.parse('').topNode.type.prop(languageDataProp), alternate);
    assert.equal(marked.data, lessLanguage.data);
    const rows = stock.nodeSet.types;
    console.log(JSON.stringify({
        types: rows.map(type => [
            type.id, type.name, type.isTop, type.isSkipped, type.isError, type.isAnonymous,
            type.prop(NodeProp.openedBy) ?? null, type.prop(NodeProp.closedBy) ?? null,
            type.prop(NodeProp.isolate) ?? null, type.prop(languageDataProp) === lessLanguage.data,
            !!type.prop(foldNodeProp), !!type.prop(indentNodeProp),
            getStyleTags({type})?.tags.map(tag => tag.toString()) ?? null,
        ]),
        props: marked.parser.nodeSet.types.filter(type => type !== rows[type.id])
            .map(type => [type.id, type.prop(marker)]),
    }));
    for (const [name, source, errors] of cases) {
        const units = source.split('').map(ch => ch.charCodeAt(0));
        const strict = snapshot(stock.configure({strict: true}), units);
        const recovering = snapshot(stock.configure({strict: false}), units);
        assert.deepEqual(snapshot(marked.configure({strict: true}).parser, units), strict, name);
        assert.deepEqual(snapshot(marked.configure({strict: false}).parser, units), recovering, name);
        assert.deepEqual(recovering.nodes[0], [0, 5, 'StyleSheet', 0, units.length, false], name);
        assert.deepEqual(recovering.nodes.filter(row => row[5]).map(row => row.slice(3, 5)), errors, name);
        if (errors.length) assert.equal(typeof strict.offset, 'number', name);
        else assert.deepEqual(strict, recovering, name);
        console.log(JSON.stringify({name, units, strict, recovering}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
