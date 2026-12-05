// node crates/languages/tests/fixtures/json_small_fragment_reuse.mjs <archive-root>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'supply the local archive root');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'codemirror-json-small-fragments.'));
try {
    const pins = pinnedModules(archives, scratch);
    // Check the complete dependency set before loading; do not download.
    for (const name of ['@codemirror/lang-json', '@codemirror/language', '@codemirror/state',
        '@codemirror/view', '@lezer/common', '@lezer/highlight', '@lezer/json', '@lezer/lr',
        '@marijn/find-cluster-break', 'crelt', 'style-mod', 'w3c-keyname']) {
        const {version} = pins.pins.get(name);
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert.ok(existsSync(file), `missing local archive ${file}`);
    }
    const {json, jsonLanguage} = await pins.load('@codemirror/lang-json');
    const {EditorState} = await pins.load('@codemirror/state');
    const {ensureSyntaxTree} = await pins.load('@codemirror/language');
    const {DefaultBufferLength, Tree, TreeBuffer, TreeFragment} = await pins.load('@lezer/common');
    const parser = jsonLanguage.parser;
    assert.equal(parser.bufferLength, DefaultBufferLength);
    assert.equal(DefaultBufferLength, 1024);

    // The parser only uses fragments above 4 * bufferLength input units.
    // Interior gaps survive applyChanges' 128-unit filter. The LR cursor
    // cuts their open ends inside the nearest surviving non-error leaf and
    // by at least 25 units. In margin-first-child, the leaf is the Object's
    // opening brace itself. A 1024-unit Object can be buffered or standalone
    // depending on how the builder groups its siblings under a repeat node.
    const cases = [
        {id: 'witness', size: 1513, padding: 3000, tree: true, shares: true},
        {id: 'document-4096', size: 1513, padding: 2431, tree: true, shares: false},
        {id: 'document-4097', size: 1513, padding: 2432, tree: true, shares: true},
        {id: 'margin-24', size: 1513, padding: 3000, left: 17, tree: true, shares: false},
        {id: 'margin-25', size: 1513, padding: 3000, left: 18, tree: true, shares: true},
        {id: 'margin-first-child', size: 1513, padding: 3000, first: true, tree: true, shares: false},
        {id: 'buffer-1023', size: 1023, padding: 3100, nested: true, tree: false, shares: false},
        {id: 'buffer-1024', size: 1024, padding: 3100, nested: true, tree: false, shares: false},
        {id: 'tree-1025', size: 1025, padding: 3100, nested: true, tree: true, shares: true},
        {id: 'repeat-tree-1024', size: 1024, padding: 3100, tree: true, shares: true},
        {id: 'shifted-unicode', size: 1513, padding: 3000, payload: '😀', insert: '"🧪x"', tree: true, shares: true},
        {id: 'buffer-1024-wide', size: 1024, padding: 3100, payload: '猫', nested: true, tree: false, shares: false},
        {id: 'document-4096-wide', size: 1513, padding: 2429, insert: '"🧪x"', tree: true, shares: false},
    ];
    const snapshot = (tree, at = pos => pos) => {
        const rows = [];
        let depth = 0;
        tree.iterate({enter: node => rows.push([depth++, node.type.id, at(node.from), at(node.to)]), leave: () => depth--});
        return rows;
    };
    for (const spec of cases) {
        const {size, padding, nested = false, left = 64, first = false, payload = '', insert = '123', tree, shares} = spec;
        const content = payload + 'a'.repeat(size - 13 - payload.length);
        const prefix = `[0,${first ? '' : '20,21,'}${' '.repeat(left)}${nested ? '{"outer":' + ' '.repeat(64) : ''}`;
        const suffix = nested ? `,"tail":${' '.repeat(padding)}1}]` : `${' '.repeat(64)},22,23,${' '.repeat(padding)}1]`;
        const source = `${prefix}{"marker":"${content}"}${suffix}`;
        const endEdit = source.length - (nested ? 3 : 2);
        const changes = [{from: 1, to: 2, insert}, {from: endEdit, to: endEdit + 1, insert: 'false'}];
        const state = EditorState.create({doc: source, extensions: json()});
        const attached = ensureSyntaxTree(state, state.doc.length, 1000);
        const next = state.update({changes});
        const edited = next.state.doc.toString();
        JSON.parse(source);
        JSON.parse(edited);
        const ranges = [];
        next.changes.iterChangedRanges((fromA, toA, fromB, toB) => ranges.push({fromA, toA, fromB, toB}));
        const seed = parser.parse(source);
        const fragments = TreeFragment.applyChanges(TreeFragment.addTree(seed), ranges);
        const hot = parser.parse(edited, fragments);
        const cold = parser.parse(edited);
        const updated = ensureSyntaxTree(next.state, next.state.doc.length, 1000);
        const object = tree => {
            const outer = tree.topNode.getChild('Array').getChild('Object');
            return nested ? outer.getChild('Property').getChild('Object') : outer;
        };
        for (const [path, before, after] of [['raw', seed, hot], ['state', attached, updated]]) {
            const a = object(before), b = object(after);
            assert.equal(a.to - a.from, size, spec.id);
            assert.equal(a.tree instanceof Tree, tree, spec.id);
            assert.equal(a.context?.buffer instanceof TreeBuffer, !tree, spec.id);
            assert.equal(!!a.tree && a.tree === b.tree, shares, `${spec.id}: ${path}`);
            assert.deepEqual(snapshot(before), snapshot(seed), spec.id);
            assert.deepEqual(snapshot(after), snapshot(cold), spec.id);
        }
        const bytes = text => pos => Buffer.byteLength(text.slice(0, pos));
        const gap = fragments.find(f => f.openStart && f.openEnd);
        console.log(JSON.stringify({...spec, documentUnits: edited.length, documentBytes: Buffer.byteLength(edited),
            gap: [gap.from, gap.to, gap.offset], before: snapshot(seed), after: snapshot(cold),
            byteBefore: snapshot(seed, bytes(source)), byteAfter: snapshot(cold, bytes(edited))}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
