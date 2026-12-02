// From the repository root: node crates/languages/tests/fixtures/sql_text_lines.mjs <archive directory>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from '../../../parity-tests/tests/fixtures/editor_line_offsets.mjs';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3);
const scratch = mkdtempSync(join(tmpdir(), 'sql-text-lines-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const sql = await load('@codemirror/lang-sql');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {foldable, syntaxTree} = await load('@codemirror/language');
    const {EditorState, Text} = await load('@codemirror/state');
    const head = 'SELECT 1 -- note😀\r';
    const tail = 'FROM t;';
    const cases = [
        {name: 'standard-content-cr', dialect: 'StandardSQL', lines: [head, tail], probe: head.length},
        {name: 'standard-raw-crlf', dialect: 'StandardSQL', raw: `${head}\n${tail}`},
        {name: 'mysql-hash', dialect: 'MySQL', separator: '||', lines: ['SELECT `x` # note😀\rnot_sql', 'FROM `t`;']},
        {name: 'cassandra-content-lf', dialect: 'Cassandra', lines: ['// note😀\r\nSELECT 1;', 'SELECT 2;']},
        {name: 'standard-mixed-storage', dialect: 'StandardSQL', lines: [head, ''], rawTail: '-- raw😀\r\nFROM t;'},
        {name: 'standard-recovery', dialect: 'StandardSQL', lines: ['SELECT (1; -- note😀\r', ' 2);']},
        {name: 'standard-incomplete-ddl', dialect: 'StandardSQL', lines: ['-- note😀\rignored', ''],
            rawTail: 'SELECT 1;\r\nCREATE TABLE t ('},
        {name: 'standard-fold-line-end', dialect: 'StandardSQL', lines: ["  SELECT 'left\rright',\r", '   1;']},
        {name: 'postgres-fold-window', dialect: 'PostgreSQL',
            lines: [`  SELECT '😀\r${'a'.repeat(92)}bcd'`, 'FROM t;'], windows: [[102, 105], [103, 105], [0, 102]]},
    ];
    for (const {probe, windows = [], ...entry} of cases) {
        const {lines, raw, rawTail, dialect, separator} = entry;
        let doc = raw ?? Text.of(lines);
        const extensions = [sql.sql({dialect: sql[dialect]})];
        if (separator) extensions.push(EditorState.lineSeparator.of(separator));
        const prefix = lines?.join('\n') ?? '';
        if (rawTail) doc = doc.append(Text.of(rawTail.split('\r\n')));
        const state = EditorState.create({doc, extensions});
        const projected = projectedOffsets(raw ?? rawTail ?? '');
        assert.equal(state.doc.length, prefix.length + projected.units);
        const byteAt = pos => {
            if (pos > prefix.length) return Buffer.byteLength(prefix) + projected.byteAt(pos - prefix.length);
            assert.ok(!/[\uDC00-\uDFFF]/.test(prefix[pos] ?? ''), 'expected a UTF-8 boundary');
            return Buffer.byteLength(prefix.slice(0, pos));
        };
        const tree = [];
        function visit(node, depth) {
            tree.push([node.name, byteAt(node.from), byteAt(node.to), depth]);
            for (let child = node.firstChild; child; child = child.nextSibling) visit(child, depth + 1);
        }
        visit(syntaxTree(state).topNode, 0);
        const queries = [...Array(state.doc.lines)].map((_, i) => {
            const {from, to} = state.doc.line(i + 1);
            return [from, to];
        }).concat(windows);
        const folds = queries.map(([from, to]) => {
            const fold = foldable(state, from, to);
            return [byteAt(from), byteAt(to), fold && [byteAt(fold.from), byteAt(fold.to)]];
        });
        let completion;
        if (probe !== undefined) {
            const [source] = state.languageDataAt('autocomplete', probe);
            const result = source(new CompletionContext(state, probe, true));
            completion = [byteAt(probe), result && [byteAt(result.from), result.options.length]];
        }
        console.log(JSON.stringify({...entry, tree, folds, completion}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
