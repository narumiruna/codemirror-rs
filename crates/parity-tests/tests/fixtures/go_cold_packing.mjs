// node --stack-size=4096 crates/parity-tests/tests/fixtures/go_cold_packing.mjs <offline-archive-root>
import assert from 'node:assert/strict';
import {coldStage} from './cold_stage.mjs';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the offline npm archives');
const root = mkdtempSync(join(tmpdir(), 'go-cold-packing-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const {goLanguage} = await load('@codemirror/lang-go');
    const parser = goLanguage.parser.configure({strict: true});
    function layout(tree, project = at => at, partial = false) {
        const rows = [];
        let level = 0, maxDepth = 0;
        tree.iterate({enter(node) {
            assert(partial || !node.type.isError);
            maxDepth = Math.max(maxDepth, level);
            rows.push([level++, node.type.id, node.name, project(node.from), project(node.to)]);
        }, leave() { level--; }});
        let hash = 0xcbf29ce484222325n;
        for (const byte of Buffer.from(JSON.stringify(rows))) {
            hash = BigInt.asUintN(64, (hash ^ BigInt(byte)) * 0x100000001b3n);
        }
        return {maxDepth, nodes: rows.length, hash: hash.toString(16).padStart(16, '0')};
    }
    for (const [depth, fill, tail, fork] of [[2480, 1021, ''], [2525, 1021, ''], [2525, 1021, '😀猫'],
        [2525, 1021, '😀猫', 'var first = f[T](0)\n']]) {
        const source = 'package p\n' + (fork ?? '') + 'var result = ' + '!'.repeat(depth) + '"' + 'x'.repeat(fill) + tail + '"\nvar next = 0\n';
        const prefix = '😀!', split = 901, gap = 'bad 😀 gap';
        const full = prefix + source.slice(0, split) + gap + source.slice(split) + ' trailing';
        const tree = parser.parse(source);
        const ranges = [
            {from: prefix.length, to: prefix.length + split},
            {from: prefix.length + split + gap.length, to: prefix.length + source.length + gap.length},
        ];
        const ranged = parser.parse(full, [], ranges);
        assert.equal(tree.length, source.length);
        assert.equal(ranged.length, source.length + gap.length);
        const staged = coldStage(parser, source, full, ranges, layout, !!fork);
        console.log(JSON.stringify({depth, fill, tail, fork, staged, unit: layout(tree),
            byte: layout(tree, at => Buffer.byteLength(source.slice(0, at))), ranged: layout(ranged)}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
