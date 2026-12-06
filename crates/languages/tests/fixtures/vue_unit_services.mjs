// node vue_unit_services.mjs <local npm archives> > vue_unit_services.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local SHA-512-pinned npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'vue-unit-services-'));
const units = text => text.split('').map(ch => ch.charCodeAt(0));
const span = value => value ? [value.from, value.to] : null;
const emit = row => console.log(JSON.stringify(row));

try {
    const {load, pins, installed} = pinnedModules(archives, scratch, {offline:true});
    const {vue, vueLanguage} = await load('@codemirror/lang-vue');
    const {htmlLanguage} = await load('@codemirror/lang-html');
    const {cssLanguage} = await load('@codemirror/lang-css');
    const {javascriptLanguage} = await load('@codemirror/lang-javascript');
    const {EditorState, Text} = await load('@codemirror/state');
    const {foldable, forceParsing, getIndentation, matchBrackets, syntaxTree} = await load('@codemirror/language');
    const {selectParentSyntax} = await load('@codemirror/commands');
    const {highlightTree, tags} = await load('@lezer/highlight');
    assert.equal(vueLanguage.data, htmlLanguage.data);
    emit({pins: [...installed.keys()].sort().map(name => {
        const {version, integrity} = pins.get(name);
        return [name, version, integrity];
    })});

    const tagNames = new Map(Object.entries(tags).map(([name, tag]) => [tag, name]));
    for (const [name, tag] of Object.entries(tags)) {
        if (typeof tag !== 'object') continue;
        for (const [modifier, apply] of [['definition', tags.definition], ['function', tags.function],
            ['special', tags.special], ['standard', tags.standard]]) {
            tagNames.set(apply(tag), `${name}.${modifier}`);
        }
    }
    tagNames.set(tags.function(tags.definition(tags.variableName)), 'variableName.definition.function');

    for (const [label, source] of [
        ['mixed attributes and text', ["<Panel :title='fn(\"\ud800😀\")' @click='go(1)' v-else style=\"color:red\" onclick='run(2)' id='{{ raw }}' />",
            '\udc00😀a&amp;{{ user.name }} {{ f(1) }}']],
        ['multiline replacements and stock bodies', ['<template>',
            '<p :x="({', '  value: [1, 2]', '})">', '  😀{{ fn({', '    text: "\udc00"', '  }) }}', '</p>',
            '<style>', 'p {', '  color: red;', '}', '</style>',
            '<script>', 'function f() {', '  return "{{ raw }}";', '}', '</script>', '</template>']],
        ['overlays and bracketed body edges', ['<script onclick="call(1)">f(2)</script><style>p { color: red }</style>',
            '<p style=color:red onclick=go(3) :attr="x" @focus="">safe</p><script></script>']],
        ['quoted overlay edges', ['<p style="color:rgb(1,2,3)" onclick="go(1)" :x="f(1)">safe</p>']],
        ['Vue directive in stock body opener', ['<script :title="x">f(1)</script><style @focus="y">p{color:red}</style>',
            '<script :x="1"></script>']],
        ['stock TSX and expression routes', ['<script type=text/typescript-jsx>const el: T = <div>{value}</div>;</script>',
            '<script type=importmap>{"imports": {}}</script>']],
        ['JSX comments and unclosed stock body', ['<script type=text/typescript-jsx>const el: T = <div>{value}abcdefghijklmnopqrstuvwxyz</div>;</script>',
            '<script :x="f()">let value = 1;']],
        ['text edges and empty interpolation', ['plain{{x}}{{}}<T/>😀 tail']],
        ['stored LF and literal CRLF', ['\ud800😀{{ "\udc00😀"\r\n', ' + "😀" }}']],
        ['empty document', ['']],
    ]) {
        const view = {state: EditorState.create({doc: Text.of(source), extensions: [
            vue(), EditorState.lineSeparator.of('|'),
            htmlLanguage.data.of({probe: 'H'}), cssLanguage.data.of({probe: 'C'}),
            javascriptLanguage.data.of({probe: 'J'}),
        ]}), dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, view.state.doc.length, 5000));
        const {state} = view, {doc} = state, tree = syntaxTree(state), text = doc.toString();
        function query(run) {
            tree.resolve(0, 1);
            tree.resolveInner(0, 1);
            return run();
        }
        const languages = [htmlLanguage, cssLanguage, javascriptLanguage];
        const regions = languages.map(language => language.findRegions(state).map(span));
        function dataAt(at, side) {
            return query(() => {
                const probes = state.languageDataAt('probe', at, side);
                assert(probes.length <= 1);
                const probe = probes[0] ?? '-';
                assert.deepEqual(languages.map(language => language.isActiveAt(state, at, side)),
                    ['H', 'C', 'J'].map(id => probe === id));
                assert.deepEqual(state.languageDataAt('closeBrackets', at, side).map(row => row.brackets), {
                    H: [['{', '"']], J: [['(', '[', '{', "'", '"', '`']],
                }[probe] ?? []);
                const comments = state.languageDataAt('commentTokens', at, side);
                const block = (open, close) => ({open, close});
                const js = {line:'//', block:block('/*', '*/')};
                if (probe === 'J' && comments[0]?.block.open === '{/*') {
                    assert.deepEqual(comments, [{block:block('{/*', '*/}')}, js]);
                    return 'X';
                }
                assert.deepEqual(comments, {H:[{block:block('<!--', '-->')}], C:[{block:block('/*', '*/')}], J:[js]}[probe] ?? []);
                return probe;
            });
        }
        const positions = Array.from({length: doc.length + 1}, (_, at) => at);
        const data = positions.flatMap(at => [-1, 1].map(side => dataAt(at, side))).join('');
        const neutral = positions.map(at => dataAt(at, 0)).join('');
        const highlights = [];
        highlightTree(tree, {style: set => set.map(tag => {
            assert(tagNames.has(tag), `unknown tag ${tag} in ${label}`);
            return tagNames.get(tag);
        }).join(' ')}, (from, to, tag) => {
            const last = highlights.at(-1);
            if (last && last[1] === from && last[2] === tag) last[1] = to;
            else highlights.push([from, to, tag]);
        });
        const folds = Array.from({length: doc.lines}, (_, i) => {
            const line = doc.line(i + 1);
            return [span(line), span(query(() => foldable(state, line.from, line.to)))];
        });
        const points = [...new Set([...folds.map(([line]) => line[0]),
            ...Array.from(text.matchAll(/[(){}\[\]<>"']|value|return|color|😀/g), m => m.index),
            ...regions.slice(1).flatMap(mounts => mounts.flat())])].filter(at => at < doc.length)
            .sort((a, b) => a - b);
        const indent = points.map(at => [at, query(() => getIndentation(state, at)) ?? null]);
        const brackets = points.flatMap(at => [-1, 1].map(side => {
            const pos = Math.min(doc.length, at + Number(side < 0));
            const hit = query(() => matchBrackets(state, pos, side));
            return [pos, side, hit ? [span(hit.start), span(hit.end), hit.matched] : null];
        }));
        const selection = points.map(at => {
            const selected = state.update({selection: {anchor: at}}).state;
            let result = null;
            query(() => selectParentSyntax({state: selected, dispatch(tr) {
                result = span(tr.state.selection.main);
            }}));
            return [at, result];
        });
        emit({label, lines: source.map(units), regions, data, neutral, highlights, folds, indent, brackets, selection});
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
