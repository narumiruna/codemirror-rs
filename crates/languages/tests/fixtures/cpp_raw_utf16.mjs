// node cpp_raw_utf16.mjs <local npm archives>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const cases = [
    ['empty translation unit', ''],
    ['nested templates, right shift and greater than', 'std::vector<std::vector<int>> xs;\nint val = 8 >> 1;\nbool b = 8 > 1;'],
    ['fallback macro names and preprocessor continuation', '#define MAKE(X) X \\\r\n+ 1\r\nint x = MAKE(8);'],
    ['raw string content contains lone units and mixed breaks', 'const char *v = R"abc(A😀\ud800\r B\udc00\r\nC)abc";'],
    ['exact raw delimiter contains a surrogate pair', 'auto s = u8R"😀(before )😀_" after)😀";'],
    ['exact raw delimiter contains an isolated unit', 'auto s = LR"\ud800(content )\udc00" remains)\ud800";'],
    ['unterminated raw string consumes original units to EOF', 'const char *v = R"x(\ud800😀\udc00'],
    ['block comment pieces keep content CR before LF', '/*😀\ud800\rkeep\r\n\udc00*/\r\nint x = 1;'],
    ['line comment and lone CR', '// 😀\udc00\rafter\r\nvoid f() {}'],
    ['comment close immediately after content pair', '/*example 😀*/\r\nint x;'],
    ['ordinary string with a pair and lone units', 'auto s = "a😀\ud800\\\udc00"; int x = 1;'],
    ['escaped pair in a character literal', "auto x = U'\\😀'; int y = 2;"],
    ['specialized scoped types', 'template <class T> struct A { typename T::type f(); }; using T = std::vector<int>;'],
    ['strict input with unexpected high unit', '// 😀\r\nstatic int \ud800;'],
    ['low unit after statement and repaired sibling', 'void f() { int x = 1; \udc00 x = 2; }'],
    ['missing operand keeps following declaration', '/*😀\udc00*/\r\nvoid f() { int x = ; int y = 4; }'],
    ['closed string with invalid raw delimiter fallback', 'auto v = R"bad delimiter(text)bad delimiter";'],
    ['recovery at the end of comment', 'int x; /* 😀\ud800\r\n comment'],
];

function snapshot(parser, source) {
    try {
        let depth = 0;
        const nodes = [];
        parser.parse(source).iterate({
            enter(n) { nodes.push([depth++, n.type.id, n.name, n.from, n.to]); },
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
const scratch = mkdtempSync(join(tmpdir(), 'cpp-raw-utf16-'));
try {
    const {pins, load} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    assert.equal(pins.get('@lezer/cpp').version, '1.1.6');
    assert.equal(pins.get('@codemirror/lang-cpp').version, '6.0.3');
    const {parser} = await load('@lezer/cpp');
    const {cppLanguage} = await load('@codemirror/lang-cpp');
    const {NodeProp} = await load('@lezer/common');
    const {foldNodeProp, indentNodeProp, languageDataProp} = await load('@codemirror/language');
    console.log(JSON.stringify({properties: cppLanguage.parser.nodeSet.types.map(row => [
        row.id, row.name, row.isTop, row.isError, row.isSkipped, row.isAnonymous,
        row.prop(NodeProp.group) ?? null, row.prop(NodeProp.openedBy) ?? null,
        row.prop(NodeProp.closedBy) ?? null, row.prop(NodeProp.isolate) ?? null,
        row.prop(languageDataProp) === cppLanguage.data,
        typeof row.prop(foldNodeProp) === 'function', typeof row.prop(indentNodeProp) === 'function',
    ])}));
    for (const [name, source] of cases) {
        const units = source.split('').map(ch => ch.charCodeAt(0));
        const outcomes = {};
        for (const strict of [true, false]) {
            const bare = snapshot(parser.configure({strict}), source);
            assert.deepEqual(snapshot(cppLanguage.parser.configure({strict}), source), bare, name);
            outcomes[strict ? 'strict' : 'recovering'] = bare;
        }
        assert.equal(outcomes.recovering.nodes[0][4], units.length, name);
        console.log(JSON.stringify({name, units, ...outcomes}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
