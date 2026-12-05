// node css_raw_utf16.mjs <local-archive-root> > css_raw_utf16.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'css-raw-utf16-'));
try {
    const {pins, load} = pinnedModules(archives, scratch);
    // The shared loader can download a missing archive. Do not let it do so.
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    assert.equal(pins.get('@codemirror/lang-css').version, '6.3.1');
    assert.equal(pins.get('@lezer/css').version, '1.3.9');
    const {cssLanguage} = await load('@codemirror/lang-css');
    const {parser} = await load('@lezer/css');
    const {NodeProp} = await load('@lezer/common');
    const {defineLanguageFacet, languageDataProp} = await load('@codemirror/language');
    const marker = new NodeProp(), alternate = defineLanguageFacet({probe: true});
    console.log(JSON.stringify({types: cssLanguage.parser.nodeSet.types.map(type => [
        type.id, type.name, type.isTop, type.isSkipped, type.isError, type.isAnonymous,
        type.prop(NodeProp.openedBy) ?? null, type.prop(NodeProp.closedBy) ?? null,
        type.prop(NodeProp.isolate) ?? null,
    ])}));
    const snapshot = (base, source) => {
        try {
            const nodes = [];
            let depth = 0;
            base.parse(source).iterate({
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
    };
    for (const top of ['StyleSheet', 'Styles']) {
        const wrap = value => top === 'Styles' ? value : `a {${value}}`;
        const stock = cssLanguage.configure({top});
        const marked = stock.configure({props: [
            marker.add(type => type.name === top ? 7 : type.name === 'ColorLiteral' ? 8 : undefined),
            languageDataProp.add(type => type.name === top ? alternate : undefined),
        ]});
        assert.equal(stock.parser.parse('').topNode.type.prop(languageDataProp), cssLanguage.data);
        assert.equal(marked.parser.parse('').topNode.type.prop(languageDataProp), alternate);
        assert.equal(marked.data, cssLanguage.data);
        const types = stock.parser.nodeSet.types;
        const props = marked.parser.nodeSet.types.filter(type => type !== types[type.id])
            .map(type => [type.id, type.prop(marker)]);
        console.log(JSON.stringify({top, props}));
        for (const [name, source, valid] of [
            ['empty', '', true],
            ['colors and lengths', wrap('x:#aBc; y:#F00f; z:#FeCDab; --last:#0123aBcD'), true],
            ['comment with mixed breaks', '/*a\r\n😀\uD800\n\uDC00\r*/\r\n' + wrap('x:1px'), true],
            ['comment at EOF', wrap('x:1') + '/*😀\uD800\r\n\uDC00', true],
            ['unit and value name', wrap('x:1😀\uD800x9; y:2\uDC00; z:3 %; --x:var(--x)'), false],
            ['valid unit and value name', wrap('x:1😀\uD800x9; y:2\uDC00; z:3%; w:4 px; --x:var(--x)'), true],
            ['escaped identifiers and string', wrap('\\31 abc: v\\.a; --\\😀: "😀\rtext"; \\q: "x\\\ny"'), true],
            ['lone units inside string', wrap('x: "😀\uD800\r\uDC00"; y:#abc'), false],
            ['escaped CR with raw LF', wrap('x:"a\\\r\n😀b"; y:#abc'), false],
            ['hash escaped, too short, too long, and non-ASCII', wrap('x:#\\61 bc; y:#12;z:#123456789;w:#123😀;v:#123\uD800;u:#123\uDC00'), false],
            ['non-ASCII with hex low byte', wrap('x:#1Ŧ2; y:#abc'), false],
            ['control between lone units', wrap('x:\uD800\0\uDC00; y:#abc'), false],
            ['deletion after supplementary and CRLF', wrap('x:"😀";\r\n?y:#abc'), false],
            ['missing operand before closer', wrap('x:calc(1px + ); y:#abc'), false],
            ...(top === 'StyleSheet' ? [
                ['query and selector helpers', '@media (width >= 1😀) and style(--the\uD800: #abc) {a\r\n.\\31 foo:lang(en) #12Ab {--x: 10%; x:url(a😀)}}', true],
                ['query call and color', '@media (width = #AbCd) or foo(\uD800) {a {x:#abc}}', true],
                ['hash boundary and descendant', '#123😀 #123456789 #\\61 bc {}', true],
                ['DFA hash rejects lone units', '#123\uD800 #123\uDC00 {}', false],
                ['missing attribute name', '/*😀\uDC00*/\r\n a[] {x:#abc}', false],
                ['missing block close', 'a {x:"\uD800😀"; y:#abc\r\n', false],
            ] : []),
        ]) {
            const outcomes = {};
            for (const strict of [true, false]) {
                const raw = snapshot(parser.configure({top, strict}), source);
                assert.deepEqual(snapshot(stock.configure({strict}).parser, source), raw, name);
                assert.deepEqual(snapshot(marked.configure({strict}).parser, source), raw, name);
                outcomes[strict ? 'strict' : 'recovering'] = raw;
            }
            assert.equal('nodes' in outcomes.strict, valid, `${top}: ${name}: ${JSON.stringify(outcomes.strict)}`);
            assert.equal(outcomes.recovering.nodes[0][4], source.length, name);
            assert.equal(outcomes.recovering.nodes.some(row => row[5]), !valid, name);
            if (valid) assert.deepEqual(outcomes.strict, outcomes.recovering, name);
            const units = source.split('').map(ch => ch.charCodeAt(0));
            console.log(JSON.stringify({top, name, units, ...outcomes}));
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
