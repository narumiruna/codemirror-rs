// node crates/parity-tests/tests/fixtures/unit_active_lines.mjs <local-archive-root>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'unit-active-lines-'));
try {
    const {pins, load} = pinnedModules(archives, scratch);
    assert.equal(pins.get('@codemirror/view').version, '6.44.0');
    for (const {name, version} of pins.values()) {
        assert(existsSync(join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`)),
            `missing offline archive: ${name}`);
    }
    const {EditorState, EditorSelection: S, Compartment, Text} = await load('@codemirror/state');
    const {gutterLineClass, highlightActiveLine, highlightActiveLineGutter} = await load('@codemirror/view');
    const linePlugin = highlightActiveLine();
    const units = s => Array.from({length:s.length}, (_, i) => s.charCodeAt(i));
    const ranges = set => {
        const result = [];
        for (let it = set.iter(); it.value; it.next()) {
            result.push([it.from, it.to, it.value.elementClass ?? it.value.spec.class]);
        }
        return result;
    };
    const extension = mode => [mode & 1 ? linePlugin : [], mode & 2 ? highlightActiveLineGutter() : []];
    for (const [name, lines, selection, block] of [
        ['selection heads in shared visual blocks', ['a😀b\n', '\ud800X', '', 'tail\r'], [[1,3],[7,7],[10,14]], [0,9]],
        ['deduplicate heads inside one stored line', ['😀abc', 'e\r\nf'], [[2,0],[2,2],[4,5],[7,7]], null],
        ['empty final line has its own gutter row', ['a',''], [[0,0],[2,2]], [0,2]],
    ]) {
        const config = new Compartment();
        const before = EditorState.create({doc: Text.of(lines), selection: S.create(selection.map(([a,h]) => S.range(a,h))),
            extensions: [EditorState.allowMultipleSelections.of(true), EditorState.lineSeparator.of('||'), config.of(extension(3))]});
        function capture(state, mode, useBlock) {
            const view = {state, lineBlockAt(head) {
                return {from: useBlock && block && head >= block[0] && head <= block[1] ? block[0] : state.doc.lineAt(head).from};
            }};
            return {mode, useBlock, lines: mode & 1 ? ranges(linePlugin.create(view).decorations) : [],
                gutters: state.facet(gutterLineClass).flatMap(ranges)};
        }
        const steps = [capture(before, 3, true), capture(before, 3, false)];
        for (const mode of [1,2,0]) {
            const state = before.update({effects: config.reconfigure(extension(mode))}).state;
            steps.push(capture(state, mode, true));
        }
        steps.push(capture(before, 3, true));
        console.log(JSON.stringify({name, lines:lines.map(units), selection, block, steps}));
    }
} finally {
    rmSync(scratch, {recursive:true, force:true});
}
