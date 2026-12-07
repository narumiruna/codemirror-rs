// node marked_matrix.mjs ARCHIVES path/to/pulldown-cmark-0.13.6.crate
// Only inputs come from the CommonMark and GFM suites. Do not use their HTML.
import {readFileSync} from 'node:fs';
import {createHash} from 'node:crypto';
import {execFileSync} from 'node:child_process';
import {basename, dirname} from 'node:path';
import {marked} from './marked_rules.mjs';
const corpus = process.argv[3];
if (createHash('sha256').update(readFileSync(corpus)).digest('hex') !== '3db2be46835f013dd3f4fa7f5f7402c537787b54ebb6fe2b94bbdd7e2669bb7b') throw Error('pulldown-cmark 0.13.6 checksum');
function row(name,input) {
    const calls = [];
    const html = marked.parse(input, {walkTokens(token) {
        if (token.type === 'code') calls.push([token.lang ?? null,token.text]);
    }});
    console.log(JSON.stringify({name,input,html,calls}));
}
const cases = {
    'replaced-quote-raw-state': '> - a & <kbd>\nfoo', 'replaced-quote-link-state': '> > www.e.t <a href=x>\nb',
    'nested-list-top': '- +\n  body', 'quote-list-top': '- > - x\n  b\n\n  rest',
    'quote-ls': '> x\u2028>   y\nnext', 'code-ps': '\tfoo\u2029  x\n',
    'nonletter-mark': '\u0345_ß_', 'repeated-inline-escape': '*a\\😀 \\😀 b*',
    'quote-indent': '> x\n>   y', 'quote-hard': '>  a  \n>   b  ', 'quote-lazy': '> a\n  b\n>   c',
    'quote-setext': '> aaa\n===\n> xyz', 'quote-list': '> - one\n>     two\n  lazy\n> tail',
    'list-indent': '- x\n    y\n      z', 'loose-nested-task': '- [x] *one*\n\n  > - [ ] two\n\n- last  ',
    'item-blocks': '- # a\nb\n\n- a\n <!--x-->\n-    b', 'tab-item': '-\tfirst\n\tsecond\n\n- third',
    'quote-fence': '>   ~~~ abc extra\n>     x\n>    y\n>   ~~~',
    'mixed-fences': '  ```x\\+ extra\n x\n  y\n  ```~\n\n```\n```\n\n\t tail\n',
    'fence-hook': '- > ```a b\n  > x\n  > y\n  > ```\n\n    ~~~\udfff\n    one\n    ~~~',
    'html-blocks': '<!-- --> trailing\n\n<?p?> after\n\n<![CDATA[a]]> and\n\n  <custom-tag>\nx\n \n',
    'raw-inline': 'a <kbd>*bold* & <b> ~~strike~~ \\&</kbd> <a HREF=x>www.x.t</a> www.y.t',
    'raw-state': 'a <code>x\n\ny & </code> &', 'angle': '<a@localhost> <f:xyz> <a@b.c> WWW.foo.test',
    'first-ref': '[b][A  b]\n\n[a b]: <x y> "t"\n[A B]: ignored', 'case-ref': '[ss] [ß] [σ] [ς]\n\n[ß]: /1\n[Σ]: /2',
    'space-ref': '[x][  a] [a ]\n\n[ a]: /a\n[a ]: /b', 'def-continuation': 'a\n[x]: /b\n\n[x]\n\n> [y]: /c\n\n[y]',
    'nested-label': '![*a **b** c* `[x]` \\&](a) [outer [inner](x)](y)',
    'punctuation': '😀_a_𝒜 **~x~** ***`*`*** _[ref]_ and www.X.Y/a&amp;.\n\n[ref]: x',
    'bad-uri': '![a & <b>](x\ud800) [*r*](\udfff) `<\ud800>`',
    'ragged-table': 'a \\|b | c\n--:|:-\none\nextra|col|drop\nlast',
    'paragraph-table': 'above\nA | B\n--|--\nbody\n> next',
    'entity-limits': '&a_1; &#0000000; &#00000000; &#Xabcdef; &#X0000000; \\&copy; &\\#65;',
};
for (const [name,input] of Object.entries(cases)) row(name,input);
// Vary the container, continuation and inline grammar independently. Always
// place the definition last so that it cannot be resolved in a single pass.
for(const [i,prefix] of ['', '> ', '> > ', '- ', '> - ', '1. > '].entries())
    for(const [j,next] of ['\n  ', '\n>   ', '  \n>   ', '\n\n    '].entries())
        for(const [k,body] of ['[go][t]', '**[t]**', '`&`', '<kbd>&', 'www.x.test', '![*a*](ref)'].entries())
            row(`cross-${i}-${j}-${k}`,prefix+'x'+next+body+'\n\n[t]: <local:a b> "A & B"');
for (const [suite,count] of Object.entries({spec:652,gfm_table:9,gfm_strikethrough:3,gfm_tasklist:2})) {
    const src=execFileSync('tar',['-xOf',basename(corpus),`pulldown-cmark-0.13.6/tests/suite/${suite}.rs`], {cwd:dirname(corpus),encoding:'utf8'}).replaceAll('\r\n','\n');
    const inputs=[...src.matchAll(/fn (\w+)\(\) \{\n    let original = r##"([\s\S]*?)"##;/g)];
    if(inputs.length!==count) throw Error(`wrong ${suite} input count: ${inputs.length}`);
    for(const [,name,input] of inputs) row(name,input);
}
