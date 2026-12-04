// node did_change_utf16.mjs <local npm archives>
import assert from 'node:assert/strict';
import {appendFileSync, existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'lsp-content-changes-unit-'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
try {
    const {pins, install, load} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    assert.equal(pins.get('@codemirror/lsp-client').version, '6.3.1');
    const {url} = install('@codemirror/lsp-client');
    appendFileSync(url, '\nexport {contentChangesFor};\n');
    const {contentChangesFor} = await import(url);
    const {ChangeSet, Text} = await load('@codemirror/state');
    const doc = ['a\r\n😀\ud800z', '\udc00X', ''];
    function capture(name, lines, tail, mode, specs) {
        const before = Text.of(lines.map((line, index) => index === lines.length - 1 ? line + 'x'.repeat(tail) : line));
        const changes = ChangeSet.of(specs.map(([from, to, insert]) => ({from, to, insert: Text.of(insert)})), before.length);
        const after = changes.apply(before);
        const events = mode === 'none' || changes.empty ? [] : contentChangesFor({doc: after}, before, changes, mode === 'incremental');
        const projection = events.map(event => ({range: event.range ?? null, text: units(event.text)}));
        console.log(JSON.stringify({name, lines: lines.map(units), tail, mode,
            edits: specs.map(([from, to, insert]) => [from, to, insert.map(units)]), length: after.length, events: projection}));
        return projection;
    }
    assert.equal(capture('small result', [''], 1024, 'incremental', [[0, 1, ['']]])[0].range, null);
    assert.deepEqual(capture('exact threshold', [''], 1023, 'incremental', [[1023, 1023, ['\ud800']]])[0], {
        range: {start: {line: 0, character: 1023}, end: {line: 0, character: 1023}}, text: [0xd800],
    });
    const changes = [[4, 5, ['\udc00']], [5, 6, ['\r\n', '\ud800']], [7, 9, ['Q\n']]];
    assert.deepEqual(capture('adjacent plus disjoint', doc, 1100, 'incremental', changes), [
        {range: {start: {line: 0, character: 7}, end: {line: 1, character: 1}}, text: [81, 10]},
        {range: {start: {line: 0, character: 4}, end: {line: 0, character: 6}}, text: [0xdc00, 13, 10, 10, 0xd800]},
    ]);
    capture('forced full', doc, 1100, 'full', changes);
    capture('disabled', doc, 1100, 'none', changes);
    capture('no edit', doc, 1100, 'incremental', []);
    capture('insert at stored break', ['ab', '\ud800', ''], 1100, 'incremental', [[2, 2, ['\udc00', '']]]);
    capture('replace final content', doc, 1100, 'incremental', [[1109, 1111, ['\udc00']]]);
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
