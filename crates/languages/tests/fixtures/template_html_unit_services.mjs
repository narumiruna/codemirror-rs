// node template_html_unit_services.mjs <offline archive root> > template_html_unit_services.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide offline npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'template-html-services.'));
const units = text => text.split('').map(ch => ch.charCodeAt(0));
const range = ({from, to}) => [from, to];
const emit = row => console.log(JSON.stringify(row));
try {
    const {pins, installed, load} = pinnedModules(archives, scratch);
    // Prevent the shared SHA512 loader from falling back to downloads.
    for (const {name, version} of pins.values()) {
        const path = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert.ok(existsSync(path), `missing offline archive: ${path}`);
    }
    const {jinjaLanguage} = await load('@codemirror/lang-jinja');
    const {liquidLanguage} = await load('@codemirror/lang-liquid');
    const {htmlLanguage} = await load('@codemirror/lang-html');
    const {EditorState, Text} = await load('@codemirror/state');
    const {foldable, forceParsing, getIndentation, IndentContext, matchBrackets, syntaxTree} = await load('@codemirror/language');
    const {selectParentSyntax} = await load('@codemirror/commands');
    const {NodeProp} = await load('@lezer/common');
    const {highlightTree, tags} = await load('@lezer/highlight');
    const names = new Map(Object.entries(tags).map(([name, tag]) => [tag, name]));
    // The language objects contain the actual stock wrappers, without their
    // optional completion/input extensions. Cases have no nested CSS/JS routes.
    emit({kind: 'pins', packages: [...installed.keys()].sort().map(name => {
        const {version, integrity} = pins.get(name);
        return [name, version, integrity];
    })});

    function create(lines, lang) {
        const doc = Text.of(lines);
        const state = EditorState.create({doc, extensions: [lang, EditorState.lineSeparator.of('|'),
            htmlLanguage.data.of({probe: 'html'}), lang.data.of({probe: lang.name}),
        ]});
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert.ok(forceParsing(view, doc.length, 5000));
        assert.equal(view.state.doc, doc);
        assert.equal(syntaxTree(view.state).length, doc.length);
        return view.state;
    }

    function snapshot(lines, lang) {
        const state = create(lines, lang), tree = syntaxTree(state);
        const fresh = () => create(lines, lang); // No prior Lezer cursor lookups for syntax queries.
        const mount = tree.prop(NodeProp.mounted);
        const ranges = mount?.overlay.map(range) ?? [];
        assert.deepEqual(htmlLanguage.findRegions(state).map(range), ranges);
        const sides = [-1, 1];
        const data = [];
        for (let at = 0; at <= state.doc.length; at++) {
            const rows = sides.map(side => [
                htmlLanguage.isActiveAt(state, at, side), lang.isActiveAt(state, at, side),
                state.languageDataAt('probe', at, side), state.languageDataAt('wordChars', at, side),
                state.languageDataAt('commentTokens', at, side),
            ]);
            if (JSON.stringify(rows) !== JSON.stringify(data.at(-1)?.[1])) data.push([at, rows]);
        }
        const folds = [], indents = [];
        for (let n = 1; n <= state.doc.lines; n++) {
            const {from, to} = state.doc.line(n);
            const fold = foldable(fresh(), from, to);
            folds.push(fold ? range(fold) : null);
            indents.push(getIndentation(fresh(), from));
        }
        const edges = [...new Set(ranges.flat().filter(at => at > 0 && at < state.doc.length))];
        const simulated = edges.map(at => [at, [false, true].map(simulateDoubleBreak =>
            getIndentation(new IndentContext(fresh(), {simulateBreak: at, simulateDoubleBreak}), at))]);
        // Query both directions at every position, including between surrogate units
        // and within gaps crossed by a syntax node. Store only non-null matches.
        const brackets = [];
        for (let at = 0; at <= state.doc.length; at++) {
            for (const side of sides) {
                const match = matchBrackets(fresh(), at, side);
                if (match) brackets.push([at, side, range(match.start), match.end ? range(match.end) : null, match.matched]);
            }
        }
        function highlights(from, to) {
            const result = [];
            highlightTree(tree, {style(list) {
                return list.map(tag => {
                    assert.ok(names.has(tag), `unknown highlight tag: ${tag}`);
                    return names.get(tag);
                }).join(' ') || null;
            }}, (start, end, style) => {
                const last = result.at(-1);
                if (last && last[1] === start && last[2] === style) last[1] = end;
                else result.push([start, end, style]);
            }, from, to);
            return result;
        }
        const windows = [[0, state.doc.length], ...edges.map(at => [at - 1, at + 1])];
        for (const [at, unit] of units(state.doc.toString()).entries()) {
            if (unit >= 0xd800 && unit <= 0xdfff) windows.push([at, at + 1]);
        }
        const parents = [...new Set([0, state.doc.length, ...edges.flatMap(at => [at - 1, at, at + 1])])].map(at => {
            const view = fresh().update({selection: {anchor: at}}).state;
            let result = null;
            selectParentSyntax({state: view, dispatch(tr) { result = range(tr.state.selection.main); }});
            return [at, result];
        });
        return {ranges, regions: lang.findRegions(state).map(range), data, folds, indents, simulated,
            brackets, parents, highlights: windows.map(([from, to]) => [[from, to], highlights(from, to)])};
    }

    const common = [
        ['empty', ['']],
        ['no included ranges', ['{% if x %}{{ x }}{% endif %}']],
        ['whitespace-only HTML inside a block', ['{% if x %}', '  {{ f(1) }}', '{% endif %}']],
        ['continuous HTML and unclosed element', ['<main>', '  <div>😀', '']],
        ['split tags, attribute, entity, and surrogates', [
            '{{ pre }}<bo{{ name }}x a="\uD83D{{ x }}\uDE00\uD800\r',
            '\uDC00 &am{{ skip }}p;">', '  😀', '</bo{{ end }}x>{{ post }}',
        ]],
        ['nested HTML and template folds with multi-line gap', [
            '<div>', '  {% if x %}<section>', '    <p>é{{ x', '}}',
            '     <em>😀</em>', '    </p>', '  </section>{% endif %}', '</div>',
        ]],
        ['fold line ends inside the gap', ['<div>{{ x', '}}<p>foo', 'bar</p></div>']],
        ['HTML tag matching and raw block', [
            '{% raw %}<div title="{{ x }}">', 'é', '</div>{% endraw %}', '<b>x</i>',
        ]],
    ];
    const specific = {
        jinja: [['comment gap inside HTML attribute', ['<b a="p{# <skip> #}q">x</b>']]],
        liquid: [
            ['comment gap inside HTML attribute', ['<b a="p{% comment %}<skip>{% endcomment %}q">x</b>']],
            ['HTML inside a table directive', [
                '{% tablerow item in values %}<table><tr><td>',
                '{{ item.name }}', 'é</td></tr></table>{% endtablerow %}',
            ]],
        ],
    };
    for (const lang of [jinjaLanguage, liquidLanguage]) {
        for (const [label, lines] of [...common, ...specific[lang.name]]) {
            emit({kind: 'state', grammar: lang.name, label, lines: lines.map(units), ...snapshot(lines, lang)});
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
