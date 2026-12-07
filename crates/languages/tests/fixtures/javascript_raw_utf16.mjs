// Usage: node javascript_raw_utf16.mjs <local archive directory> > javascript_raw_utf16.jsonl
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {createHash} from 'node:crypto';
import {mkdirSync, mkdtempSync, readFileSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';

assert.equal(process.argv.length, 3, 'expected a local archive directory');
const archives = resolve(process.argv[2]);
const manifest = JSON.parse(readFileSync(new URL('../../../../docs/codemirror-upstream.json', import.meta.url)));
const pins = [...manifest.packages, ...manifest.referenceDependencies, ...manifest.runtimeDependencies];
const scratch = mkdtempSync(join(tmpdir(), 'javascript-raw-utf16.'));
try {
    for (const name of ['@lezer/common', '@lezer/highlight', '@lezer/lr', '@lezer/javascript']) {
        const pin = pins.find(pin => pin.name === name);
        const archive = join(archives, name.replace('/', '__'), `${name.split('/')[1]}-${pin.version}.tgz`);
        const digest = createHash('sha512').update(readFileSync(archive)).digest('base64');
        assert.equal(`sha512-${digest}`, pin.integrity, name);
        const dir = join(scratch, 'node_modules', name);
        mkdirSync(dir, {recursive: true});
        execFileSync('tar', ['-xf', archive, '--strip-components=1', '-C', dir]);
        const pkg = JSON.parse(readFileSync(join(dir, 'package.json')));
        assert.equal(pkg.name, name);
        assert.equal(pkg.version, pin.version);
    }
    const {parser} = await import(pathToFileURL(join(scratch, 'node_modules/@lezer/javascript/dist/index.js')));
    const snapshot = (parser, source) => {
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
            enter(node) {
                nodes.push([depth++, node.type.id, node.name, node.from, node.to, node.type.isError]);
            },
            leave() { depth--; },
        });
        return {nodes};
    };
    const cases = [
        // `script` overrides the expression verbatim for the Script top.
        {name: 'empty', expr: '', script: ''},
        {name: 'raw line endings and ASI', expr: ' \r\n(function () { return\r\n"😀" })\r ',
            script: '#!/bin/js\r\n// 😀\rignored\r\nlet x = 1\n++x\r\n--x\r\n'},
        {name: 'raw Unicode separators', expr: '"😀"\u2028+ 1', script: 'let x = "😀"\u2028x++\u2029x'},
        {name: 'lone CR between statements', expr: '"😀"\r+ 1', script: 'let x = "😀"\rx++'},
        {name: 'lone high in a line comment', expr: ' // 😀\uD800\r\n x\r\n ++y',
            script: '// 😀\uD800\r\nlet x = 1\r\n++x'},
        {name: 'comment and string units', expr: '/* 😀\uDC00\uD800*/"a😀\uD800\uDC00\uDC00\uD800"'},
        {name: 'supplementary and keyword prefix identifiers', expr: 'returné𐐀 + true'},
        {name: 'lone high in identifier', expr: 'a\uD800b', script: 'let a\uD800b;\r\nlet ok = 1;'},
        {name: 'lone low in identifier', expr: 'a\uDC00b', script: 'let a\uDC00b;\r\nlet ok = 1;'},
        {name: 'literal replacement character in identifier', expr: 'a\uFFFDb'},
        {name: 'recovery after supplementary token', expr: '😀 @', script: 'let 😀 = ; let ok = 1;'},
        {name: 'templates and escapes', expr: '`a😀\uDC00\uD800${/😀/.test("\uD800")}\r\n\\u{1F600}\uD800`'},
        {name: 'lone high before template escape', expr: '`a\uD800\\n\uDC00`'},
        {name: 'template escape with lone high', expr: '`\\\uD800`'},
        {name: 'regexp, division and question dot', expr: 'a?.b / 2 + (/a😀\uD800/u.test(x) ? .3 : 4)'},
        {name: 'TS type', expr: '(value as const)', script: 'type Box<T> = {x: T};\r\nconst x: Box<string> = {x: "😀\uD800"};'},
        {name: 'JSX text and attributes', expr: '<Box a="😀\uD800\uDC00\uDC00">\r\n😀\uD800&amp;{`\uD800`}</Box>'},
        {name: 'TS generic vs JSX tag', expr: '<T,>(x: T) => x'},
        {name: 'TS prefix cast vs JSX tag', expr: '<T>value'},
        {name: 'generic call vs comparison', expr: 'f<Box<string>>(x)'},
        {name: 'comparison without dialect extensions', expr: 'a < b ? c : d'},
        {name: 'TSX requires both dialects', expr: '<Box<string> value={x as string}>😀\uDC00</Box>'},
        {name: 'missing token after pair', expr: '/*😀*/ (x + )', script: '//😀\r\nlet x = ;\r\nlet y = 1;'},
        {name: 'trailing token after pair', expr: '"😀" 42', script: '"😀" 42'},
        {name: 'unterminated template', expr: '`😀\uDC00\uD800'},
        {name: 'unterminated comment', expr: 'x /*😀\uDC00\uD800'},
    ];
    for (const [dialect, flags] of [['js', ''], ['ts', 'ts'], ['jsx', 'jsx'], ['tsx', 'ts jsx']]) {
        for (const top of ['Script', 'SingleExpression']) {
            const strict = parser.configure({top, dialect: flags, strict: true});
            const recovering = parser.configure({top, dialect: flags, strict: false});
            const forkRecovery = dialect === 'tsx' && top === 'SingleExpression' ? [{
                name: 'nested generic calls with a missing decorator name',
                expr: '/*😀*/ ' + 'f<T>('.repeat(16) + '@' + ')'.repeat(16),
            }] : [];
            for (const {name, expr, script} of [...cases, ...forkRecovery]) {
                const source = top === 'Script' ? script ?? `const v = ${expr};` : expr;
                const units = source.split('').map(ch => ch.charCodeAt(0));
                console.log(JSON.stringify({dialect, top, name, units,
                    strict: snapshot(strict, source), recovering: snapshot(recovering, source)}));
            }
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
