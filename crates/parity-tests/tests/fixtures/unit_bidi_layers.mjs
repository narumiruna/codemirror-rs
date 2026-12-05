// node crates/parity-tests/tests/fixtures/unit_bidi_layers.mjs <local-archive-root>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {registerHooks} from 'node:module';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'unit-bidi-layers-'));
try {
    const {pins, install, load} = pinnedModules(archives, scratch);
    assert.equal(pins.get('@codemirror/view').version, '6.44.0');
    for (const {name, version} of pins.values()) {
        assert(existsSync(join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`)),
            `missing offline archive: ${name}`);
    }
    const viewUrl = install('@codemirror/view').url.href;
    const hook = registerHooks({
        load(url, context, nextLoad) {
            const loaded = nextLoad(url, context);
            if (url.split('?')[0] !== viewUrl) return loaded;
            const source = loaded.source.toString();
            const before = 'return resolveIsolates(line.text, result);';
            assert.equal(source.split(before).length, 2);
            // Capture the actual RangeSet walk before the pin resolves auto direction.
            return {...loaded, source: 'let capturedIsolates;\n' + source.replace(before,
                'capturedIsolates = structuredClone(result); ' + before) +
                '\nexport {capturedIsolates};\n'};
        },
    });
    try {
        const {EditorState, Prec, Text} = await load('@codemirror/state');
        const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
        const encode = tree => tree.map(({from, to, direction, inner}) => [from, to, direction ?? null, encode(inner)]);
        for (const [name, lines, layers] of [
            ['crossing layers at pair interiors and stored breaks', ['א😀b', 'בא!', '', '😀x'], [
                [[0, 7, null, true], [8, 12, 1, false]],
                [[2, 10, 0, false], [3, 4, 1, true]],
            ]],
            ['literal line endings and auto excluding nested marks', ['!א😀.\r\nx', '\ud800あ\udc00'], [
                [[0, 8, null, false], [1, 2, 1, true]],
                [[3, 5, 0, false], [9, 11, null, true]],
            ]],
            ['same start and adjacent equal direction', ['aאbגד'], [
                [[0, 5, 0, true], [1, 3, 1, false]],
                [[0, 3, 1, true], [3, 5, 1, true]],
            ]],
        ]) {
            const steps = [];
            for (const swap of [false, true]) for (let n = 1; n <= lines.length; n++) {
                // Use fresh module scratch and cache for this line, as the Rust API does.
                const mod = await import(`${viewUrl}?line=${steps.length}&case=${steps.length + name.length}`);
                const {Decoration, EditorView} = mod;
                const effects = layers.map(layer => EditorView.bidiIsolatedRanges.of(Decoration.set(layer.map(
                    ([from, to, bidiIsolate, inclusive]) => Decoration.mark({class:'x', bidiIsolate, inclusive}).range(from, to)), true)));
                const state = EditorState.create({doc: Text.of(lines),
                    extensions: swap ? [effects[0], Prec.high(effects[1])] : effects});
                const dir = n % 2;
                const view = {state, textDirectionAt: () => dir, bidiCache: []};
                const line = state.doc.line(n);
                const spans = EditorView.prototype.bidiSpans.call(view, line).map(s => [s.from, s.to, s.level]);
                steps.push({n, swap, dir, isolates:encode(mod.capturedIsolates ?? []), spans});
            }
            console.log(JSON.stringify({name, lines:lines.map(units), layers, steps}));
        }
    } finally {
        hook.deregister();
    }
} finally {
    rmSync(scratch, {recursive:true, force:true});
}
