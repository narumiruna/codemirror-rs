// node markdown_nested_html_utf16.mjs <offline archive root> > markdown_nested_html_utf16.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'markdown-nested-html.'));
const emit = row => console.log(JSON.stringify(row));
const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
const range = node => node ? [node.from, node.to] : null;
try {
    const {pins, installed, load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {EditorState, Text} = await load('@codemirror/state');
    const {syntaxTree, foldable, getIndentation, matchBrackets} = await load('@codemirror/language');
    const {CompletionContext, closeBrackets, insertBracket} = await load('@codemirror/autocomplete');
    const {cursorSyntaxLeft, cursorSyntaxRight, insertNewlineAndIndent, selectParentSyntax} = await load('@codemirror/commands');
    const {Direction} = await load('@codemirror/view');
    const {markdown, commonmarkLanguage} = await load('@codemirror/lang-markdown');
    const {htmlLanguage} = await load('@codemirror/lang-html');
    const {cssLanguage} = await load('@codemirror/lang-css');
    const {javascriptLanguage} = await load('@codemirror/lang-javascript');
    const {IterMode, NodeProp} = await load('@lezer/common');
    const {highlightTree, tags} = await load('@lezer/highlight');
    const tagNames = new Map(Object.entries(tags).map(([name, tag]) => [tag, name]));
    for (const [name, tag] of Object.entries(tags)) {
        if (typeof tag !== 'object') continue;
        for (const modifier of ['constant', 'definition', 'function', 'special', 'standard']) {
            tagNames.set(tags[modifier](tag), `${name}.${modifier}`);
        }
    }
    tagNames.set(tags.function(tags.definition(tags.variableName)), 'variableName.definition.function');
    emit({packages: [...installed.keys()].sort().map(name => {
        const {version, integrity} = pins.get(name);
        return {name, version, integrity};
    })});

    const cases = [
        ['script with stored breaks and an event attribute', [
            '# 😀', '', '<script onclick="go()">', '  function f(value) {',
            '    const marker = "\ud800😀\udc00", raw = `a  b`, gap = {  }; // \r\nraw', '    return {value};', '  }', '</script>',
        ]],
        ['style body and declaration overlays', [
            '<style>', '#id {', '  color: red;', '  content: "😀\ud800";', '}', '</style>',
            '', 'Prose <b style="color: blue" title="😀">bold</b>.',
        ]],
        ['quoted HTML tags with contiguous nested attributes', [
            '> <div>', '> <p onclick="log(1)" style="color: black">ok</p>', '> </div>',
        ]],
        ['quoted sparse declaration and event attributes', [
            '> <div style="color:', '> red" onclick="console.', '> log(value)">ok</div>',
        ]],
        ['quoted sparse script and style bodies', [
            '> <script>', '> function f(value) {', '>   const raw = `a  b\ud800', '> continuation😀`;',
            '>   return {value};', '> }', '> </script>', '',
            '> <style>', '> #id {', '>   color: red;', '>   content: "a\ud800', '> b😀";', '> }', '> </style>',
        ]],
        ['typescript and opaque scripts', [
            '<script type="text/typescript">const n: number = 1;</script>', '',
            '<script type="text/plain">not JavaScript</script>',
        ]],
        ['embedded JSX with precise positions', [
            '<script type="text/typescript-jsx">const el: T = <Widget value={1}/>;</script>',
        ]],
    ];
    for (const [name, lines] of cases) {
        const doc = Text.of(lines);
        const languages = [[commonmarkLanguage, 'M'], [htmlLanguage, 'H'], [cssLanguage, 'C'], [javascriptLanguage, 'J']];
        const state = EditorState.create({doc, extensions: [markdown(), closeBrackets(),
            ...languages.map(([language, probe]) => language.data.of({probe})),
        ]});
        const tree = syntaxTree(state), mounts = [];
        tree.iterate({mode: IterMode.IgnoreMounts, enter(host) {
            const html = host.tree?.prop(NodeProp.mounted);
            if (!html) return;
            const origin = host.from + html.overlay[0].from;
            const outer = html.overlay.map(part => [host.from + part.from, host.from + part.to]);
            html.tree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
                const inner = node.tree?.prop(NodeProp.mounted);
                if (!inner) return;
                const start = origin + node.from + (inner.overlay?.[0].from ?? 0);
                const end = origin + (inner.overlay ? node.from + inner.overlay.at(-1).to : node.to);
                const included = outer.map(([from, to]) => [Math.max(start, from), Math.min(end, to)])
                    .filter(([from, to]) => from < to);
                let depth = 0;
                const nodes = [];
                inner.tree.iterate({enter(n) {
                    nodes.push([depth++, n.type.id, n.name, start + n.from, start + n.to]);
                }, leave() { depth--; }});
                mounts.push({range: [start, end], included, nodes});
            }});
        }});
        const resets = run => { tree.resolveInner(0, 1); return run(); };
        const data = Array.from({length: doc.length + 1}, (_, at) => [-1, 1].map(side => resets(() => {
            const [probe] = state.languageDataAt('probe', at, side);
            for (const [language, expected] of languages) assert.equal(language.isActiveAt(state, at, side), expected === probe);
            const [comment] = state.languageDataAt('commentTokens', at, side);
            return comment?.block?.open === '{/*' ? 'X' : probe;
        })).join('')).join('');
        const regions = [cssLanguage, javascriptLanguage].map(language => language.findRegions(state).map(range));
        const highlights = [];
        highlightTree(tree, {style: list => list.map(tag => {
            assert(tagNames.has(tag), `unknown ${tag} in ${name}`);
            return tagNames.get(tag);
        }).join(' ')}, (from, to, style) => {
            const last = highlights.at(-1);
            if (last?.[1] === from && last[2] === style) last[1] = to;
            else highlights.push([from, to, style]);
        });
        const folds = Array.from({length: doc.lines}, (_, n) => {
            const {from, to} = doc.line(n + 1);
            return range(resets(() => foldable(state, from, to)));
        });
        const points = [...new Set(mounts.flatMap(({range: [from, to]}) => [from, from + 1, Math.floor((from + to) / 2), to - 1, to]))]
            .filter(at => at <= doc.length);
        const indent = points.map(at => [at, resets(() => getIndentation(state, at))]);
        const brackets = [];
        for (let at = 0; at <= doc.length; at++) for (const side of [-1, 1]) {
            const found = resets(() => matchBrackets(state, at, side));
            if (found) brackets.push([at, side, range(found.start), range(found.end), found.matched]);
        }
        const completion = [];
        for (const needle of ['return {val', 'go(', 'color: re', 'color: bl', 'log(', 'const n', 'value={']) {
            const index = doc.toString().indexOf(needle);
            if (index < 0) continue;
            const at = index + needle.length;
            const sources = resets(() => state.languageDataAt('autocomplete', at, -1));
            assert(sources.length > 0);
            const results = [];
            for (const source of sources) {
                const result = await resets(() => source(new CompletionContext(state, at, true)));
                results.push(result ? {from: result.from, to: result.to ?? null,
                    options: result.options.map(option => [units(option.label), option.type ?? null])} : null);
            }
            completion.push({at, results});
        }
        const selection = points.map(at => {
            const selected = state.update({selection: {anchor: at}}).state;
            const run = command => resets(() => {
                let result = null;
                command({state: selected, textDirectionAt: () => Direction.LTR, dispatch(tr) {
                    assert(tr.changes.empty);
                    const {anchor, head} = tr.newSelection.main;
                    result = [anchor, head];
                }});
                return result;
            });
            return [at, run(selectParentSyntax), run(cursorSyntaxLeft), run(cursorSyntaxRight)];
        });
        const quotes = [...doc.toString().matchAll(/(["'`])a  b\1/g)].map(hit => {
            const at = hit.index + 3;
            const selected = state.update({selection: {anchor: at}}).state;
            const result = resets(() => insertBracket(selected, hit[1]));
            return [at, units(hit[1]), result ? {lines: result.newDoc.toJSON().map(units), head: result.newSelection.main.head} : null];
        });
        const newlines = [...doc.toString().matchAll(/\{  \}/g)].map(hit => {
            const at = hit.index + 2;
            const selected = state.update({selection: {anchor: at}}).state;
            let result = null;
            resets(() => insertNewlineAndIndent({state: selected, dispatch(tr) {
                result = {lines: tr.newDoc.toJSON().map(units), head: tr.newSelection.main.head};
            }}));
            return [at, result];
        });
        emit({name, lines: lines.map(units), mounts, data, regions, highlights, folds, indent, brackets, completion, selection, quotes, newlines});
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
