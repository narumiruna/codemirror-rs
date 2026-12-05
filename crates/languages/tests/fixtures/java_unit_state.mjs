// node java_unit_state.mjs <local npm archives> > java_unit_state.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'java-unit-state-'));
const units = text => text.split('').map(ch => ch.charCodeAt(0));
const emit = row => console.log(JSON.stringify(row));
try {
    const {load, pins} = pinnedModules(archives, scratch);
    // The shared loader may download missing archives. Check them before loading.
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    const {Compartment, EditorState, Prec} = await load('@codemirror/state');
    const {defineLanguageFacet, forceParsing, language, languageDataProp, matchBrackets, syntaxTree} =
        await load('@codemirror/language');
    const {selectParentSyntax} = await load('@codemirror/commands');
    const {javaLanguage: java} = await load('@codemirror/lang-java');
    const {jsonLanguage: json} = await load('@codemirror/lang-json');
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {NodeProp} = await load('@lezer/common');
    const {highlightTree, styleTags, tags} = await load('@lezer/highlight');
    const alternate = defineLanguageFacet({probe: 'alternate'}), marker = new NodeProp();
    emit({comments: java.data.combine([])[0].commentTokens});
    const span = value => value && [value.from, value.to];
    const sides = [-1, 1];
    function complete(state) {
        if (!state.facet(language)) return state;
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, state.doc.length, 5000));
        return view.state;
    }
    function presence(state, positions) {
        return {
            regions: java.findRegions(state).map(span),
            present: positions.map(at => sides.map(side => java.isActiveAt(state, at, side))),
            probe: positions.map(at => sides.map(side => state.languageDataAt('probe', at, side))),
        };
    }
    function snapshot(state) {
        const source = state.doc.toString(), active = state.facet(language), rows = [];
        const tree = syntaxTree(state);
        let depth = 0;
        if (active) tree.iterate({
            enter(n) { rows.push([depth++, n.type.id, n.name, n.from, n.to, n.type.prop(marker) ?? null]); },
            leave() { depth--; },
        });
        const out = {active: active?.name ?? null, rows, units: units(source), lines: state.doc.lines,
            ...presence(state, [0, source.indexOf('😀') + 1, state.doc.length])};
        return out;
    }
    function services(state, at, open) {
        const brackets = [open, at + 1].map(pos => {
            const result = matchBrackets(state, pos, 1);
            return result && [span(result.start), span(result.end), result.matched];
        });
        const highlights = [];
        const highlighter = {style: ls => ls.includes(tags.labelName) ? 'labelName' :
            ls.includes(tags.string) ? 'string' : null};
        highlightTree(syntaxTree(state), highlighter, (from, to, style) => highlights.push([from, to, style]));
        const view = {state, dispatch(tr) { view.state = tr.state; }};
        assert(selectParentSyntax(view));
        return {brackets, highlights, parent: view.state.selection.toJSON()};
    }
    for (const top of ['Program', 'ClassContent']) {
        const strict = java.configure({top, strict: true}, top);
        const marked = strict.configure({props: [
            // Change only the selected top. The other top still has stock data.
            languageDataProp.add(t => t.name === top ? alternate : undefined),
            marker.add(t => t.name === top ? 7 : t.name === 'Definition' ? 8 : undefined),
            styleTags({StringLiteral: tags.labelName}),
        ]}, `${top} marked`);
        const jsonStrict = json.configure({strict: true});
        const slot = new Compartment();
        const body = 'String s = "😀()"; int m() { return (1); }';
        const source = ['// 😀\r kept\r\n/*more*/', top === 'Program' ? `class A { ${body} }` : body].join('|');
        const pos = source.lastIndexOf('😀') + 1;
        const open = source.indexOf('(1)');
        const stock = complete(EditorState.create({doc: source, selection: {anchor: pos}, extensions: [
            EditorState.lineSeparator.of('|'), slot.of([jsonStrict, Prec.high(strict)]),
            java.data.of({probe: 'stock'}), alternate.of({probe: 'installed'}),
        ]}));
        assert.equal(stock.facet(language), strict);
        assert.deepEqual(units(stock.doc.toString()), units(source.replace('|', '\n')));
        assert.equal(stock.doc.lines, 2);
        emit({top, step: 'stock', source: units(source), pos, open, ...snapshot(stock), services: services(stock, pos, open)});

        const invalid = {from: open + 1, to: open + 2, insert: '@'};
        let error;
        assert.throws(() => complete(stock.update({changes: invalid,
            effects: slot.reconfigure(marked), selection: {anchor: 0}}).state), e => {
            const match = /^No parse at (\d+)$/.exec(e.message);
            if (!(e instanceof SyntaxError) || !match) return false;
            error = Number(match[1]);
            return true;
        });
        emit({top, step: 'reject', edit: [invalid.from, invalid.to, units(invalid.insert)], error});

        const change = {from: pos - 1, to: pos + 1, insert: 'x😀'};
        const edited = complete(stock.update({changes: change}).state);
        emit({top, step: 'edit', edit: [change.from, change.to, units(change.insert)], ...snapshot(edited)});
        const configured = complete(edited.update({effects: slot.reconfigure([marked, strict, jsonStrict])}).state);
        const configuredPos = pos + 1;
        const selected = configured.update({selection: {anchor: configuredPos}}).state;
        emit({top, step: 'configured', pos: configuredPos, open: open + 1, ...snapshot(configured),
            services: services(selected, configuredPos, open + 1)});
        const restored = complete(configured.update({effects: slot.reconfigure([strict, jsonStrict])}).state);
        emit({top, step: 'restore', ...snapshot(restored)});
        const jsonDoc = '["😀", 1]';
        const replacement = {from: 0, to: restored.doc.length, insert: jsonDoc};
        const other = complete(restored.update({changes: replacement, effects: slot.reconfigure([jsonStrict, strict])}).state);
        assert.equal(other.facet(language), jsonStrict);
        assert.throws(() => complete(other.update({effects: slot.reconfigure([strict, jsonStrict])}).state), SyntaxError);
        emit({top, step: 'other', edit: [0, replacement.to, units(jsonDoc)], ...snapshot(other)});
        emit({top, step: 'detach', ...snapshot(other.update({effects: slot.reconfigure([])}).state)});
    }
    const raw = '// 😀\udc00\r\nclass A { int y; }';
    const recovered = complete(EditorState.create({doc: raw, extensions: java}));
    assert(syntaxTree(recovered).toString().includes('⚠'));
    emit({step: 'recover', source: units(raw), ...snapshot(recovered)});

    const header = '---\nkey: 😀\n---\n', body = 'int x;';
    const points = [header.length - 1, header.length, header.length + 1, header.length + body.length];
    const member = java.configure({top: 'ClassContent', strict: true});
    for (const replaced of [false, true]) {
        const content = replaced ? member.configure({props: [
            languageDataProp.add(t => t.name === 'ClassContent' ? alternate : undefined),
        ]}) : member;
        const state = complete(EditorState.create({doc: header + body, extensions: [
            yamlFrontmatter({content}), member, java.data.of({probe: 'stock'}), alternate.of({probe: 'installed'}),
        ]}));
        emit({mount: replaced, source: units(header + body), points, ...presence(state, points)});
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
