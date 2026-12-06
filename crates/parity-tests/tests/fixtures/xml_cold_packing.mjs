// node --stack-size=4096 crates/parity-tests/tests/fixtures/xml_cold_packing.mjs <offline-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the local npm archives');
const root = mkdtempSync(join(tmpdir(), 'xml-cold-packing-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const {xmlLanguage} = await load('@codemirror/lang-xml');
    const parser = xmlLanguage.parser.configure({strict: true});
    function layout(tree, project = at => at) {
        const rows = [];
        let level = 0, maxDepth = 0;
        tree.iterate({enter(node) {
            assert(!node.type.isError);
            maxDepth = Math.max(maxDepth, level);
            rows.push([level++, node.type.id, node.name, project(node.from), project(node.to)]);
        }, leave() { level--; }});
        let hash = 0xcbf29ce484222325n;
        for (const byte of Buffer.from(JSON.stringify(rows))) {
            hash = BigInt.asUintN(64, (hash ^ BigInt(byte)) * 0x100000001b3n);
        }
        return {maxDepth, nodes: rows.length, hash: hash.toString(16).padStart(16, '0')};
    }
    for (const [depth, fill, tail] of [[2499, 1, ''], [2520, 1017, ''], [2520, 1017, '😀猫'], [2520, 5, 'tail']]) {
        const input = '<a>'.repeat(depth) + '<b p="' + 'x'.repeat(fill) + tail + '"/>' + '</a>'.repeat(depth);
        const origin = '😀!'.length, split = 1001, gap = 'bad 😀 tag';
        const whole = '😀!' + input.slice(0, split) + gap + input.slice(split) + ' extra';
        const tree = parser.parse(input);
        const ranged = parser.parse(whole, [], [
            {from: origin, to: origin + split},
            {from: origin + split + gap.length, to: origin + input.length + gap.length},
        ]);
        assert.equal(tree.length, input.length);
        assert.equal(ranged.length, input.length + gap.length);
        const byte = layout(tree, at => Buffer.byteLength(input.slice(0, at)));
        console.log(JSON.stringify({depth, fill, tail, unit: layout(tree), byte, ranged: layout(ranged)}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
