// node crates/parity-tests/tests/fixtures/xml_schema_commit_keys.mjs <local-archive-root>
import assert from 'node:assert/strict';
import {appendFileSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'xml-schema-commit-keys-'));
const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
const nullableUnits = s => s == null ? null : units(s);
const keys = option => option?.commitCharacters?.map(units) ?? null;
try {
    const {pins, install, load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    assert.equal(pins.get('@codemirror/lang-xml').version, '6.1.0');
    // Expose the real ready-result and keydown paths without starting a DOM view.
    appendFileSync(install('@codemirror/autocomplete').url,
        '\nexport {ActiveResult, setActiveEffect, commitCharacters};\n');
    const {ActiveResult, setActiveEffect, commitCharacters, autocompletion, CompletionContext,
        pickedCompletion, selectedCompletion, startCompletion} = await load('@codemirror/autocomplete');
    const {EditorState, Text, Transaction} = await load('@codemirror/state');
    const {forceParsing} = await load('@codemirror/language');
    const {xml, completeFromSchema} = await load('@codemirror/lang-xml');
    const elements = [{name: 'ns:root', attributes: ['xmlns:ns'],
        completion: {label: 'ignored', apply: 'ns:root', commitCharacters: ['>', '😀', '\ud800']}}];
    const attributes = [{name: 'xmlns:ns', global: true, values: [
        {label: 'urn:example', apply: '"urn:example:😀"', commitCharacters: [' ']},
        {label: '"other"', commitCharacters: []},
    ], completion: {commitCharacters: ['=']}}];
    const independent = completeFromSchema(elements, attributes);
    for (const [name, marked, explicit, key] of [
        ['qualified open name', '<ns:ro¦', false, '>'],
        ['explicit open tag', '¦ ', true, '>'],
        ['non-BMP key does not commit', '<ns:ro¦', false, '😀'],
        ['single surrogate key commits', '<ns:ro¦', false, '\ud800'],
        ['namespace declaration', '<ns:root xmlns:n¦', false, '='],
        ['namespace value replaces the following quote', '<ns:root xmlns:ns="urn¦">', false, ' '],
        ['explicit empty keys stay empty', '<ns:root xmlns:ns="ot¦">', false, ' '],
        ['close name consumes the following delimiter', '<ns:root></ns:ro¦>', false, '>'],
        ['explicit closer keeps keys when setting boost', '<ns:root>¦', true, '>'],
        ['unknown closer has no keys', '<other>¦', true, '>'],
    ]) {
        const lines = ['<!-- 😀\udc00\r -->', marked.replace('¦', '')];
        const pos = lines[0].length + 1 + marked.indexOf('¦');
        const initial = EditorState.create({doc: Text.of(lines), selection: {anchor: pos}, extensions: [
            xml({elements, attributes, autoCloseTags: false}), autocompletion(),
            EditorState.lineSeparator.of('||'),
        ]});
        const trace = [];
        const view = {state: initial, dispatch(spec) {
            const tr = this.state.update(spec);
            this.state = tr.state;
            const item = tr.annotation(pickedCompletion);
            if (item) trace.push({label: units(item.label), keys: keys(item),
                event: tr.annotation(Transaction.userEvent), scroll: tr.scrollIntoView,
                lines: tr.newDoc.toJSON().map(units), caret: tr.newSelection.main.head});
        }};
        assert(forceParsing(view, initial.doc.length, Infinity), name);
        const {state} = view;
        const [source] = state.languageDataAt('autocomplete', pos);
        const context = new CompletionContext(state, pos, explicit);
        const result = source(context), direct = independent(context);
        assert.deepEqual(result, direct);
        const {from, to = pos} = result;
        assert(startCompletion(view));
        view.dispatch({effects: setActiveEffect.of([new ActiveResult(source, explicit, pos, result, from, to)])});
        const option = selectedCompletion(view.state);
        assert(option, name);
        assert.equal(commitCharacters.inner.domEventHandlers.keydown({key}, view), false);
        console.log(JSON.stringify({name, lines: lines.map(units), pos, explicit, key: units(key),
            from, to: result.to ?? null, selected: units(option.label),
            options: result.options.map(o => [units(o.label), nullableUnits(o.apply), keys(o)]), trace}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
