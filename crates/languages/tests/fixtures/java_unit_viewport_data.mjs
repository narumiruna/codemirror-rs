// node crates/languages/tests/fixtures/java_unit_viewport_data.mjs <offline npm archives>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'java-viewport-data-'));
const units = text => text.split('').map(ch => ch.charCodeAt(0));
const emit = row => console.log(JSON.stringify(row));

try {
    const {load, pins, installed} = pinnedModules(archives, scratch);
    // Reject missing archives before the shared loader can fetch them.
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    const exports = await load('@codemirror/lang-java');
    const {java, javaLanguage} = exports;
    const {EditorState, Text} = await load('@codemirror/state');
    const {toggleComment} = await load('@codemirror/commands');
    const {Language, ParseContext, defineLanguageFacet, ensureSyntaxTree, forceParsing, language,
        languageDataProp, syntaxTree} = await load('@codemirror/language');
    assert.deepEqual(Object.keys(exports), ['java', 'javaLanguage']);
    assert.equal(java().language, javaLanguage);
    assert.deepEqual(java().support, []);
    emit({exports: Object.keys(exports), packages: [...installed.keys()].sort().map(name => {
        const {version, integrity} = pins.get(name);
        return {name, version, integrity};
    })});

    // Control publication, not the browser worker or its time budget. This
    // is the actual pinned state field with a fresh, empty parse context.
    Date.now = () => 0;
    function reset(state, parser) {
        const State = state.field(Language.state).constructor;
        const context = ParseContext.create(parser, state, {from: 0, to: 0});
        return state.update({effects: Language.setState.of(new State(context))}).state;
    }
    function publish(state, upto) {
        const view = {state, dispatch(tr) { this.state = this.state.update(tr).state; }};
        assert(forceParsing(view, upto));
        return view.state;
    }
    const alternate = defineLanguageFacet({probe: 'alternate', commentTokens: {line: '//:'}});
    for (const top of ['Program', 'ClassContent']) for (const custom of [false, true]) {
        const stock = top === 'Program' ? javaLanguage : javaLanguage.configure({top});
        const active = custom ? stock.configure({props: [languageDataProp.add({[top]: alternate})]}) : stock;
        const lines = ['/* 😀\r\ud800 */', ...(top === 'Program' ? ['class A {'] : []), '  int x = 0;',
            ...(top === 'Program' ? ['}'] : [])];
        const doc = Text.of(lines), source = doc.toString();
        const at = source.indexOf('int'), split = source.indexOf('😀') + 1, editAt = source.indexOf('0');
        const complete = EditorState.create({doc, selection: {anchor: at}, extensions: [
            EditorState.lineSeparator.of('::'), top === 'Program' && !custom ? java() : active,
            javaLanguage.data.of({probe: 'stock'}),
        ]});
        assert.equal(complete.facet(language), active);
        assert.equal(syntaxTree(complete).length, doc.length);
        function inspect(state) {
            const points = [0, at, state.doc.length];
            let commented = null;
            assert.equal(toggleComment({state, dispatch(tr) {
                commented = tr.newDoc.toJSON().map(units);
            }}), commented !== null);
            return {
                regions: javaLanguage.findRegions(state).map(r => [r.from, r.to]),
                present: points.map(p => javaLanguage.isActiveAt(state, p)),
                probe: points.map(p => state.languageDataAt('probe', p)),
                triggers: points.map(p => state.languageDataAt('indentOnInput', p).map(rule => rule.test('  }'))),
                commented,
            };
        }
        const initial = reset(complete, active.parser);
        const before = inspect(initial);
        assert.equal(syntaxTree(initial).length, 0);
        const staged = ensureSyntaxTree(initial, split);
        assert(staged.length > split && staged.length < at);
        assert.equal(syntaxTree(initial).length, 0);
        const privateStage = inspect(initial);
        const partialState = publish(initial, split);
        assert.equal(syntaxTree(partialState), staged);
        const partial = inspect(partialState);
        assert.deepEqual(partial, inspect(complete));
        const edited = partialState.update({changes: {from: editAt, to: editAt + 1, insert: '1'}}).state;
        const afterEdit = reset(edited, active.parser);
        const cleared = inspect(afterEdit);
        const full = inspect(publish(afterEdit, doc.length));
        assert.deepEqual(before, privateStage);
        assert.deepEqual(before, cleared);
        assert.deepEqual(inspect(initial), before);
        assert.deepEqual(inspect(partialState), partial);
        assert.equal(before.commented, null);
        assert.notEqual(partial.commented, null);
        emit({top, custom, lines: lines.map(units), at, split, editAt, before, privateStage, partial, cleared, full});
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
