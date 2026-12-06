// node markdown_wast_numeric_side.mjs <offline-archive-root> > markdown_wast_numeric_side.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'markdown-wast-numeric-side-'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const emit = row => console.log(JSON.stringify(row));
try {
    const {pins, installed, load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {EditorState, Text} = await load('@codemirror/state');
    const {defineLanguageFacet, ensureSyntaxTree, languageDataProp, sublanguageProp} = await load('@codemirror/language');
    const {markdown, commonmarkLanguage} = await load('@codemirror/lang-markdown');
    const {wastLanguage} = await load('@codemirror/lang-wast');
    const {IterMode, NodeProp} = await load('@lezer/common');
    emit({packages: [...installed.keys()].sort().map(key => {
        const {name, version, integrity, commit} = pins.get(key);
        return {name, version, integrity, commit};
    })});

    const trace = [];
    const root = defineLanguageFacet({scope: 'wast'});
    const sub = defineLanguageFacet({scope: 'sub'});
    const parser = wastLanguage.configure({strict: true, props: [
        languageDataProp.add(type => type.isTop ? root : undefined),
        sublanguageProp.add({Module: [{type: 'extend', facet: sub, test(node, state) {
            const token = node.name === 'String' || node.name === 'Keyword';
            trace.push([node.name, node.from, node.to, token ? units(state.doc.sliceString(node.from, node.to)) : []]);
            return token;
        }}]}),
    ]});
    const create = lines => EditorState.create({doc: Text.of(lines), extensions: [
        EditorState.lineSeparator.of('::'), commonmarkLanguage.data.of({scope: 'markdown'}),
        markdown({base: commonmarkLanguage, codeLanguages: word => word === 'wat' ? parser : null,
            defaultCodeLanguage: parser}),
    ]});

    function capture(state, step, options) {
        const tree = ensureSyntaxTree(state, state.doc.length, 5000);
        assert(tree);
        const mounts = [];
        tree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
            const mount = node.tree?.prop(NodeProp.mounted);
            if (mount) mounts.push(mount.overlay.map(({from, to}) => [node.from + from, node.from + to]));
        }});
        assert.equal(mounts.length, 1);
        const [ranges] = mounts;
        assert.equal(ranges.length, 2);
        assert.equal(trace.length, 0);
        const [[origin, end], [next, last]] = ranges;
        const token = state.doc.sliceString(0).indexOf('"🦀"');
        const beforeString = token + origin - 1;
        const probes = new Set([beforeString, beforeString + 1, beforeString + 3, token + 2,
            origin, origin + 1, end, end + 1, next, last].filter(at => at <= last));
        const read = (at, side) => [state.languageDataAt('scope', at, side), trace.splice(0)];
        if (step === 'indented') {
            // -2 goes backward across the gap, 2 forward, and 4 to the first child.
            // These are in the mounted tree's rebased lookup, not host positions.
            for (const [at, side, chosen, signed] of [
                [beforeString + 1, -2, 'Keyword', 'App'],
                [beforeString, 2, 'String', 'App'],
                [beforeString, 4, '(', 'App'],
            ]) {
                assert.equal(read(at, side)[1][0][0], chosen);
                assert.equal(read(at, Math.sign(side))[1][0][0], signed);
            }
        } else if (step === 'shifted' || step === 'quoted fence') {
            // -2 and 4 enter an earlier heading or quote mark, not the code holder.
            for (const side of [-2, 4]) {
                assert.deepEqual(read(origin + 1, side), [['markdown'], []]);
                assert.deepEqual(read(origin + 1, Math.sign(side))[0], ['wast']);
            }
        }
        const outcomes = [], ids = new Map();
        const sides = [2, -2, 4, -1, 0, 1, -3, 0.5, 3];
        const cases = [...probes].map(at => [at, sides.map(side => {
            const outcome = read(at, side);
            if (side === 0) assert.deepEqual(outcome, read(at, -0));
            if (at === end + 1) assert.deepEqual(outcome, [['markdown'], []]);
            const key = JSON.stringify(outcome);
            if (!ids.has(key)) ids.set(key, outcomes.push(outcome) - 1);
            return ids.get(key);
        })]);
        emit({step, ...options, ranges, sides, outcomes, cases});
    }

    const indented = ['    (module (data "🦀")', '    (func i32.const 0))'];
    const initial = create(indented);
    capture(initial, 'indented', {lines: indented.map(units)});
    const insert = '# 🦀\ud800\n\n';
    const shifted = initial.update({changes: {from: 0, insert: Text.of(insert.split('\n'))}}).state;
    capture(shifted, 'shifted', {insert: units(insert)});
    capture(initial, 'retained', {retained: true});
    const quoted = ['> ```wat', '> (module (data "🦀")', '> (func i32.const 0))', '> ```'];
    capture(create(quoted), 'quoted fence', {lines: quoted.map(units)});
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
