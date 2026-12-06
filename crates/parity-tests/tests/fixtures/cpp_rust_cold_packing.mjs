// node --stack-size=4096 crates/parity-tests/tests/fixtures/cpp_rust_cold_packing.mjs <offline-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the local npm archives');
const root = mkdtempSync(join(tmpdir(), 'cpp-rust-cold-packing-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const {cppLanguage} = await load('@codemirror/lang-cpp');
    const {rustLanguage} = await load('@codemirror/lang-rust');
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
    for (const [lang, language] of [['cpp', cppLanguage], ['rust', rustLanguage]])
    for (const [depth, fill, tail] of [[2480, 1021, ''], [2522, 1021, ''], [2522, 1021, '😀猫']]) {
        const value = '"' + 'x'.repeat(fill) + tail + '"';
        const source = lang === 'cpp' ? 'static_assert(' + '!'.repeat(depth) + value + ');' :
            'fn f() {' + '{'.repeat(depth) + `let v = ${value};` + '}'.repeat(depth + 1);
        const parser = language.parser.configure({strict: true});
        const tree = parser.parse(source);
        const prefixGap = '😀!', split = 901, gap = 'bad 😀 gap';
        const whole = prefixGap + source.slice(0, split) + gap + source.slice(split) + ' trailing';
        const ranged = parser.parse(whole, [], [
            {from: prefixGap.length, to: prefixGap.length + split},
            {from: prefixGap.length + split + gap.length, to: prefixGap.length + source.length + gap.length},
        ]);
        assert.equal(tree.length, source.length);
        assert.equal(ranged.length, source.length + gap.length);
        console.log(JSON.stringify({lang, depth, fill, tail, unit: layout(tree),
            byte: layout(tree, at => Buffer.byteLength(source.slice(0, at))), ranged: layout(ranged)}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
