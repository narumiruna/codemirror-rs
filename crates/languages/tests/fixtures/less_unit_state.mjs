// node less_unit_state.mjs <local-archive-root> > less_unit_state.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const span = value => value ? [value.from, value.to] : null;
const emit = row => console.log(JSON.stringify(row));
const strictOffset = error => {
    const match = /^No parse at (\d+)$/.exec(error.message);
    if (!(error instanceof SyntaxError) || !match) throw error;
    return Number(match[1]);
};

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'less-unit-state-'));
try {
    const {pins, installed, load} = pinnedModules(archives, scratch);
    // The shared loader verifies SHA512. Require local archives to avoid downloads.
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    assert.equal(pins.get('@codemirror/lang-less').version, '6.0.2');
    const {CharCategory, Compartment, EditorState, Prec, Text} = await load('@codemirror/state');
    const {lessLanguage: less} = await load('@codemirror/lang-less');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {defineLanguageFacet, foldable, forceParsing, getIndentation, language, languageDataProp,
        matchBrackets, syntaxTree} = await load('@codemirror/language');
    const {NodeProp} = await load('@lezer/common');
    const {highlightTree, styleTags, tags} = await load('@lezer/highlight');
    const strict = less.configure({strict: true});
    const strictJson = jsonLanguage.configure({strict: true});
    const alternate = defineLanguageFacet({probe: 'alternate'}), marker = new NodeProp();
    const names = new Map(Object.entries(tags).map(([name, tag]) => [tag, name]));
    names.set(tags.constant(tags.className), 'className.constant');
    names.set(tags.special(tags.variableName), 'variableName.special');
    names.set(tags.special(tags.string), 'string.special');

    function complete(state) {
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, state.doc.length, 5000));
        return view.state;
    }
    function nodes(tree) {
        const rows = [];
        let depth = 0;
        tree.iterate({
            enter(n) { rows.push([depth++, n.type.id, n.name, n.from, n.to, n.type.prop(marker) ?? null]); },
            leave() { depth--; },
        });
        return rows;
    }
    function metadata(state) {
        const inner = state.doc.toString().indexOf('😀') + 1;
        return {
            regions: less.findRegions(state).map(span),
            presence: [0, inner, state.doc.length].map(at => [-1, 1].map(side => less.isActiveAt(state, at, side))),
            probe: [-1, 1].map(side => state.languageDataAt('probe', inner, side)),
            comments: state.languageDataAt('commentTokens', inner),
            wordChars: state.languageDataAt('wordChars', inner),
            categories: ['@', '-', '$'].map(ch => state.charCategorizer(inner)(ch) === CharCategory.Word),
            completion: state.languageDataAt('autocomplete', inner).length,
        };
    }
    function snapshot(state) {
        const tree = syntaxTree(state), source = state.doc.toString();
        assert.equal(tree.length, state.doc.length);
        const folds = [], indents = [], highlights = [], brackets = [];
        for (let n = 1; n <= state.doc.lines; n++) {
            const {from, to} = state.doc.line(n);
            folds.push(span(foldable(state, from, to)));
            indents.push(getIndentation(state, from) ?? null);
        }
        highlightTree(tree, {style(list) {
            return list.map(tag => {
                assert(names.has(tag), `unknown tag: ${tag}`);
                return names.get(tag);
            }).join(' ') || null;
        }}, (from, to, style) => {
            const last = highlights.at(-1);
            if (last && last[1] === from && last[2] === style) last[1] = to;
            else highlights.push([from, to, style]);
        });
        for (let i = 0; i < source.length; i++) {
            const dir = '([{'.includes(source[i]) ? 1 : ')]}'.includes(source[i]) ? -1 : 0;
            if (!dir) continue;
            const at = i + (dir < 0 ? 1 : 0);
            const m = matchBrackets(state, at, dir);
            brackets.push([at, dir, m ? [span(m.start), span(m.end), m.matched] : null]);
        }
        return {nodes: nodes(tree), folds, indents, highlights, brackets, ...metadata(state)};
    }

    const indentPrefixes = ['}', '\ufeff\u00a0\t}', '\r\n}', '\u2028\u2029}', '\u1680\u200a\u202f\u205f\u3000}',
        '', ' } ', '}\n', '\u0085}', '\u180e}', '\u200b}', '\ud800}', '\udc00}', 'x}'];
    const stockData = less.data.combine([])[0];
    emit({pins: Array.from(installed.keys()).sort().map(name => {
        const {version, integrity} = pins.get(name);
        return [name, version, integrity];
    }), indentPrefixes: indentPrefixes.map(units), matches: indentPrefixes.map(p => stockData.indentOnInput.test(p)),
        comments: stockData.commentTokens, wordChars: stockData.wordChars});

    const lines = ['/*😀\rcontent\n*/', '// 😀\rstill comment', '@base: 2px;', '@keyframes slide {', '  from {',
        '    --sample: "😀()\\\ud800";', '    width:', '      fn(', '        @base, 2px);', '    link: url(a😀);', '  }', '}',
        'a[title="x"] { color: #AbC; x: $theme[key]; }', ''];
    const doc = Text.of(lines);
    const marked = strict.configure({props: [
        languageDataProp.add(t => t.isTop ? alternate : undefined),
        marker.add(t => t.isTop ? 7 : t.name === 'Unit' ? 8 : undefined),
        styleTags({StringLiteral: tags.labelName}),
    ]});
    const noData = strict.configure({props: [languageDataProp.add(t => t.isTop ? null : undefined)]});
    const slot = new Compartment();
    const start = complete(EditorState.create({doc, extensions: [EditorState.lineSeparator.of('|'),
        slot.of([strictJson, strict, Prec.high(strict)]), less.data.of({probe: 'stock'}),
        alternate.of({probe: 'installed'})]}));
    assert.equal(start.facet(language), strict);
    assert.deepEqual(start.doc.toJSON(), lines);
    // Replace only the high surrogate. The remaining low surrogate is escaped.
    const cut = doc.toString().indexOf('😀()'), insert = '\\';
    const edited = complete(start.update({changes: {from: cut, to: cut + 1, insert},
        effects: slot.reconfigure([marked, strict, strictJson])}).state);
    const cleared = complete(edited.update({effects: slot.reconfigure([noData, strict, strictJson])}).state);
    emit({lines: lines.map(units), stock: snapshot(start), edit: [cut, cut + 1, units(insert)],
        configured: snapshot(edited), noData: metadata(cleared)});

    // Compare the same parser input with different stored-line geometry, then a repair.
    for (const lines of [
        ['a {', '  x: #abc;', '}'],
        ['a {\n  x: #abc;\n}'],
        ['  .a {', '    x: (2', '    );', '    y: fn(2', '    );', '  }'],
        ['//😀\r', 'a {x: 1 + ; y:3}'],
    ]) {
        const state = complete(EditorState.create({doc: Text.of(lines), extensions: less}));
        emit({lines: lines.map(units), standalone: snapshot(state)});
    }

    const handles = {less: strict, json: strictJson};
    const lessDoc = ['//😀\r', 'a { x: "\\\ud800"; }'];
    for (const [from, to, before, valid, invalid] of [
        ['json', 'less', ['["😀", 1]'], lessDoc, [lessDoc[0], lessDoc[1] + ' [']],
        ['less', 'json', lessDoc, ['["😀", 1]'], ['["😀", ]']],
        ['less', 'less', lessDoc, [lessDoc[0], 'a { x: #def; }'], [lessDoc[0], 'a { x: #def; } [']],
    ]) {
        for (const readState of [false, true]) for (const lines of [valid, invalid]) {
            const slot = new Compartment();
            const extensions = [slot.of(handles[from])];
            if (readState) extensions.push(EditorState.transactionFilter.of(tr => {
                void tr.state;
                return tr;
            }));
            const start = complete(EditorState.create({doc: Text.of(before), extensions}));
            const retained = syntaxTree(start);
            let phase = 'prepare', outcome;
            try {
                // Two concurrent specs: the target must parse the accepted new document.
                const tr = start.update({effects: from === to ? undefined : slot.reconfigure(handles[to])},
                    {changes: {from: 0, to: start.doc.length, insert: Text.of(lines)}, selection: {anchor: 1}});
                phase = 'state';
                const result = complete(tr.state);
                assert.equal(result.facet(language), handles[to]);
                outcome = {nodes: nodes(syntaxTree(result))};
                assert.deepEqual(result.doc.toJSON(), lines);
            } catch (error) {
                outcome = {phase, offset: strictOffset(error)};
            }
            assert.equal('nodes' in outcome, lines === valid, JSON.stringify({from, to, readState, outcome}));
            assert.equal(syntaxTree(start), retained);
            assert.deepEqual(start.doc.toJSON(), before);
            emit({from, to, before: before.map(units), lines: lines.map(units), readState, outcome});
        }
    }
    const invalid = ['/*😀\r*/', 'a { x: "\\\udc00"; } ['];
    let error;
    assert.throws(() => complete(EditorState.create({doc: Text.of(invalid), extensions: strict})), e => {
        error = strictOffset(e);
        return true;
    });
    emit({lines: invalid.map(units), initialError: error});
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
