// node python_raw_utf16.mjs <local npm archives> > python_raw_utf16.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local SHA-512-pinned npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'python-raw-utf16.'));
try {
    const {load, pins} = pinnedModules(archives, scratch);
    // Check local files first so the shared loader cannot download archives.
    for (const {name, version} of pins.values()) {
        const archive = `${name.split('/').at(-1)}-${version}.tgz`;
        const path = join(archives, name.replace('/', '__'), archive);
        assert(existsSync(path), `missing offline archive: ${path}`);
    }
    const {parser} = await load('@lezer/python');
    const {pythonLanguage} = await load('@codemirror/lang-python');
    const parsers = [parser, pythonLanguage.parser].map(base => [
        base.configure({strict: true}), base.configure({strict: false}),
    ]);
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
            enter(node) {
                nodes.push([depth++, node.type.id, node.name, node.from, node.to, node.type.isError]);
            },
            leave() { depth--; },
        });
        return {nodes};
    }
    for (const [name, source, valid] of [
        ['escape ends inside a surrogate pair', "s = '\\😀'\n", true],
        ['escaped lone high before the closing quote', "s = '\\\uD800'\n", true],
        ['escaped lone low and numeric and named escapes', "s = '\\\uDC00\\o77\\x4f\\u1234\\U0001f600\\N{😀\uD800}'\n", true],
        ['empty Script', '', true],
        ['unit identifiers and legacy print', 'print 1\nprint(2)\nprint.attr\nprint_ = 3\nprinté\n😀 = print_\n', true],
        ['lone high after legacy print', 'print\uD800\r\nend = 1\n', false],
        ['lone low in an identifier', 'a\uDC00b = 1\nend = 2\n', false],
        ['tabs, blank lines, match and dedents', 'match 😀:\n\tcase (a, b):\n\t\t# 😀\n\t\t\t \n\t\tprint a\n        case _:\n\t\tpass\n# outer\nmatch = 2\ncase = 3\n', true],
        ['suite, bracket and nested format contexts', 'def f():\n\tif ok:\n\t\tx = (\n FR"""😀\uD800\n{{literal}} {lookup["\uDC00"]!r:>{width}} tail\n""",\n "\\😀"\n)\n\t\treturn x\n\tpass\nend = 1\n', true],
        ['mixed raw line endings and short strings', "if ok:\r\tpass\r\n# 😀\rnot_a_line\nx = 'a\rb'\ry = r'\\\uD800'\r\nz = 3\n", true],
        ['short string ends only at LF', "x = '😀\uDC00\rstill in string\nend = 1\n", true],
        ['missing assignment after raw CRLF', '# 😀\r\nx =\ny = 1\n', false],
        ['missing operand inside call in tabbed suite', 'if x:\n\tcall("😀\uDC00" + , 2)\n\tpass\nend = 1\n', false],
        ['missing index and real closer', 'x = "😀\uD800"[]\nend = 1\n', false],
        ['missing suite indentation', 'def f():\n# 😀\nnext = 1\n', false],
        ['missing colon in tabbed function', 'def f(a="😀\uDC00")\n\tpass\nend = 1\n', false],
        ['wrong closer in f-string replacement', 'x = f"😀\uDC00 {a[0)} tail"\nend = 1\n', false],
        ['unclosed long string at EOF', 'x = """😀\uDC00\r\n\uD800', false],
        ['unclosed bracket at EOF', 'x = ("😀\uDC00"\r\n', false],
        ['unclassified unit after raw CR', 'x = "😀\uD800"\ry = \u0085\nend = 1\n', false],
    ]) {
        const [strict, recovering] = parsers[0].map(p => snapshot(p, source));
        assert.deepEqual(parsers[1].map(p => snapshot(p, source)), [strict, recovering], name);
        assert.equal('nodes' in strict, valid, `${name} (offset: ${strict.offset})`);
        if (valid) assert.deepEqual(recovering, strict, name);
        else assert.ok(recovering.nodes.some(node => node[5]), name);
        const units = source.split('').map(unit => unit.charCodeAt(0));
        console.log(JSON.stringify({name, units, strict, recovering}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
