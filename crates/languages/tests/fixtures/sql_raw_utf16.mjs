// From the repository root:
// node crates/languages/tests/fixtures/sql_raw_utf16.mjs <archive directory>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'usage: node sql_raw_utf16.mjs <archive directory>');
const scratch = mkdtempSync(join(tmpdir(), 'sql-raw-utf16-oracle.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const sql = await load('@codemirror/lang-sql');
    const custom = sql.SQLDialect.define({
        keywords: 'select from kind', types: 'kind dtype', builtin: 'kind probe',
        operatorChars: '+-§😀', specialVar: '@¤', identifierQuotes: '«',
        slashComments: true, hashComments: true, spaceAfterDashes: true,
        backslashEscapes: true, treatBitsAsBytes: true,
    });
    const dialects = [
        'StandardSQL', 'PostgreSQL', 'MySQL', 'MariaSQL', 'MSSQL', 'SQLite', 'Cassandra', 'PLSQL', 'Custom',
    ];
    const parsers = new Map(dialects.map(name => {
        const dialect = name === 'Custom' ? custom : sql[name];
        return [name, [dialect.configureLanguage({strict: true}).language.parser, dialect.language.parser]];
    }));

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

    function emit(dialect, name, source, offset) {
        const [strict, recovering] = parsers.get(dialect).map(parser => snapshot(parser, source));
        assert.equal(strict.offset, offset, `${dialect}: ${name}`);
        if (offset === undefined) assert.deepEqual(strict, recovering);
        else assert.ok(recovering.nodes.some(node => node[5]));
        const units = source.split('').map(ch => ch.charCodeAt(0));
        console.log(JSON.stringify({dialect, name, units, strict, recovering}));
        return recovering.nodes;
    }

    for (const dialect of dialects) {
        const head = '-- note😀\uD800\rSELECT hidden;\u2028\u2029\0\r';
        const tail = '-- tail\uDC00\rSELECT hidden;';
        const body = "\nSELECT 'a\uDC00\r\nb😀';\r";
        const nodes = emit(dialect, 'LF alone ends a line comment', head + body + tail);
        assert.deepEqual(nodes.filter(node => node[2] === 'LineComment').map(node => node.slice(3, 5)), [
            [0, head.length], [head.length + body.length, head.length + body.length + tail.length],
        ]);
        const prefix = "/* 😀 /* \uD800 */ \uDC00\r */ SELECT ('😀'";
        emit(dialect, 'deleted semicolon in closed group', prefix + '; 2);\r\nSELECT 3', prefix.length);
    }

    for (const [dialect, name, source] of [
        ['StandardSQL', 'empty input', ''],
        ['StandardSQL', 'identifier quotes, escape string, bits and hex',
            `SELECT "unit\r\n😀\uDC00", E'x\\'y\uD800', B'101', x'de', ?'😀';`],
        ['PostgreSQL', 'tagged dollars and character set casts',
            `SELECT $tag$a\r\n😀\uD800$ta$tag$, $$\uDC00$$, _utf8'😀', N'\uDC00', a::jsonb;`],
        ['MySQL', 'hash, dash with no space, bit prefix and backticks',
            'SELECT `a😀\uD800`, "b\uDC00\r", 0b101, @@`x😀`, CHARSET--no; # hash😀\uD800\rhidden\r\nSELECT 2'],
        ['MariaSQL', 'MariaDB words with hash comments',
            'SELECT GENERATED, groupby_concat, group_concat, `😀\uD800`, 0b10 # note\rhidden\r\nFROM t;'],
        ['MSSQL', 'bracket quotes, builtin and qualified keyword',
            `SELECT [a😀\uDC00\r\nb], @@'x\uD800', APPROX_COUNT_DISTINCT(1), NVARCHAR, t.select;`],
        ['SQLite', 'variables and pragma', 'PRAGMA `a😀\uD800`; SELECT :id, $\'😀\uDC00\', @x, ?1, .12e-3;'],
        ['Cassandra', 'slash line comments',
            '// note😀\uD800\rhidden\r\nSELECT writetime("a\uDC00"), frozen FROM t; // tail\rhidden'],
        ['PLSQL', 'paired bracket quote and surrogate delimiter',
            `SELECT q'[a😀\uDC00\r\nb]', Q'\uD83D\uDE00x\uD83D', B'01', VARCHAR2;`],
        ['Custom', 'custom word table and UTF-16 tokenizer options',
            `SELECT KIND, DTYPE, probe, «a\uD800😀», ¤'x\uDC00', §\uD83D y \uDE00, b'x\\'\uDC00';` +
            ' // note\rhidden\r\n# note\rhidden\nSELECT a--b;'],
    ]) emit(dialect, name, source);

    const prefix = "SELECT '😀' ", repeat = 1024;
    const long = prefix + ')'.repeat(repeat);
    const [strict, recovery] = parsers.get('StandardSQL').map(p => snapshot(p, long));
    assert.equal(strict.offset, prefix.length);
    const {nodes} = recovery;
    // Check every span before recording the repeated part in compact form.
    assert.equal(nodes.length, 4 + repeat * 2);
    for (let i = 0; i < repeat; i++) {
        const at = prefix.length + i;
        assert.deepEqual(nodes.slice(4 + i * 2, 6 + i * 2),
            [[2, 0, '⚠', at, at + 1, true], [3, 8, ')', at, at + 1, false]]);
    }
    console.log(JSON.stringify({dialect: 'StandardSQL', name: 'repeated unexpected closers',
        prefix, repeat, strict, head: nodes.slice(0, 4), pair: nodes.slice(4, 6)}));

    const errors = "SELECT '😀', ";
    emit('StandardSQL', 'unpaired units and unknown scalar outside tokens',
        errors + '\uD800x\uDC00 😀;\r\nSELECT y;', errors.length);
    const open = "SELECT ( '😀' -- \uD800\rhidden";
    emit('StandardSQL', 'missing closer at EOF after a raw comment', open, open.length);
    const path = '-- 😀\uD800\rhidden\r\nSELECT x.';
    emit('StandardSQL', 'unpaired unit in a qualified name', path + '\uDC00y;', path.length);
    emit('StandardSQL', 'missing name before a keyword', path + ' FROM t;', path.length + 1);
    const split = emit('Custom', 'strict offset inside a surrogate pair', errors + '😁;\r\nSELECT y;', errors.length + 1);
    assert.ok(split.some(node => node[2] === 'Operator' && node[3] === errors.length && node[4] === errors.length + 1));
    assert.ok(split.some(node => node[5] && node[3] === errors.length + 1 && node[4] === errors.length + 2));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
