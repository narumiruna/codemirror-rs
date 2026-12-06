// node sass_raw_utf16.mjs <local-archive-root> > sass_raw_utf16.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const cases = {
    scss: [
        ['StyleSheet', 'empty', '', true],
        ['StyleSheet', 'selectors, units and interpolation', '$v: 2; a .child { --x: 1\uDC00px; width: 2%; x: url(a😀); y: pre#{$v}x#{$v} }', true],
        ['StyleSheet', 'exact keyword spellings', '@use "x" as *; @media not screen and (width >= 10px) { a { x: not $v; y: NOT; z: f(2) } }', true],
        ['StyleSheet', 'comments keep CR and CRLF', '//😀\uD800\rnot a rule\r\na { /*\uDC00\r\n*/ x: "b\r😀"; }', true],
        ['StyleSheet', 'unit predicates use stock whitespace and alpha', 'a {x: 1\u00A1; y: 2\u00A0px; z: 3\u2000em}', true],
        ['StyleSheet', 'deletion after supplementary and CRLF', '//😀\r\na {x: 1; \0 y: 2}', false],
        ['StyleSheet', 'missing operand before call comma', '/*😀\uD800*/\r\na {x: f(1 + , 2); y: 3}', false],
        ['StyleSheet', 'lone units inside string', '/*😀*/\r\na {x: "\uD800x\uDC00"; y: 3}', false],
        ['StyleSheet', 'mixed block input in SCSS', 'a{ b\n  c\n x: 2\n', false],
        ['Styles', 'declaration list with escaped lone unit', 'x: "\\\uD800"; y: 1\uDC00; z: url(a😀)', true],
        ['Styles', 'missing value', '/*😀*/\r\nx: ; y: 2', false],
    ],
    indented: [
        ['StyleSheet', 'empty', '', true],
        ['StyleSheet', 'nested shifts and EOF dedents', '.outer\r\n\t.x\r\n\t\tx: 1\uDC00px\r\n\t\ty: 2%', true],
        ['StyleSheet', 'blank and comment-only lines leave indentation unchanged', 'a\r\n\tx: 1\r\n \t\r\n//😀\uD800\r\n\t comment\r\n\t.y\r\n\t\t/*\uDC00\r\n\t\t  block\r\n\t\tz: 2\r\n\tw: 3\r\nb\n  q: 4\n', true],
        ['StyleSheet', 'different-width dedents and inline comment', 'a\n  b\n     c: 1 // 😀\uD800\rkept\r\n  d: 2\ne\n\tf: 3', true],
        ['StyleSheet', 'tab and space have the same width', 'a\n\tb\n\t z: 3\n x: 1\n\ty: 2', true],
        ['StyleSheet', 'shorthand mixin and include', '=foo($n)\n  x: $n\na\n  +foo(1😀)', true],
        ['StyleSheet', 'lone CR is not an indented newline', 'a\r  x: 1', false],
        ['StyleSheet', 'missing operand on CRLF followed by declaration', 'a\r\n  x: 1😀 +\r\n  y: 2\r\n', false],
        ['StyleSheet', 'deletion after nested trivia', 'a\n  //😀\uD800\n    inner\n  x: 1\n  \0\n  y: 2\n', false],
        ['StyleSheet', 'mixed block with a partial dedent', 'a{ b\n  c\n x: 2\n', false],
        ['StyleSheet', 'mixed block with a partial dedent at EOF', 'a{ b\n  c\n x: 2', false],
        ['StyleSheet', 'mixed block with a full dedent', 'a{ b\n  c\nx: 2\n', false],
        ['StyleSheet', 'mixed block with a later closing brace', 'a{ b\n  c\n x: 2\n}', false],
        ['StyleSheet', 'mixed block with a valid deeper indent', 'a{ b\n  c\n    x: 2\n}', true],
        ['StyleSheet', 'mixed block with CRLF, exact units and a following rule', '😀{ b\r\n  c\r\n\tx: "\\\uD800"\r\nz\r\n  y: 3\r\n', false],
        ['Styles', 'mixed block with a partial dedent', 'a{ b\n  c\n x: 2\n', false],
        ['Styles', 'declaration list and raw newline', '$x: 1\uD800\r\ny: $x\n', true],
        ['Styles', 'missing right operand', 'x: f(1😀 + , 2)\r\ny: 3', false],
        ['Styles', 'lone unit inside string keeps later declaration', 'x: "😀\uDC00"\r\ny: 3', false],
    ],
};

function snapshot(parser, source, ranges) {
    try {
        const nodes = [];
        let depth = 0;
        parser.parse(source, [], ranges).iterate({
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
const scratch = mkdtempSync(join(tmpdir(), 'sass-raw-utf16-'));
try {
    const {pins, load} = pinnedModules(archives, scratch, {offline: true});
    assert.equal(pins.get('@lezer/sass').version, '1.1.0');
    assert.equal(pins.get('@codemirror/lang-sass').version, '6.0.2');
    const {parser} = await load('@lezer/sass');
    const {sass} = await load('@codemirror/lang-sass');
    assert.deepEqual(parser.topRules, {StyleSheet: [0, 10], Styles: [1, 145]});
    for (const [dialect, inputs] of Object.entries(cases)) {
        const indented = dialect === 'indented';
        const stock = sass({indented}).language.parser;
        for (const [top, name, source, valid] of inputs) {
            const outcomes = {};
            const label = `${dialect}/${top}: ${name}`;
            for (const strict of [true, false]) {
                const bare = snapshot(parser.configure({dialect: indented ? 'indented' : '', top, strict}), source);
                assert.deepEqual(snapshot(stock.configure({top, strict}), source), bare, label);
                outcomes[strict ? 'strict' : 'recovering'] = bare;
            }
            assert.equal('nodes' in outcomes.strict, valid, `${label}: ${JSON.stringify(outcomes.strict)}`);
            assert.deepEqual(outcomes.recovering.nodes[0], [0, parser.topRules[top][1], top, 0, source.length, false], label);
            assert.equal(outcomes.recovering.nodes.some(row => row[5]), !valid, label);
            if (valid) assert.deepEqual(outcomes.strict, outcomes.recovering, label);
            const units = source.split('').map(ch => ch.charCodeAt(0));
            console.log(JSON.stringify({dialect, top, name, units, ...outcomes}));
        }
    }

    const ranged = [
        ['StyleSheet', 'partial dedent after a range seam', ['a\n  b\n', ' x: 2\nc\n  z: 3'], false],
        ['StyleSheet', 'brace recovery with a seam after whitespace', ['a{ b\n  c\n ', 'x: 2\n}'], false],
        ['Styles', 'recovery before a CRLF-separated rule with exact units', ['a\r\n  \0\r\n', 'b😀\r\n  y: "\\\uD800"\r\n'], false],
        ['StyleSheet', 'real indent spans multiple seams', ['a😀\r\n ', ' ', 'x: "\\\uD800"\r\n  y: 3\r\nc\r\n  z: 4'], true],
    ];
    const stock = sass({indented: true}).language.parser;
    for (const [top, name, pieces, valid] of ranged) {
        let source = '😀\n> ';
        const ranges = pieces.map(piece => {
            const from = source.length;
            source += piece;
            const to = source.length;
            source += '> \uDC00';
            return {from, to};
        });
        const strict = snapshot(stock.configure({top, strict: true}), source, ranges);
        const recovering = snapshot(stock.configure({top}), source, ranges);
        assert.equal('nodes' in strict, valid, name);
        assert.equal(recovering.nodes.some(row => row[5]), !valid, name);
        if (valid) assert.deepEqual(strict, recovering, name);
        console.log(JSON.stringify({dialect: 'indented', top, name,
            units: source.split('').map(ch => ch.charCodeAt(0)), ranges: ranges.map(({from, to}) => [from, to]),
            strict, recovering}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
