// node css_unit_state.mjs <local npm archives> > css_unit_state.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'css-unit-state-'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const emit = row => console.log(JSON.stringify(row));
const span = value => value ? [value.from, value.to] : null;
const offset = error => {
    const match = /^No parse at (\d+)$/.exec(error.message);
    if (!(error instanceof SyntaxError) || !match) throw error;
    return Number(match[1]);
};

try {
    const {load, pins, installed} = pinnedModules(archives, scratch);
    // Prevent the shared loader from downloading anything.
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    const {CharCategory, Compartment, EditorState, Prec, Text} = await load('@codemirror/state');
    const {cssLanguage: css} = await load('@codemirror/lang-css');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {defineLanguageFacet, foldable, forceParsing, getIndentation, language, languageDataProp,
        matchBrackets, syntaxTree} = await load('@codemirror/language');
    const {NodeProp} = await load('@lezer/common');
    const {highlightTree, styleTags, tags} = await load('@lezer/highlight');
    const strictJson = jsonLanguage.configure({strict: true});
    const alternate = defineLanguageFacet({probe: 'alternate'}), marker = new NodeProp();
    const names = new Map(Object.entries(tags).map(([name, tag]) => [tag, name]));
    names.set(tags.constant(tags.className), 'className.constant');
    const complete = state => {
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, state.doc.length, 5000));
        return view.state;
    };
    const nodes = tree => {
        const rows = [];
        let depth = 0;
        tree.iterate({
            enter(n) { rows.push([depth++, n.type.id, n.name, n.from, n.to, n.type.prop(marker) ?? null]); },
            leave() { depth--; },
        });
        return rows;
    };
    const indentPrefixes = ['}', '\ufeff\u00a0\t}', '\r\n}', ' } ', '}\n', '\u0085}', '\ud800}'];
    const stock = css.data.combine([])[0];
    emit({pins: Array.from(installed.keys()).sort().map(name => {
        const {version, integrity} = pins.get(name);
        return [name, version, integrity];
    }), indentPrefixes: indentPrefixes.map(units), matches: indentPrefixes.map(p => stock.indentOnInput.test(p)),
        comments: stock.commentTokens, wordChars: stock.wordChars});

    function metadata(state) {
        const inner = state.doc.toString().indexOf('😀') + 1;
        return {
            regions: css.findRegions(state).map(span),
            presence: [0, inner, state.doc.length].map(at => [-1, 1].map(side => css.isActiveAt(state, at, side))),
            probe: [-1, 1].map(side => state.languageDataAt('probe', inner, side)),
            comments: state.languageDataAt('commentTokens', inner),
            wordChars: state.languageDataAt('wordChars', inner),
            hyphenIsWord: state.charCategorizer(inner)('-') === CharCategory.Word,
            completion: state.languageDataAt('autocomplete', inner).length,
        };
    }
    function snapshot(state) {
        const tree = syntaxTree(state), source = state.doc.toString();
        const folds = [], indents = [], highlights = [];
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
        const brackets = [[source.indexOf('{'), 1], [source.indexOf('calc(') + 4, 1],
            [source.indexOf('()') + 2, -1]].filter(([at]) => at >= 0).map(([at, dir]) => {
            const result = matchBrackets(state, at, dir);
            return [at, dir, result ? [span(result.start), span(result.end), result.matched] : null];
        });
        return {nodes: nodes(tree), folds, indents, highlights, brackets, ...metadata(state)};
    }

    for (const top of ['StyleSheet', 'Styles']) {
        const common = ['--sample: "😀()";', 'width:', '  calc(1px + 2px);'];
        const lines = ['/*😀\ud800\rcontent\n\udc00*/', ...(top === 'StyleSheet' ? [
            '@keyframes slide {', '  from {', ...common.map(line => '    ' + line), '  }', '}',
            'a { color: #AbC; }',
        ] : [...common, 'color: #AbC;']), ''];
        const doc = Text.of(lines);
        const source = doc.toString();
        const strict = css.configure({top, strict: true});
        const marked = strict.configure({props: [
            languageDataProp.add(t => t.name === top ? alternate : undefined),
            marker.add(t => t.name === top ? 7 : t.name === 'ColorLiteral' ? 8 : undefined),
            styleTags({StringLiteral: tags.labelName}),
        ]});
        const noData = strict.configure({props: [languageDataProp.add(t => t.name === top ? null : undefined)]});
        const slot = new Compartment();
        const start = complete(EditorState.create({doc, extensions: [EditorState.lineSeparator.of('|'),
            slot.of([strictJson, strict, Prec.high(strict)]), css.data.of({probe: 'stock'}),
            alternate.of({probe: 'installed'})]}));
        assert.equal(start.facet(language), strict);
        assert.equal(syntaxTree(start).topNode.name, top);
        assert.deepEqual(start.doc.toJSON(), lines);
        const cut = source.indexOf('😀');
        const edited = complete(start.update({changes: {from: cut, to: cut + 1, insert: 'x'},
            effects: slot.reconfigure([marked, strict, strictJson])}).state);
        const cleared = complete(edited.update({effects: slot.reconfigure([noData, strict, strictJson])}).state);
        emit({top, lines: lines.map(units), stock: snapshot(start), edit: [cut, cut + 1, units('x')],
            configured: snapshot(edited), noData: metadata(cleared)});
    }

    // The same units are also checked with different stored line geometry.
    for (const lines of [['a {', '  x: #abc;', '}'], ['a {\n  x: #abc;\n}'], ['a {', '  x: #abc;']]) {
        const state = complete(EditorState.create({doc: Text.of(lines), extensions: css}));
        emit({lines: lines.map(units), recovery: snapshot(state)});
    }

    const handles = {css: css.configure({strict: true}), json: strictJson};
    for (const [from, to, before, valid, invalid] of [
        ['json', 'css', ['["😀", 1]'], ['/*😀\r\ud800*/', 'a { color: #abc; }'], ['/*😀\r\ud800*/', 'a { color: #abc; } [']],
        ['css', 'json', ['/*😀\r\ud800*/', 'a { color: #abc; }'], ['["😀", 1]'], ['["😀", ]']],
        ['css', 'css', ['a { color: #abc; }'], ['a { color: #def; }'], ['a { color: #def; } [']],
    ]) {
        for (const readState of [false, true]) for (const lines of [valid, invalid]) {
            const slot = new Compartment();
            // A language switch first installs the target in the edit transaction.
            const extensions = [slot.of(handles[from])];
            if (readState) extensions.push(EditorState.transactionFilter.of(tr => {
                void tr.state;
                return tr;
            }));
            const start = complete(EditorState.create({doc: Text.of(before), extensions}));
            const retained = syntaxTree(start);
            let phase = 'prepare', outcome;
            try {
                const tr = start.update({changes: {from: 0, to: start.doc.length, insert: Text.of(lines)},
                    effects: from === to ? undefined : slot.reconfigure(handles[to]), selection: {anchor: 1}});
                phase = 'state';
                const result = complete(tr.state);
                assert.equal(result.facet(language), handles[to]);
                outcome = {nodes: nodes(syntaxTree(result))};
                assert.deepEqual(result.doc.toJSON(), lines);
            } catch (error) {
                outcome = {phase, offset: offset(error)};
            }
            assert.equal('nodes' in outcome, lines === valid, JSON.stringify({from, to, readState, outcome}));
            assert.equal(syntaxTree(start), retained);
            assert.deepEqual(start.doc.toJSON(), before);
            emit({from, to, before: before.map(units), lines: lines.map(units), readState, outcome});
        }
    }
    const invalid = ['/*\ud800😀*/', 'a { color: #abc; } ['];
    let error;
    assert.throws(() => complete(EditorState.create({doc: Text.of(invalid), extensions: handles.css})), e => {
        error = offset(e);
        return true;
    });
    emit({lines: invalid.map(units), initialError: error});
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
