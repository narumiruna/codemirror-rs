// node --stack-size=4096 crates/parity-tests/tests/fixtures/javascript_cold_packing.mjs <offline-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the local npm archives');
const root = mkdtempSync(join(tmpdir(), 'javascript-cold-packing-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const {javascriptLanguage, jsxLanguage, typescriptLanguage, tsxLanguage} = await load('@codemirror/lang-javascript');
    function layout(tree) {
        const rows = [];
        let level = 0, maxDepth = 0;
        tree.iterate({enter(node) {
            assert(!node.type.isError);
            maxDepth = Math.max(maxDepth, level);
            rows.push([level++, node.type.id, node.name, node.from, node.to]);
        }, leave() { level--; }});
        let hash = 0xcbf29ce484222325n;
        for (const byte of Buffer.from(JSON.stringify(rows))) {
            hash = BigInt.asUintN(64, (hash ^ BigInt(byte)) * 0x100000001b3n);
        }
        return {maxDepth, nodes: rows.length, hash: hash.toString(16).padStart(16, '0')};
    }
    for (const [dialect, language] of [['js', javascriptLanguage], ['jsx', jsxLanguage], ['ts', typescriptLanguage], ['tsx', tsxLanguage]]) {
        for (const [top, depth, fill] of [['Script', 2450, 1021], ['Script', 2517, 1021], ['SingleExpression', 2517, 1021]]) {
            const value = `"${'x'.repeat(fill)}😀"`;
            const input = top === 'Script' ? '{'.repeat(depth) + '\nlet value = ' + value + ';\n' + '}'.repeat(depth) :
                '['.repeat(depth) + value + ']'.repeat(depth);
            const parser = language.parser.configure({top, strict: true});
            const tree = parser.parse(input);
            const prefix = '😀!', split = 1001, gap = '/* bad 😀 */';
            const whole = prefix + input.slice(0, split) + gap + input.slice(split) + ' extra';
            const ranged = parser.parse(whole, [], [
                {from: prefix.length, to: prefix.length + split},
                {from: prefix.length + split + gap.length, to: prefix.length + input.length + gap.length},
            ]);
            assert.equal(tree.length, input.length);
            assert.equal(ranged.length, input.length + gap.length);
            console.log(JSON.stringify({dialect, top, depth, fill, unit: layout(tree), ranged: layout(ranged)}));
        }
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
