// node --stack-size=4096 go_deep_calls.mjs <offline-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const dir = mkdtempSync(join(tmpdir(), 'go-deep-calls-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), dir, {offline:true});
    const {goLanguage} = await load('@codemirror/lang-go');
    function layout(tree) {
        const rows = [];
        let level = 0, maxDepth = 0;
        tree.iterate({enter(n) {
            maxDepth = Math.max(maxDepth, level);
            rows.push([level++, n.type.id, n.name, n.from, n.to]);
        }, leave() { level--; }});
        let hash = 0xcbf29ce484222325n;
        for (const byte of Buffer.from(JSON.stringify(rows))) hash = BigInt.asUintN(64, (hash ^ BigInt(byte)) * 0x100000001b3n);
        return {maxDepth, nodes: rows.length, hash: hash.toString(16).padStart(16,'0')};
    }
    function packed(tree) {
        let hash = 2166136261;
        tree.iterate({enter(n) { hash = Math.imul(hash ^ Number(!n.tree), 16777619) >>> 0; }});
        return hash;
    }
    function strictOffset(parse) {
        try { parse(); } catch (error) {
            const match = /^No parse at (\d+)$/.exec(error.message);
            assert(match, error.message);
            return Number(match[1]);
        }
        assert.fail('expected a strict failure');
    }
    for (const [depth, stem, arg] of [
        ...[64, 128, 256, 512, 1024].map(n => [n, 'f[T](', '0']),
        [60, 'f[T,U](', 'x'], ...[4, 64, 256].map(n => [n, 'f[T](', 'x.']),
    ]) {
        const source = 'var v=' + stem.repeat(depth) + arg + ')'.repeat(depth) + '\n';
        const split = 6 + stem.length * Math.floor(depth / 2);
        const input = '> ' + source.slice(0, split) + '> ' + source.slice(split);
        const ranges = [{from:2, to:2+split}, {from:4+split, to:input.length}];
        const p = goLanguage.parser;
        const trees = [p.parse(source), p.parse(input, [], ranges)];
        const [full, ranged] = trees.map(layout);
        const strict = p.configure({strict: true});
        let offsets;
        if (arg.endsWith('.')) {
            offsets = [strictOffset(() => strict.parse(source)), strictOffset(() => strict.parse(input, [], ranges))];
        } else {
            assert.deepEqual(layout(strict.parse(source)), full);
            assert.deepEqual(layout(strict.parse(input, [], ranges)), ranged);
        }
        console.log(JSON.stringify({depth, stem, arg, split, full, ranged, buffers: trees.map(packed), offsets}));
    }
} finally { rmSync(dir, {recursive:true, force:true}); }
