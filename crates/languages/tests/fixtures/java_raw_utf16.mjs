// Run with Node and a directory of local SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'usage: node java_raw_utf16.mjs <archive directory>');
const scratch = mkdtempSync(join(tmpdir(), 'java-raw-utf16.'));
try {
    const archives = resolve(process.argv[2]);
    const {load, pins} = pinnedModules(archives, scratch, {offline: true});
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    const {javaLanguage} = await load('@codemirror/lang-java');
    const {parser} = await load('@lezer/java');
    const {NodeProp} = await load('@lezer/common');
    const {defineLanguageFacet, languageDataProp} = await load('@codemirror/language');
    const {EditorState} = await load('@codemirror/state');
    const units = source => source.split('').map(ch => ch.charCodeAt(0));
    const emit = row => console.log(JSON.stringify(row));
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
    const marker = new NodeProp(), alternate = defineLanguageFacet({probe: true});
    const stock = javaLanguage.parser.nodeSet.types;
    for (const top of ['Program', 'ClassContent']) {
        const raw = parser.configure({top});
        const base = javaLanguage.configure({top});
        const marked = base.configure({props: [
            marker.add(t => t.name === top ? 7 : t.name === 'Identifier' ? 8 : undefined),
            languageDataProp.add(t => t.name === top ? alternate : undefined),
        ]});
        assert.equal(marked.data, javaLanguage.data);
        const ids = marked.parser.nodeSet.types.filter(t => t !== stock[t.id]).map(t => t.id);
        assert.deepEqual(ids, stock.filter(t => [top, 'Identifier'].includes(t.name)).map(t => t.id));
        const root = marked.parser.parse('').topNode.type;
        assert.equal(root.name, top);
        assert.equal(root.prop(languageDataProp), alternate);
        assert.equal(raw.parse('').topNode.type.prop(languageDataProp), undefined);
        assert.equal(base.parser.parse('').topNode.type.prop(languageDataProp), javaLanguage.data);
        emit({top, props: ids.map(id => [id, marked.parser.nodeSet.types[id].prop(marker)])});

        const wrap = content => top === 'Program' ? `class A { ${content} }` : content;
        const generic = (depth, closer) => wrap(`void m() { ${'A<'.repeat(depth)}B${closer.repeat(depth)} x; }`);
        function outcomes(source) {
            const result = {};
            for (const strict of [true, false]) {
                const row = snapshot(raw.configure({strict}), source);
                for (const lang of [base, marked]) {
                    assert.deepEqual(snapshot(lang.configure({strict}).parser, source), row, top);
                }
                result[strict ? 'strict' : 'recovering'] = row;
            }
            return result;
        }
        for (const [name, source, valid, line] of [
            ['empty', '', true],
            ['specializer and supplementary tokens', wrap('/* 😀 */ int classé = 1; String s = "😀"; char c = \'😀\';'), true],
            ['supplementary identifier', wrap('int café𐐀 = 1;'), true],
            ['unpaired high in identifier', wrap('int a\uD800b; int ok;'), false],
            ['unpaired low in identifier', wrap('int a\uDC00b; int ok;'), false],
            ['unpaired low ends line comment', '// 😀\uDC00\r\n' + wrap('int x;'), false],
            ['recovered token after pair', '// 😀\r\n' + wrap('int x = @; int y = 1;'), false],
            ['EOF after pair', (top === 'Program' ? 'class A { int x = 1;' : 'int x = 1') + ' // 😀', false],
            ['mixed raw endings', '// 😀\rignored\r\n' + wrap('String s = """\r\n😀\rmore\n""";\rint y;'), true],
            ['default line endings', '// 😀\r' + wrap('int x = ;') + '\r\n' + wrap('int y;'), false, {separator: null}],
            ['explicit CRLF retains CR in comment', '// 😀\r' + wrap('int x = ;') + '\r\n' + wrap('int y;'), true, {separator: '\r\n'}],
            ['explicit LF retains CR in comment', '// 😀\r' + wrap('int x = ;') + '\r\n' + wrap('int y;'), true, {separator: '\n'}],
            ['custom break with content CRLF', '// 😀\r\n// note\rhidden|' + wrap('int y;'), true, {separator: '|'}],
            ['type versus expression', '// 😀\r\n' + wrap('void m() { A<B> x; x = a < b ? c : d; }'), true],
            ['spaced generic ambiguity', '// 😀\r\n' + generic(16, ' >'), true],
            ['adjacent generic ambiguity', '// 😀\r\n' + generic(12, '>'), false],
        ]) {
            const doc = line && EditorState.create({doc: source, extensions: line.separator == null
                ? [] : EditorState.lineSeparator.of(line.separator)}).doc;
            const input = doc ? doc.toString() : source;
            const parsed = outcomes(input);
            assert.equal('nodes' in parsed.strict, valid, `${top}: ${name}`);
            if (valid) assert.deepEqual(parsed.strict, parsed.recovering, `${top}: ${name}`);
            else assert.ok(parsed.recovering.nodes.some(row => row[5]), `${top}: ${name}`);
            emit({top, name, units: units(source), ...(doc && {
                line: {separator: line.separator, count: doc.lines, units: units(input)},
            }), ...parsed});
        }
        const depth = 512, source = generic(depth, ' >');
        const {strict, recovering} = outcomes(source);
        assert.deepEqual(strict, recovering);
        emit({top, budget: {depth, end: source.length, count: strict.nodes.length}});

        for (const depth of [768, 1500]) {
            // At depth 1500 the normal frontier must shed stale alternatives
            // before the stack cut. Keep a non-ASCII prefix to check unit offsets.
            const prefix = depth === 1500 ? '/* 😀 */\n' : '';
            const method = `void f() { ${'A<'.repeat(depth)}B${'>'.repeat(depth)} x; }`;
            const adjacent = prefix + (top === 'Program' ? `class C {\n${method}\n}` : method);
            const eof = outcomes(adjacent);
            const nodes = eof.recovering.nodes;
            const errors = nodes.filter(node => node[5]);
            emit({top, eofRecovery: {depth, ...(prefix && {prefix}), strict: eof.strict,
                firstChild: nodes[prefix ? 2 : 1], count: nodes.length, errorCount: errors.length,
                firstError: errors[0], lastError: errors.at(-1)}});
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
