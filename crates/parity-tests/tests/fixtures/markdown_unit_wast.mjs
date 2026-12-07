// TMPDIR=<scratch> node markdown_unit_wast.mjs <offline-archive-root> > markdown_unit_wast.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'markdown-unit-wast-'));
try {
    const {pins, installed, load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {EditorState, Text} = await load('@codemirror/state');
    const {defineLanguageFacet, ensureSyntaxTree, foldable, languageDataProp, syntaxTree} = await load('@codemirror/language');
    const {markdown} = await load('@codemirror/lang-markdown');
    // This package publishes the generated WAST parser in dist/index.js.
    const {wastLanguage} = await load('@codemirror/lang-wast');
    const {IterMode, NodeProp} = await load('@lezer/common');
    const {highlightTree, styleTags, tags} = await load('@lezer/highlight');
    const emit = row => console.log(JSON.stringify(row));
    emit({packages: [...installed.keys()].sort().map(key => {
        const {name, version, integrity, commit} = pins.get(key);
        return {name, version, integrity, commit};
    })});

    const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
    const bounds = ({from, to}) => [from, to];
    const facet = defineLanguageFacet({probe: 'named'});
    const named = wastLanguage.configure({props: [languageDataProp.add({Module: facet}), styleTags({Type: tags.labelName})]});
    const strict = named.configure({strict: true});
    // Also check seams that CodeText's line breaks cannot produce: a split
    // opener, split surrogate pair, and split closer with poisoned gaps.
    const split = String.fromCharCode(41, 40, 59, 41, 59, 0xd83d, 0xd800, 0xde00, 59, 40, 41, 41);
    const ranges = [[1, 2], [4, 6], [7, 9], [10, 11]].map(([from, to]) => ({from, to}));
    const comment = strict.parser.parse(split, [], ranges);
    assert.equal(comment.length, 10);
    assert.equal(comment.toString(), 'Module(BlockComment)');
    assert.throws(() => strict.parser.parse(split.slice(0, 7) + '\ufffd' + split.slice(8), [], ranges),
        {name: 'SyntaxError', message: 'No parse at 4'});
    assert.throws(() => strict.parser.parse(split, [], [ranges[0]]),
        {name: 'SyntaxError', message: 'No parse at 2'});

    const install = (parser, fallback = wastLanguage) => markdown({
        codeLanguages: word => word === 'wast' || word === '\ud800' ? parser : null,
        defaultCodeLanguage: fallback,
    });
    const tagNames = new Map(Object.entries(tags).filter(([, tag]) => typeof tag === 'object').map(([name, tag]) => [tag, name]));
    function capture(doc, extension, summaryOnly = false) {
        const state = EditorState.create({doc, extensions: [extension, wastLanguage.data.of({probe: 'stock'})]});
        const tree = ensureSyntaxTree(state, state.doc.length, 4000);
        assert.equal(tree?.length, state.doc.length);
        const published = tree === syntaxTree(state) ? state : state.update({}).state;
        assert.equal(tree, syntaxTree(published));
        const overlays = [];
        tree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
            const mount = node.tree?.prop(NodeProp.mounted);
            if (!mount) return;
            const ranges = mount.overlay.map(({from, to}) => [node.from + from, node.from + to]);
            assert.deepEqual(ranges, node.node.getChildren('CodeText').map(bounds));
            const origin = ranges[0][0], nodes = [];
            let depth = 0;
            mount.tree.iterate({
                enter({type, from, to}) { nodes.push([depth++, type.id, origin + from, origin + to]); },
                leave() { depth--; },
            });
            let hash = 0x811c9dc5;
            for (const byte of Buffer.from(JSON.stringify(nodes))) hash = Math.imul(hash ^ byte, 0x01000193);
            overlays.push({kind: node.name, host: bounds(node), ranges,
                nodes: summaryOnly ? [nodes.length, nodes.filter(node => node[1] === 0).length, hash >>> 0] : nodes,
                named: mount.tree.type.prop(languageDataProp) === facet});
        }});
        if (summaryOnly) return {overlays};
        const lines = Array.from({length: doc.lines}, (_, i) => doc.line(i + 1));
        const folds = lines.map(({from, to}) => {
            const fold = foldable(published, from, to);
            return fold ? bounds(fold) : null;
        });
        const highlights = [];
        highlightTree(tree, {style: values => values.map(tag => {
            assert(tagNames.has(tag));
            return tagNames.get(tag);
        }).join(' ') || null}, (from, to, style) => {
            if (highlights.at(-1)?.[1] === from && highlights.at(-1)[2] === style) highlights.at(-1)[1] = to;
            else highlights.push([from, to, style]);
        });
        const active = Array.from({length: doc.length + 1}, (_, at) => [-1, 1].map(side => {
            const metadata = published.languageDataAt('probe', at, side);
            const comments = published.languageDataAt('commentTokens', at, side)[0];
            const stock = wastLanguage.isActiveAt(published, at, side);
            assert.equal(stock, metadata[0] === 'stock');
            if (stock) assert.deepEqual(comments, {line: ';;', block: {open: '(;', close: ';)'}});
            assert(metadata.length <= 1);
            return ({named: 'N', stock: 'S'})[metadata[0]] ?? '-';
        }).join('')).join('');
        return {lines: lines.map(line => units(line.text)), overlays, folds, highlights,
            regions: wastLanguage.findRegions(published).map(bounds), active};
    }

    const initial = Text.of([
        '# 😀', '', '> ```wast opts', '> (module (; body 😀\r', '>  (; more ;)', '> (func (result i32)))', '> ```', '',
        '- ```other', '  (; list \uffff', '    comment ;)', '  (f64 $x)', '  ```', '',
        '```\ud800 extra', '(f32 1)', '```', '', '```wast', '```',
    ]);
    const prefix = '# Shift 😀\n\n';
    const shifted = initial.replace(0, 0, Text.of(prefix.split('\n')));
    const at = shifted.toString().indexOf('  (; more');
    assert(at >= 0);
    const broken = shifted.replace(at, at, Text.of(['\ud800 ']));
    // The malformed block scan falls back to `(`, then stalls at its `;`.
    const failure = broken.toString().indexOf('(; body') + 1;
    assert.throws(() => install(strict).language.parser.parse(broken.toString()), {
        name: 'SyntaxError', message: `No parse at ${failure}`,
    });
    emit({name: 'valid', ...capture(initial, install(strict))});
    emit({name: 'shifted', edit: [0, 0, units(prefix)], ...capture(shifted, install(strict))});
    emit({name: 'strict rejection', edit: [at, at, units('\ud800 ')], failure});
    emit({name: 'permissive recovery', ...capture(broken, install(named))});
    emit({name: 'valid after rejection', edit: [at, at, [32]], ...capture(shifted.replace(at, at, Text.of([' '])), install(strict))});

    // Each opener scans across the remaining gaps to EOF. Close the fallback
    // Apps on each line without ever producing a block comment closer `;)`.
    const repeated = '(;'.repeat(64) + ' ' + ')'.repeat(64);
    const stress = mode => Text.of(mode === 'quote'
        ? ['> ```wast', ...Array(64).fill('> ' + repeated), '> ```']
        : ['- ```wast', ...Array(64).fill('  ' + repeated), '  ```']);
    for (const mode of ['quote', 'list']) {
        emit({name: `bounded ${mode}`, ...capture(stress(mode), install(named.configure({bufferLength: 0})), true)});
        const prefix = mode === 'quote' ? '> ' : '  ';
        const open = mode === 'quote' ? '> ```wast' : '- ```wast';
        const segment = '\\"'.repeat(64) + '😀';
        for (const tail of ['', '"', '\udc00(ok "next")']) {
            const body = Array.from({length: 40}, (_, i) => prefix + (i === 0 ? '"' : '') + segment + (i === 39 ? tail : ''));
            emit({name: 'string scan', mode, tail: units(tail), ...capture(Text.of([open, ...body, prefix + '```']), install(named), true)});
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
