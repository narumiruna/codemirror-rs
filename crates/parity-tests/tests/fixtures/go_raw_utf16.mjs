// node go_raw_utf16.mjs <local-archive-root> > go_raw_utf16.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'go-raw-utf16-'));
try {
    const {pins, load} = pinnedModules(archives, scratch);
    // Fail before the loader can download a missing archive.
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    const {parser: grammar} = await load('@lezer/go');
    const {goLanguage} = await load('@codemirror/lang-go');
    const languages = [goLanguage, goLanguage.configure({strict: true})];
    const parsers = [grammar, grammar.configure({strict: true})];

    function snapshot(parser, source) {
        let tree;
        try {
            tree = parser.parse(source);
        } catch (error) {
            if (!(error instanceof SyntaxError)) throw error;
            const match = /^No parse at (\d+)$/.exec(error.message);
            assert(match, error.message);
            return {offset: Number(match[1])};
        }
        assert.equal(tree.length, source.length);
        let depth = 0;
        const rows = [];
        tree.iterate({
            enter(node) {
                rows.push([depth++, node.type.id, node.name, node.from, node.to]);
            },
            leave() { depth--; },
        });
        return {rows};
    }

    const cases = [
        ['empty', ''],
        ['semicolon context before line comment, CRLF and EOF',
            'package p\r\nvar x = 1 \t// 😀\r\nvar y = 2'],
        ['specialized keyword affects semicolon context',
            'package p\r\nfunc f() {\r\n\tvar x = true\r\n\tx++ \t// 😀\r\n\treturn\r\n}\nvar y = nil'],
        ['lone CR is raw content', 'var a = 1\rvar b = 2\n'],
        ['line comment stops at lone high unit', 'var x = 1 \t// \ud800\r\nvar y = 2\n'],
        ['replacement character is not a lone surrogate', 'var x = 1 \t// �\r\nvar y = 2\n'],
        ['literals and comment content',
            'package p\n/*\ud800\r\n*\udc00*😀*/\nvar s = "\ud800😀\udc00�"\nvar t = `\udc00\r\n\ud800😀`\n'],
        ['lone high rune', "var x = '\ud800'\n"],
        ['lone low rune', "var x = '\udc00'\n"],
        ['paired rune', "var x = '😀'\n"],
        ['supplementary letter and BMP identifier', 'package p\nvar 𐐀 = π\n'],
        ['lone high in identifier position', 'package \ud800\n'],
        ['lone low in identifier position', 'package \udc00\n'],
        ['pair in identifier position', 'package 😀\n'],
        ['missing expression after comment', '/*😀\ud800*/\nvar x =\n'],
        ['raw string with lone units and CRLF', 'var x = `\ud800\r\n😀\udc00`\n'],
        ['unfinished block comment', 'package p\n/*\ud800\n*😀\udc00'],
        ['line comment at EOF', 'var x = 1 \t// \udc00😀'],
        ['block comment before closing brace', 'func f() { return /* \ud800\n😀 */ }'],
        ['ambiguous generic call after surrogate pair', '/*😀*/\nvar v=f[T](f[T](f[T](0)))\n'],
    ];
    for (const [name, source] of cases) {
        const units = Array.from({length: source.length}, (_, i) => source.charCodeAt(i));
        const [permissive, strict] = parsers.map(parser => snapshot(parser, source));
        assert.deepEqual(snapshot(languages[0].parser, source), permissive, `${name}: permissive`);
        assert.deepEqual(snapshot(languages[1].parser, source), strict, `${name}: strict`);
        console.log(JSON.stringify({name, units, permissive, strict}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
