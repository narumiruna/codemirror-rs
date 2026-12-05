// node crates/languages/tests/fixtures/xml_schema_frontmatter_utf16.mjs <local-archive-root>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'xml-schema-frontmatter-utf16-'));
const units = s => s == null ? null : s.split('').map(c => c.charCodeAt(0));
const now = Date.now;
try {
    const {pins, load} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const path = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(path), `missing offline archive: ${path}`);
    }
    assert.equal(pins.get('@codemirror/lang-xml').version, '6.1.0');
    assert.equal(pins.get('@codemirror/lang-yaml').version, '6.1.3');
    const {xml, xmlLanguage} = await load('@codemirror/lang-xml');
    const {yamlFrontmatter, yamlLanguage} = await load('@codemirror/lang-yaml');
    const {Compartment, EditorState, Text} = await load('@codemirror/state');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {languageDataProp, syntaxTreeAvailable} = await load('@codemirror/language');
    Date.now = () => 1;
    const config = {autoCloseTags: false, elements: [
        {name: 'root', top: true, children: ['leaf'], textContent: ['yes', '\udc00'], attributes: ['mode'],
            completion: {detail: 'r\ud800'}},
        {name: 'leaf'}, {name: 'ns:😀', children: ['leaf', 'leaf']},
    ], attributes: [{name: 'mode', values: ['one', {label: '\udc00', apply: '"\ud800"'}]}]};
    const content = xml(config);
    const mounted = yamlFrontmatter({content});
    const parserOnly = yamlFrontmatter({content: xmlLanguage});
    const sources = (state, pos, side) => state.languageDataAt('autocomplete', pos, side);
    const run = (source, state, pos, explicit) => source(new CompletionContext(state, pos, explicit));
    const source = sources(EditorState.create({extensions: content}), 0)[0];
    const options = new Map();
    const id = option => {
        if (!options.has(option)) options.set(option, options.size);
        return options.get(option);
    };
    const header = ['---', 'title: 😀\ud800', '---'];
    for (const [name, marked, explicit = false, separator = null, standalone = false] of [
        ['open name in body', [...header, '<ro¦ot/>']],
        ['header', ['---', 'title: 😀¦\ud800', '---', '<root/>'], true],
        ['closing fence', ['---', header[1], '--¦-', '<root/>'], true],
        ['left side at body start', [...header, '¦<root/>'], true],
        ['empty body', [...header, '¦'], true],
        ['no header at start', ['¦<r'], true],
        ['no header inside body', ['<r¦']],
        ['open name with repeated child', [...header, '<ns:😀>x\ud800<le¦af/></ns:😀>']],
        ['attribute name', [...header, '<root mo¦de="one"/>']],
        ['value consumes quote', [...header, '<root mode="o\ud800¦"/>']],
        ['caret splits pair in value', [...header, '<root mode="\ud83d¦\ude00"/>']],
        ['close name consumes delimiter', [...header, '<root></r¦>']],
        ['separator is not a close delimiter', [...header, '<root></r¦', '>'], false, '>'],
        ['unknown close options are not retained', [...header, '<unknown></u¦>']],
        ['implicit text at body end', [...header, '<root>¦']],
        ['explicit text at body end', [...header, '<root>' + ' '.repeat(18), '¦'], true, ' \r\n '],
        ['rendered break is not whitespace', [...header, '<root>', '¦'], true, '::'],
        ['explicit at end of closed body', [...header, '<root/>¦'], true],
        ['same option in standalone XML', ['<r¦'], false, null, true],
    ]) {
        const line = marked.findIndex(s => s.includes('¦'));
        const pos = marked.slice(0, line).reduce((len, s) => len + s.length + 1, 0) + marked[line].indexOf('¦');
        const lines = marked.map(s => s.replace('¦', ''));
        const doc = Text.of(lines);
        const separators = separator === null ? [] : EditorState.lineSeparator.of(separator);
        const state = EditorState.create({doc, extensions: [standalone ? content : mounted, separators]});
        assert(syntaxTreeAvailable(state, doc.length), name);
        const before = sources(state, pos), after = sources(state, pos, 1);
        for (const active of [before, after]) assert.deepEqual(active, active.length ? [source] : [], name);
        if (!standalone) {
            const explicitSupport = EditorState.create({doc, extensions: [parserOnly, content.support, separators]});
            assert.deepEqual(sources(explicitSupport, pos), before, name);
            assert.deepEqual(sources(explicitSupport, pos, 1), after, name);
        }
        if (name === 'left side at body start') {
            // Manual invocation does not check activation. Stock completion uses
            // languageDataAt with the default (left) side and does not call this.
            assert.equal(run(source, state, pos, true).options[0].label, '<root');
            assert.equal(before.length, 0);
            assert.equal(after.length, 1);
        }
        const result = before.length ? run(before[0], state, pos, explicit) : null;
        const again = before.length ? run(before[0], state, pos, explicit) : null;
        assert.deepEqual(again, result, name);
        console.log(JSON.stringify({name, lines: lines.map(units), pos, explicit, separator: units(separator), standalone,
            before: before.length, after: after.length, result: result && {
                from: result.from, to: result.to ?? null, filter: result.filter ?? true,
                valid: result.validFor.test(state.sliceDoc(result.from, result.to ?? pos)),
                options: result.options.map(({label, type, detail, apply, boost}) =>
                    [units(label), units(type), units(detail), units(apply), boost ?? null]),
                first: result.options.map(id), again: again.options.map(id),
            }}));
    }

    const parser = new Compartment(), support = new Compartment();
    const doc = Text.of([...header, '<r']);
    const initial = EditorState.create({doc, extensions: [parser.of(parserOnly), support.of(content.support)]});
    const unsupported = yamlFrontmatter({content: yamlLanguage});
    const withoutData = yamlFrontmatter({content: xmlLanguage.configure({props: [
        languageDataProp.add(type => type.isTop ? null : undefined),
    ]})});
    const currentSources = state => sources(state, state.doc.length);
    for (const extension of [unsupported, withoutData, []]) {
        const state = initial.update({effects: parser.reconfigure(extension)}).state;
        assert.deepEqual(currentSources(state), []);
        assert.deepEqual(currentSources(state.update({effects: parser.reconfigure(parserOnly)}).state), [source]);
    }
    const shifted = initial.update({changes: {from: 4, insert: '😀'}}).state;
    assert.deepEqual(currentSources(shifted), [source]);
    const original = run(source, initial, doc.length, false);
    const moved = run(source, shifted, shifted.doc.length, false);
    assert.equal(moved.from, original.from + 2);
    assert.equal(moved.options[0], original.options[0]);
    const detached = shifted.update({effects: support.reconfigure([])}).state;
    assert.deepEqual(currentSources(detached), []);
    const replacement = detached.update({effects: support.reconfigure(xml(config).support)}).state;
    const [newSource] = currentSources(replacement);
    assert.notEqual(newSource, source);
    assert.notEqual(run(newSource, replacement, replacement.doc.length, false).options[0], moved.options[0]);
    assert.deepEqual(currentSources(initial), [source]);
} finally {
    Date.now = now;
    rmSync(scratch, {recursive: true, force: true});
}
