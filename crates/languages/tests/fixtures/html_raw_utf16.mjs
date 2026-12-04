// Run with Node and a directory of local SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'usage: node html_raw_utf16.mjs <archive directory>');
const scratch = mkdtempSync(join(tmpdir(), 'html-raw-oracle.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {html} = await load('@codemirror/lang-html');
    const {parser} = await load('@lezer/html');
    const {IterMode} = await load('@lezer/common');
    function snapshot(parser, source) {
        let tree;
        try {
            tree = parser.parse(source);
        } catch (error) {
            const match = /^No parse at (\d+)$/.exec(error.message);
            if (!(error instanceof SyntaxError) || !match) throw error;
            return {offset: Number(match[1])};
        }
        const nodes = [];
        let depth = 0;
        tree.iterate({
            mode: IterMode.IgnoreMounts | IterMode.IgnoreOverlays,
            enter(node) {
                nodes.push([depth++, node.type.id, node.name, node.from, node.to, node.type.isError]);
            },
            leave() { depth--; },
        });
        return {nodes};
    }
    const defaults = [
        ['empty', ''],
        ['raw text and endings', '\uD800😀\uDC00\r\n\r\n\0\uFFFD'],
        ['markup and references', '<!DOCTYPE html><?pi 😀\uDC00?><A x="😀\uD800 &amp; &#9;" b=\uDC00><!--\uD800--->\r&bad </a>'],
        ['raw delimiter', '<SCRIPT>\uD800😀\r\n</SCRIPT>\r</script >\n</script><style>\uDC00</style><textarea></textarea>'],
        ['optional ends', '<ul><li>😀<li>b</ul><p>c<div>x</div>'],
        ['missing close at EOF', '<div><b>😀'],
        ['void precedes optional end', '<p>x<HR/>y<div>z</div>'],
        ['loose name scan stops at digits', '<a1>😀</A2>'],
        ['Unicode lowercase runs', '<Kİ𐐀ΟΣ>😀</ki\u0307𐐨ος>'],
        ['case conversion does not normalize names', '<É></e\u0301>'],
        ['unpaired identity', '<a\uD800></A\uD800>'],
        ['different unpaired units', '<a\uD800></A\uDC00>'],
        ['unpaired is not replacement character', '<a\uD800></A\uFFFD>'],
        ['lone unit before matching ancestor', '<a><b\uD800></a>'],
        ['lone unit starts a tag', '<\uD800></\uDC00>'],
        ['lone unit splits lowercase context', '<ΟΣ\uD800Α></ος\uD800α>'],
        ['unterminated comment', '<a><!--😀\uDC00'],
        ['missing quoted value end', '<a x="\uDC00😀'],
        ['mismatched ancestor', '<section><span>😀</section>'],
        ['incomplete markup', '😀<\u0000</'],
        ['malformed attribute', '<a x=\u0000 = >'],
        ['repair branches converge', '<𐐀><b==/a></𐐀>'],
        ['foreign end token shared across repair branches', '<svg "></svg/>'],
        ['inherited tag key', '<constructor>x</foo>'],
        ['inherited close-on-open key', '<p>x<constructor>y'],
        ['null prototype is not a close-on-open match', '<__proto__><__proto__>'],
    ];
    const dialectCases = [
        ['self-closing ordinary tag', '<div/>\uD800</div>'],
        ['foreign self-closing tag', '<SvG><g><path/></g><circle/></sVg><math><mi/></math>'],
        ['balance with mismatched tags', '<div></i><p>\uDC00</p></div>'],
        ['implicit close precedes noMatch', '<ul><li>😀</ul></li>'],
        ['raw self-closing tag', '<script/>\uDC00</script>'],
        ['invalid tag with both options', '<main><p>😀<div/></x>'],
    ];
    for (const selfClosingTags of [false, true]) for (const matchClosingTags of [true, false]) {
        const options = {selfClosingTags, matchClosingTags};
        const dialect = [!matchClosingTags && 'noMatch', selfClosingTags && 'selfClosing'].filter(Boolean).join(' ');
        const provider = html(options).language.parser;
        const cases = !selfClosingTags && matchClosingTags ? [...defaults, ...dialectCases] : dialectCases;
        for (const [name, source] of cases) {
            const row = {name, ...options, units: source.split('').map(ch => ch.charCodeAt(0))};
            for (const strict of [true, false]) {
                const parsed = snapshot(parser.configure({dialect, strict}), source);
                assert.deepEqual(snapshot(provider.configure({strict}), source), parsed, name);
                row[strict ? 'strict' : 'recovering'] = parsed;
            }
            console.log(JSON.stringify(row));
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
