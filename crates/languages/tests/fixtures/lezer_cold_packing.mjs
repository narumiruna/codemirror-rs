// node crates/languages/tests/fixtures/lezer_cold_packing.mjs <offline-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'lezer-cold-packing-'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {lezerLanguage} = await load('@codemirror/lang-lezer');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {IterMode, NodeProp} = await load('@lezer/common');
    assert.equal(pins.get('@lezer/lr').version, '1.4.13');
    assert.equal(pins.get('@lezer/common').version, '1.5.7');
    const language = lezerLanguage.configure({strict: true});
    const mixed = markdown({codeLanguages: () => language}).language.parser;
    function layout(tree, project = at => at) {
        const rows = [];
        let level = 0, maxDepth = 0;
        tree.iterate({enter(node) {
            assert(!node.type.isError);
            maxDepth = Math.max(maxDepth, level);
            rows.push([level++, node.type.id, node.name, project(node.from), project(node.to), false]);
        }, leave() { level--; }});
        let hash = 0xcbf29ce484222325n;
        for (const byte of Buffer.from(JSON.stringify(rows))) {
            hash = BigInt.asUintN(64, (hash ^ BigInt(byte)) * 0x100000001b3n);
        }
        return {maxDepth, nodes: rows.length, hash: hash.toString(16).padStart(16, '0')};
    }
    for (const [depth, fill, extra] of [
        [2503, 1021, []],
        [2503, 1020, []],
        [2499, 1021, []],
        [2503, 1021, [0xd83d, 0xde00, 0x732b]],
        [2503, 1021, [0xd83d, 0xde00, 92, 0xd800]],
    ]) {
        const input = '@top Program { ' + '('.repeat(depth) + '"' + 'x'.repeat(fill) +
            String.fromCharCode(...extra) + '"' + ')'.repeat(depth) + ' }';
        const tree = language.parser.parse(input);
        assert.equal(tree.length, input.length);
        const lines = ['prefix', '', '> ```lezer', '> ' + input.slice(0, 1015),
            '> ' + input.slice(1015, -1002), '> ' + input.slice(-1002), '> ```'];
        const outer = mixed.parse(lines.join('\n'));
        let ranged;
        outer.iterate({mode: IterMode.IgnoreMounts, enter(node) {
            if (node.name !== 'FencedCode') return;
            assert.equal(ranged, undefined);
            const mount = node.tree.prop(NodeProp.mounted);
            ranged = {len: mount.tree.length,
                ranges: mount.overlay.map(({from, to}) => [node.from + from, node.from + to]),
                ...layout(mount.tree)};
        }});
        assert.equal(ranged.ranges.length, 3);
        const byte = input.isWellFormed() ? layout(tree, at => {
            const prev = input.charCodeAt(at - 1), next = input.charCodeAt(at);
            assert(!(prev >= 0xd800 && prev <= 0xdbff && next >= 0xdc00 && next <= 0xdfff), 'node splits scalar');
            return Buffer.byteLength(input.slice(0, at));
        }) : null;
        console.log(JSON.stringify({depth, fill, extra, ...layout(tree), ranged, byte}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
