// node markdown_wast_utf16_data.mjs <offline-archive-root> > markdown_wast_utf16_data.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'markdown-wast-utf16-data-'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const emit = row => console.log(JSON.stringify(row));
try {
    const {pins, installed, load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {Compartment, EditorState, Prec, Text} = await load('@codemirror/state');
    const {defineLanguageFacet, ensureSyntaxTree, languageDataProp, sublanguageProp} = await load('@codemirror/language');
    const {commonmarkLanguage, markdown} = await load('@codemirror/lang-markdown');
    const {wastLanguage} = await load('@codemirror/lang-wast');
    const {IterMode, NodeProp} = await load('@lezer/common');
    emit({packages: [...installed.keys()].sort().map(key => {
        const {name, version, integrity, commit} = pins.get(key);
        return {name, version, integrity, commit};
    })});

    const mark = scope => ({scope});
    const root = defineLanguageFacet(mark('root-default'));
    const extend = defineLanguageFacet(mark('extend-default'));
    const replace = defineLanguageFacet();
    const trace = [];
    const observed = (rule, test) => (node, state) => {
        const text = state.doc.sliceString(node.from, node.to);
        trace.push([rule, node.name, node.from, node.to,
            ['Keyword', 'String', 'BlockComment'].includes(node.name) ? units(text) : []]);
        return test(node, state, text);
    };
    const rules = sublanguageProp.add({Module: [
        {type: 'extend', facet: extend, test: observed('extend', (node, state, text) =>
            (node.name === 'Keyword' && text === 'module' && state.selection.main.head === 0)
            || (node.name === 'String' && text.includes('🦀'))
            || (node.name === 'BlockComment' && text.includes('\n> ')))},
        {type: 'replace', facet: replace, test: observed('replace', node => node.name === 'Keyword')},
    ], App: [{type: 'replace', facet: replace, test() { assert.fail('non-root rule ran'); }}]});
    const rootProp = facet => languageDataProp.add(type => type.isTop ? facet : undefined);
    const strict = wastLanguage.configure({strict: true, props: [rules, rootProp(root)]});
    const handles = {
        named: strict,
        empty: strict.configure({props: [rootProp(defineLanguageFacet())]}),
        absent: strict.configure({props: [rootProp(null)]}),
        stock: wastLanguage.configure({strict: true}),
    };
    const install = (handle, fallback = false) => markdown({base: commonmarkLanguage,
        codeLanguages: word => word === 'wat' ? handles[handle] : null,
        defaultCodeLanguage: fallback ? handles[handle] : undefined,
    });
    const parser = new Compartment(), extras = new Compartment();
    const create = (lines, fallback = false) => EditorState.create({doc: Text.of(lines), extensions: [
        EditorState.lineSeparator.of('::'), parser.of(install('named', fallback)), extras.of([]),
        commonmarkLanguage.data.of(mark('markdown')), wastLanguage.data.of(mark('stock')),
        root.of(mark('root-low')), Prec.high(root.of(mark('root-high'))), extend.of(mark('extend-input')),
    ]});

    function capture(state, step, options = {}) {
        assert.equal(trace.length, 0, 'rules run only when queried');
        const tree = ensureSyntaxTree(state, state.doc.length, 5000);
        assert(tree);
        const overlays = [];
        tree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
            const mount = node.tree?.prop(NodeProp.mounted);
            if (mount) overlays.push(mount.overlay.map(({from, to}) => [node.from + from, node.from + to]));
        }});
        assert.equal(overlays.length, 1);
        const [ranges] = overlays;
        const origin = ranges[0][0];
        const input = state.doc.sliceString(0);
        const positions = new Set([0, state.doc.length]);
        for (const [from, to] of ranges) {
            [from - 1, from, from + 1, to - 1, to, to + 1].forEach(at => positions.add(at));
        }
        // Probe token edges and the middle of the surrogate pair, in both
        // coordinate systems. Also look up points rebased into excluded gaps.
        for (const [text, offsets] of [['module', [0, 1, 6]], ['"🦀"', [0, 2, 4]], ['(; note', [4]], ['func', [0, 1, 4]]]) {
            const start = input.indexOf(text, origin);
            if (start < 0) continue;
            for (const offset of offsets) {
                positions.add(start + offset);
                positions.add(start + offset + origin);
            }
        }
        for (let i = 1; i < ranges.length; i++) positions.add(ranges[i - 1][1] + 1 + origin);
        const read = (pos, side) => {
            const data = state.languageDataAt('scope', pos, side);
            return [data, trace.splice(0)];
        };
        const probes = [...positions].filter(pos => pos >= 0 && pos <= input.length).sort((a, b) => a - b)
            .flatMap(pos => [-1, 0, 1].map(side => {
                const result = read(pos, side);
                if (side === 0) assert.deepEqual(result, read(pos, -0));
                return [pos, side, ...result];
            }));
        if (step === 'disjoint strict') {
            const probe = (pos, side) => probes.find(row => row[0] === pos && row[1] === side).slice(2);
            assert.equal(ranges.length, 3);
            assert.equal(probe(origin, 0)[1][0][1], 'Module');
            const rebasedKeyword = input.indexOf('module', origin) + origin;
            assert.deepEqual([-1, 0, 1].map(side => probe(rebasedKeyword, side)[1][0][1]), ['(', 'App', 'Keyword']);
            assert.deepEqual(probe(ranges[0][1] + 1, 0), [['markdown'], []]);
            assert.equal(probe(ranges[0][1] + 1 + origin, 0)[1][0][1], 'App');
            const rebasedString = input.indexOf('"🦀"', origin) + origin;
            assert.deepEqual(probe(rebasedString + 2, 0)[1][0].at(-1), units('"🦀"'));
            const [, kind, from, to, text] = probe(input.indexOf('(; note') + 4 + origin, 0)[1][0];
            assert.equal(kind, 'BlockComment');
            assert.deepEqual(text, units(input.slice(from, to)));
            assert(input.slice(from, to).includes('\n> '));
        }
        const outcomes = [], ids = new Map();
        const indexed = probes.map(([pos, side, ...outcome]) => {
            const key = JSON.stringify(outcome);
            if (!ids.has(key)) ids.set(key, outcomes.push(outcome) - 1);
            return [pos, side, ids.get(key)];
        });
        emit({step, ...options, ranges, outcomes, probes: indexed});
    }

    const lines = ['# 🦀\ud800', '', '> ```wat opts', '> (module (data "🦀")',
        '> (; note and units', '>  end ;) (func i32.const 12345678901234567890))', '> ```', '', 'after'];
    const retained = create(lines);
    capture(retained, 'disjoint strict', {lines: lines.map(units)});
    let state = retained.update({selection: {anchor: 1}}).state;
    capture(state, 'selection only', {head: 1});
    state = state.update({effects: extras.reconfigure(replace.of(mark('replace-input')))}).state;
    capture(state, 'replacement facet input', {replacement: true});
    for (const handle of ['empty', 'absent', 'stock', 'named']) {
        state = state.update({effects: parser.reconfigure(install(handle))}).state;
        capture(state, handle, {handle});
    }
    const insert = '# Shift 😀\n\n';
    state = state.update({changes: {from: 0, insert: Text.of(insert.split('\n'))}}).state;
    capture(state, 'shifted', {insert: units(insert)});
    capture(retained, 'retained', {retained: true});

    const indented = ['    (module (data "🦀") (func i32.const 0))'];
    capture(create(indented, true), 'indented fallback', {lines: indented.map(units), fallback: true});
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
