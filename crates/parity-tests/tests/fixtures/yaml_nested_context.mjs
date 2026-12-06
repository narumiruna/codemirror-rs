// node crates/parity-tests/tests/fixtures/yaml_nested_context.mjs <offline-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the local npm archives');
const root = mkdtempSync(join(tmpdir(), 'yaml-nested-context-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const {yamlLanguage} = await load('@codemirror/lang-yaml');
    const parser = yamlLanguage.parser.configure({strict: true});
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
    for (const [kind, depth] of [['sequence', 255], ['sequence', 257], ['sequence', 300], ['mapping', 278]]) {
        const input = 'root: ' + (kind === 'sequence' ? '['.repeat(depth) : '{item: '.repeat(depth)) +
            '"😀"' + (kind === 'sequence' ? ']'.repeat(depth) : '}'.repeat(depth)) + '\nnext: ok';
        const start = '😀!'.length, split = 101, gap = 'not YAML 😀';
        const source = '😀!' + input.slice(0, split) + gap + input.slice(split) + ' trailing';
        const ranges = [{from: start, to: start + split},
            {from: start + split + gap.length, to: start + input.length + gap.length}];
        const tree = parser.parse(input);
        const missingClose = input.indexOf('\n');
        let errorAt;
        try {
            parser.parse(input.slice(0, missingClose - 1) + input.slice(missingClose));
            assert.fail('expected missing flow closer to fail');
        } catch (error) {
            const pos = /^No parse at (\d+)$/.exec(error.message);
            assert.ok(pos, error.message);
            errorAt = +pos[1];
        }
        console.log(JSON.stringify({kind, depth, unit: layout(tree),
            byte: layout(tree, at => Buffer.byteLength(input.slice(0, at))),
            ranged: layout(parser.parse(source, [], ranges)), errorAt}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
