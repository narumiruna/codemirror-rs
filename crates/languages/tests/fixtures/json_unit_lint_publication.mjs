// Node 26.10.0. Run from the repository root:
// node crates/languages/tests/fixtures/json_unit_lint_publication.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'codemirror-json-unit-lint.'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState, Text} = await load('@codemirror/state');
    const {jsonParseLinter} = await load('@codemirror/lang-json');
    const {setDiagnostics, forEachDiagnostic, diagnosticCount, lintGutter} = await load('@codemirror/lint');
    const create = (lines, extensions = []) => EditorState.create({doc: Text.of(lines), extensions});
    const lint = jsonParseLinter();
    const scan = state => lint({state});
    const put = (state, rows) => state.update(setDiagnostics(state, rows)).state;
    const source = row => row && {...row, message: units(row.message)};
    function points(state, raw) {
        const result = [];
        forEachDiagnostic(state, (row, from, to) => {
            assert.equal(row, raw);
            result.push([from, to, row.from, row.to]);
        });
        return result;
    }
    function step(state, raw, name, expected, operation = {}) {
        const located = points(state, raw);
        assert.deepEqual(located, expected == null ? [] : [[expected, expected, raw.from, raw.to]]);
        assert.equal(diagnosticCount(state), located.length);
        return {name, ...operation, located, units: units(state.doc.toString())};
    }
    function edit(state, edits) {
        return state.update({changes: edits.map(([from, to, insert]) => ({from, to, insert}))}).state;
    }
    const lines = ['\ud800at position 16\ud83d\ude00'];
    const start = create(lines);
    assert.equal(start.doc.toString().charCodeAt(16), 0xde00);
    const [raw] = scan(start);
    assert.deepEqual([raw.from, raw.to, raw.severity], [16, 16, 'error']);
    assert.deepEqual(units(raw.message),
        units(`Unexpected token '\ud800', "${lines[0]}" is not valid JSON`));
    const steps = [step(start, raw, 'not published', null)];
    let state = put(start, [raw]);
    steps.push(step(state, raw, 'publish before low half', 16, {publish: true}));
    const advance = (name, edits, expected, fork = false) => {
        const next = edit(state, edits);
        steps.push(step(next, raw, name, expected, {
            edits: edits.map(([from, to, insert]) => [from, to, units(insert)]), fork,
        }));
        if (!fork) state = next;
    };
    advance('delete across point', [[15, 17, '']], null, true);
    advance('insert stored break at start', [[0, 0, '\n']], 17);
    advance('insert at point', [[17, 17, '!']], 17);
    advance('repair without clearing', [[1, 1, '"'], [state.doc.length, state.doc.length, '"']], 18);
    const repaired = scan(state);
    assert.deepEqual(repaired, []);
    steps.push(step(put(state, repaired), raw, 'explicit clear', null, {publish: true}));
    console.log(JSON.stringify({name: 'witness', lines: lines.map(units), raw: source(raw), steps}));

    for (const [name, lines, expected] of [
        ['EOF', ['?at position 999999'], 19],
        ['content LF and stored break', ['\n', 'at line 2 column 1'], 2],
    ]) {
        const start = create(lines);
        const [raw] = scan(start);
        const steps = [step(put(start, [raw]), raw, 'publish', expected, {publish: true})];
        console.log(JSON.stringify({name, lines: lines.map(units), raw: source(raw), steps}));
    }

    const negative = ['?at line 1 column 0'];
    const neg = create(negative), [invalid] = scan(neg);
    assert.deepEqual([invalid.from, invalid.to], [-1, -1]);
    const body = put(neg, [invalid]);
    const count = diagnosticCount(body), located = points(body, invalid);
    assert.equal(count, 1);
    assert.deepEqual(located, []);
    assert.throws(() => put(create(negative, lintGutter()), [invalid]), RangeError);
    console.log(JSON.stringify({name: 'negative', lines: negative.map(units), raw: source(invalid),
        pin: {count, located, gutterError: 'RangeError'}}));

    const missing = ['?at line 2 column 1'];
    assert.throws(() => scan(create(missing)), RangeError);
    console.log(JSON.stringify({name: 'missing line', lines: missing.map(units), error: 'RangeError'}));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
