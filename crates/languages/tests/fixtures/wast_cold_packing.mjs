// node crates/languages/tests/fixtures/wast_cold_packing.mjs <offline archive root> [--markdown]
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert(process.argv.length === 3 || process.argv[3] === '--markdown', 'provide the local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'wast-cold-packing-'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {wastLanguage} = await load('@codemirror/lang-wast');
    assert.equal(pins.get('@codemirror/lang-wast').version, '6.0.2');
    assert.equal(pins.get('@lezer/lr').version, '1.4.13');
    assert.equal(pins.get('@lezer/common').version, '1.5.7');
    const parser = wastLanguage.parser.configure({strict: true});

    function fingerprint(tree, project = at => at, partial = false) {
        const rows = [];
        let depth = 0, maxDepth = 0;
        tree.iterate({
            enter(node) {
                assert(partial || !node.type.isError);
                maxDepth = Math.max(maxDepth, depth);
                rows.push([depth++, node.type.id, project(node.from), project(node.to)]);
            },
            leave() { depth--; },
        });
        let hash = 0xcbf29ce484222325n;
        for (const byte of Buffer.from(JSON.stringify(rows)))
            hash = BigInt.asUintN(64, (hash ^ BigInt(byte)) * 0x100000001b3n);
        return {max_depth: maxDepth, nodes: rows.length, hash: hash.toString(16).padStart(16, '0')};
    }

    if (process.argv[3] === '--markdown') {
        const {markdown} = await load('@codemirror/lang-markdown');
        const {IterMode, NodeProp, TreeFragment} = await load('@lezer/common');
        const strict = wastLanguage.configure({strict: true});
        const mixed = markdown({codeLanguages: () => strict}).language.parser;
        for (const [name, depth, quoted, breaks] of [
            ['contiguous deep fence', 2503, false, false],
            ['disjoint deep quote fence', 2503, true, true],
            ['below depth limit in a quote', 2499, true, true],
        ]) {
            const atom = '"' + 'x'.repeat(1021) + '😀\\\ud800' + '"';
            const opens = '('.repeat(depth), closes = ')'.repeat(depth);
            const body = breaks ? [opens.slice(0, 1000), opens.slice(1000) + atom + closes.slice(0, 1000), closes.slice(1000)]
                : [opens + atom + closes];
            const fence = ['```wast', ...body, '```'];
            const lines = ['prefix', '', ...(quoted ? fence.map(line => '> ' + line) : fence)];
            const doc = lines.join('\n');
            function mounted(tree, partial = false) {
                let result;
                tree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
                    if (node.name !== 'FencedCode') return;
                    assert.equal(result, undefined);
                    const mount = node.tree.prop(NodeProp.mounted);
                    result = {len: mount.tree.length,
                        ranges: mount.overlay.map(({from, to}) => [node.from + from, node.from + to]),
                        ...fingerprint(mount.tree, at => at, partial)};
                }});
                return result;
            }
            const cold = mounted(mixed.parse(doc));
            assert.equal(cold.ranges.length, body.length);
            const job = mixed.startParse(doc);
            job.stopAt(3000);
            let prefix;
            while (!(prefix = job.advance())) {}
            const initial = mounted(prefix, true);
            assert(initial.len < cold.len);
            const idle = mounted(mixed.parse(doc, TreeFragment.addTree(prefix, [], true)));
            console.log(JSON.stringify({name, depth, quoted, breaks, ...cold, initial, idle}));
        }
    } else for (const [name, nesting, fill, extra] of [
        ['flattens beyond the build depth', 2503, 1021, []],
        ['near the 1024-unit buffer boundary', 2503, 1020, []],
        ['below the build depth limit', 2499, 1021, []],
        ['wide literal with valid UTF-8', 2503, 1021, [0xd83d, 0xde00, 0x732b]],
        ['wide literal with exact units', 2503, 1021, [0xd83d, 0xde00, 92, 0xd800]],
    ]) {
        const source = '('.repeat(nesting) + '"' + 'x'.repeat(fill)
            + String.fromCharCode(...extra) + '"' + ')'.repeat(nesting);
        const tree = parser.parse(source);
        assert.equal(tree.length, source.length);
        const partial = parser.startParse(source);
        partial.stopAt(source.length - 1);
        let prefix;
        while (!(prefix = partial.advance())) {}
        assert.deepEqual(fingerprint(prefix), fingerprint(tree));
        const byte_hash = source.isWellFormed() ? fingerprint(tree, at => {
            const prev = source.charCodeAt(at - 1), next = source.charCodeAt(at);
            assert(!(prev >= 0xd800 && prev <= 0xdbff && next >= 0xdc00 && next <= 0xdfff), 'node splits scalar');
            return Buffer.byteLength(source.slice(0, at));
        }).hash : null;
        console.log(JSON.stringify({name, nesting, fill, extra, ...fingerprint(tree), byte_hash}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
