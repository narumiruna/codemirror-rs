// node css_javascript_utf16_ranges.mjs <local-archive-root> > css_javascript_utf16_ranges.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'css-javascript-utf16-ranges-'));
try {
    const {pins, load} = pinnedModules(archives, scratch);
    for (const name of ['@lezer/css', '@lezer/javascript', '@lezer/lr', '@lezer/common', '@lezer/highlight']) {
        const version = pins.get(name).version;
        const archive = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(archive), `missing offline archive: ${archive}`);
    }
    assert.equal(pins.get('@lezer/css').version, '1.3.9');
    assert.equal(pins.get('@lezer/javascript').version, '1.5.7');
    assert.equal(pins.get('@lezer/lr').version, '1.4.13');
    const {parser: css} = await load('@lezer/css');
    const {parser: js} = await load('@lezer/javascript');

    function snapshot(parser, source, ranges) {
        try {
            let depth = 0;
            const nodes = [];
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

    function emit(language, top, name, pieces, {dialect = '', gap = '> ', valid = true} = {}) {
        // The prefix and suffix are outside the mount. Some seams are line
        // prefixes in Markdown, others deliberately split tokens mid-line.
        let source = `😀\n> <${language === 'css' ? 'style' : 'script'}>\n> `;
        const ranges = pieces.map(piece => {
            const from = source.length;
            source += piece;
            const to = source.length;
            source += gap;
            return {from, to};
        });
        source += 'not child input';
        const parser = language === 'css' ? css : js;
        const strict = snapshot(parser.configure({top, dialect, strict: true}), source, ranges);
        const recovering = snapshot(parser.configure({top, dialect, strict: false}), source, ranges);
        assert.equal('nodes' in strict, valid, name);
        console.log(JSON.stringify({
            language, top, name, dialect,
            units: source.split('').map(ch => ch.charCodeAt(0)),
            ranges: ranges.map(({from, to}) => [from, to]),
            strict, recovering,
        }));
    }

    const sheet = (name, pieces, options) => emit('css', 'StyleSheet', name, pieces, options);
    const styles = (name, pieces, options) => emit('css', 'Styles', name, pieces, options);
    sheet('quoted stylesheet with selector hash and value color', ['#abc {\r\n', '  color: #ffe;\n', '}\n']);
    sheet('split at-keyword, identifier, query operator and dimension', ['@me', 'dia (wi', 'dth >= 1', 'px) a', 'nd (color) {a ', '.b {color: #a', 'bC}}']);
    sheet('split supports and query callee', ['@supp', 'orts sele', 'ctor(a:la', 'ng(en)) {a{b:u', 'rl("z")}}']);
    sheet('comparison query color', ['@media (width = #Ab', 'Cd) o', 'r foo(x) {a{x:#abc}}']);
    sheet('split comment opener, fallback, line break and closer', ['/', '*text\uD800', '\n', 'more*', '/#a', 'bc{}']);
    sheet('local comment ends at selected EOF', ['/*a\uDC00', 'x']);
    styles('all color lengths and mixed case', ['x:#', 'aBc;y:#F0', '0f;z:#FeC', 'Dab;--last:#01', '23aBcD']);
    styles('do not match valid hash prefixes or escaped and non-ASCII hashes', ['x:#1', '2; y:#123', '456789; z:#\\61 ', 'bc; s:#1Ŧ', '2; t:#123\uD83D', '\uDE00'], {valid: false});
    styles('lone surrogates after a complete color', ['x:#12', '3\uD800; y:#1', '23\uDC00']);
    styles('keep included whitespace and ignore excluded hex digits', ['x:#a', 'bc; y:1', ' px'], {gap: '0123456789'});
    sheet('strict EOF after a split hash', ['a{color:#', 'abc'], {valid: false});
    sheet('strict rejection in later selected range', ['a {\r\n', 'x:1px;\n', '?y:#abc}'], {valid: false});
    styles('adjacent ranges', ['color:#', 'abc'], {gap: ''});
    sheet('empty selection', []);
    styles('single empty range', ['']);

    const script = (name, pieces, options) => emit('javascript', 'Script', name, pieces, options);
    const expr = (name, pieces, options) => emit('javascript', 'SingleExpression', name, pieces, options);
    script('quoted lines, keyword and template interpolation', ['const msg = `hi \n', '  ${true}`;\r\n', 'return msg;\n']);
    script('split reserved words but not keyword prefixes', ['co', 'nst tr', 'ueValue = tr', 'ue; ret', 'urn voi', 'd false;']);
    script('split contextual keywords and optional chain', ['as', 'ync function f(){ for(const i o', 'f a){ aw', 'ait i?', '.m() }}']);
    script('no automatic semicolon for excluded newline', ['return', ' 2'], {gap: '\n> '});
    script('selected newline inserts semicolon', ['return\n', ' 2']);
    script('local template fallback stops before a gap', ['let x = `\uD800text', '$', '{n}', 'tail\uDC00', '`;']);
    expr('split template escape and surrogate pair', ['`a\\', '`\uD83D', '\uDE00${', 'null', '}z', '`']);
    script('split block-comment delimiters and line breaks', ['/', '*hello\uD800', '\n', 'more*', '/\n', 'let x = 1;']);
    script('strict EOF in template fallback', ['const x=`a\uDC00', 'zzz'], {valid: false});
    script('strict failure at later LF and delimiter', ['const x = `x`;\n', 'const y = ', ')'], {valid: false});
    script('strict failure when source after fallback is not accepted', ['const x = `a', '${1 +', '}`;'], {valid: false});
    script('typescript specializers and JSX', ['interf', 'ace P {n: num', 'ber}; const e = <', 'b>{tr', 'ue}</b>;'], {dialect: 'ts jsx'});
    expr('adjacent ranges', ['tr', 'ue'], {gap: ''});
    script('empty selection', []);
    script('recovered call after a gap larger than a tree buffer', ['let v = <X/>;', 'call(v;'],
        {dialect: 'jsx', gap: '!'.repeat(1024), valid: false});
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
