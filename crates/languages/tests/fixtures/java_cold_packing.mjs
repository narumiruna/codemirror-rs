// node crates/languages/tests/fixtures/java_cold_packing.mjs <offline-archive-root>
import assert from 'node:assert/strict';
import {coldStage} from '../../../parity-tests/tests/fixtures/cold_stage.mjs';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'java-cold-packing-'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {javaLanguage} = await load('@codemirror/lang-java');
    assert.equal(pins.get('@lezer/java').version, '1.2.1');
    assert.equal(pins.get('@lezer/lr').version, '1.4.13');
    function layout(tree, project = at => at, partial = false) {
        const rows = [];
        let level = 0, maxDepth = 0;
        tree.iterate({enter(node) {
            assert(partial || !node.type.isError);
            maxDepth = Math.max(maxDepth, level);
            rows.push([level++, node.type.id, node.name, project(node.from), project(node.to), node.type.isError]);
        }, leave() { level--; }});
        let hash = 0xcbf29ce484222325n;
        for (const byte of Buffer.from(JSON.stringify(rows))) {
            hash = BigInt.asUintN(64, (hash ^ BigInt(byte)) * 0x100000001b3n);
        }
        return {maxDepth, nodes: rows.length, hash: hash.toString(16).padStart(16, '0')};
    }
    for (const top of ['Program', 'ClassContent']) for (const [depth, fill, tail, fork] of [
        [2503, 1021, ''], [2503, 1020, ''], [2499, 1021, ''], [2503, 1021, '😀猫'], [2503, 1021, '😀猫', 'void m(){ A<B> c; } '],
    ]) {
        const body = (fork ?? '') + 'Object f(){ return ' + '('.repeat(depth) + '"' + 'x'.repeat(fill) + tail +
            '"' + ')'.repeat(depth) + '; }';
        const input = top === 'Program' ? 'class C {' + body + '}' : body;
        const parser = javaLanguage.parser.configure({top, strict: true});
        const tree = parser.parse(input);
        assert.equal(tree.length, input.length);
        const from = 'x😀 '.length, split = 1001, gap = '} 😀 !';
        const whole = 'x😀 ' + input.slice(0, split) + gap + input.slice(split) + ' trailing';
        const ranges = [{from, to: from + split}, {from: from + split + gap.length, to: from + input.length + gap.length}];
        const rangedTree = parser.parse(whole, [], ranges);
        assert.equal(rangedTree.length, input.length + gap.length);
        const byte = layout(tree, at => {
            const prev = input.charCodeAt(at - 1), next = input.charCodeAt(at);
            assert(!(prev >= 0xd800 && prev <= 0xdbff && next >= 0xdc00 && next <= 0xdfff), 'node splits scalar');
            return Buffer.byteLength(input.slice(0, at));
        });
        const staged = coldStage(parser, input, whole, ranges, layout, !!fork);
        console.log(JSON.stringify({top, depth, fill, tail, fork, staged, ...layout(tree), byte, ranged: layout(rangedTree)}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
