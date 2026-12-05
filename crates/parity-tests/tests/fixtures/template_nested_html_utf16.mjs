// node template_nested_html_utf16.mjs <offline-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'template-nested-html-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {EditorState, Text} = await load('@codemirror/state');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {foldable, forceParsing, getIndentation, matchBrackets, syntaxTree} = await load('@codemirror/language');
    const {IterMode, NodeProp} = await load('@lezer/common');
    const {highlightTree, tags} = await load('@lezer/highlight');
    const {htmlLanguage} = await load('@codemirror/lang-html');
    const {cssLanguage} = await load('@codemirror/lang-css');
    const {javascriptLanguage} = await load('@codemirror/lang-javascript');
    const {jinja} = await load('@codemirror/lang-jinja');
    const {liquid} = await load('@codemirror/lang-liquid');
    const {php} = await load('@codemirror/lang-php');
    const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
    const span = ({from, to}) => [from, to];
    const rows = (tree, offset) => {
        const result = [];
        let depth = 0;
        tree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
            result.push([depth++, node.name, offset + node.from, offset + node.to]);
        }, leave() { depth--; }});
        return result;
    };
    for (const [grammar, support, interpolation] of [
        ['jinja', jinja(), '{{ gap }}'], ['liquid', liquid(), '{{ gap }}'], ['php', php(), '<?= $gap ?>'],
    ]) {
        const lines = [
            `${interpolation}<div title="😀\ud800" style="color: r${interpolation}ed" onclick="run(${interpolation}x)">`,
            '<style>',
            `p { color: ${interpolation}red;`,
            '  width: 1px; }',
            '</style><script>',
            'const thing = {',
            `  word: "a${interpolation}b",`,
            '  call: run(thing)',
            '};',
            '</script><script type=application/json>{"a":1}</script>',
            '<script></script></div>',
        ];
        const languages = [['O', support.language], ['H', htmlLanguage], ['C', cssLanguage], ['J', javascriptLanguage]];
        const view = {state: EditorState.create({doc: Text.of(lines), extensions: [support,
            ...languages.map(([probe, lang]) => lang.data.of({probe}))]}),
        dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, view.state.doc.length, 1000));
        const {state} = view;
        const outer = syntaxTree(state).prop(NodeProp.mounted);
        assert(outer && outer.overlay);
        const base = outer.overlay[0].from;
        const ranges = outer.overlay.map(span);
        const mounts = [];
        outer.tree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
            const mount = node.tree?.prop(NodeProp.mounted);
            if (!mount) return;
            const origin = base + node.from + (mount.overlay?.[0].from ?? 0);
            mounts.push({anchor: [base + node.from, base + node.to], body: !mount.overlay,
                nodes: rows(mount.tree, origin)});
        }});
        const data = Array.from({length: state.doc.length + 1}, (_, at) => [-1, 1].map(side => {
            const entries = state.languageDataAt('probe', at, side);
            const found = languages.filter(([, lang]) => lang.isActiveAt(state, at, side)).map(([key]) => key);
            assert.deepEqual(entries, found);
            return entries[0] ?? '-';
        }).join('')).join('');
        const regions = languages.map(([, lang]) => lang.findRegions(state).map(span));
        const services = [[3, 2, 1], [3, 20, 1], [6, 14, 1], [8, 11, 1], [8, 13, 1], [8, 18, -1]].map(([line, col, side]) => {
            const {from, to} = state.doc.line(line);
            const at = from + col;
            const fold = foldable(state, from, to);
            const bracket = matchBrackets(state, at, side);
            return {at, line, side, fold: fold ? span(fold) : null, indent: getIndentation(state, at),
                bracket: bracket ? [span(bracket.start), bracket.end ? span(bracket.end) : null, bracket.matched] : null};
        });
        const source = state.doc.toString();
        const completion = ['<di', 'color: r', 'width: 1p', 'run(thi', interpolation.slice(0, -2)].map(prefix => {
            const from = source.indexOf(prefix);
            assert(from >= 0);
            const at = from + prefix.length;
            const options = state.languageDataAt('autocomplete', at, -1).map(complete => {
                const result = complete(new CompletionContext(state, at, true));
                assert(!result?.then);
                return result ? [result.from, result.to ?? null,
                    result.options.map(option => units(option.label))] : null;
            });
            return {at, options};
        });
        const paint = Array(state.doc.length).fill('-');
        highlightTree(syntaxTree(state), {style: values => values.includes(tags.string) ? 's' :
            values.includes(tags.propertyName) ? 'p' : null}, (from, to, tag) => {
            for (let at = from; at < to; at++) {
                if (regions.slice(2).flat().some(([from, to]) => from <= at && at < to) &&
                    ranges.some(([from, to]) => from <= at && at < to)) paint[at] = tag;
            }
        });
        assert(paint.includes('s') && paint.includes('p'));
        console.log(JSON.stringify({grammar, lines: lines.map(units), ranges, mounts, data, regions, services,
            completion, paint: paint.join('')}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
