// node crates/languages/tests/fixtures/xml_schema_utf16.mjs <local-archive-root> [--identity]
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const [, , archiveRoot, mode, ...rest] = process.argv;
assert(archiveRoot && (!mode || mode === '--identity') && !rest.length, 'provide local npm archives');
const archives = resolve(archiveRoot);
const scratch = mkdtempSync(join(tmpdir(), 'xml-schema-utf16-'));
const units = s => s == null ? null : Array.from({length: s.length}, (_, i) => s.charCodeAt(i));

const elements = [
    {name: 'root', top: true, children: ['zeta', 'missing', 'alpha', '\udc00', 'zeta'],
        textContent: ['yes', '\udc00'],
        completion: {label: 'ignored', type: 'node', detail: 'd\ud800', boost: 0, apply: '<custom>',
            displayLabel: 'R😀', sortText: 'a', info: 'i\udc00', section: {name: 'tags', rank: 4}},
        attributes: ['shared', 'undeclared', {name: 'mode', values: [
            'one', '\udc00', {label: 'okay', apply: '"custom\ud800"', detail: 'override'},
            {label: '"open"', type: 'enum'},
        ]}]},
    {name: 'alpha', children: [], attributes: [{name: 'mode', values: []}]},
    {name: 'zeta', completion: {detail: 'first'}},
    {name: 'envelope', top: true},
    {name: 'zeta', completion: {detail: 'last'}},
    {name: '\udc00', children: ['alpha']},
    {name: '�', children: ['envelope']},
    {name: 'ns:😀', children: ['zeta']},
];
const attributes = [
    {name: 'shared', values: ['first'], completion: {detail: 'first'}},
    {name: 'z-global', global: true},
    {name: 'a-global', global: true, completion: {type: 'flag'}},
    {name: 'shared', values: ['last'], completion: {detail: 'last'}},
    {name: 'mode', values: ['fallback']},
    {name: '\ud800', values: ['raw']},
    {name: 'ns:😀', values: ['astral']},
];
const probes = ['', 'x', ':_.-09Az', 'x/', '\u00b6', '\u00b7', '\ud800', '\udc00', '😀', '\uffff',
    '<', '</', '</\ud800', '<x>', '<x\n', '<//', '&amp', 'x\n', '"', '"x"', '"x"\n', '"\ud800\nd',
    '"""', "'x", '"x\r\ny', '"x"y'];
const summarize = ({label, type, detail, boost, apply, displayLabel, sortText, info, section}) =>
    [units(label), units(type), units(detail), boost ?? null, units(apply), units(displayLabel),
        units(sortText), units(info), section ? [units(section.name), section.rank ?? null] : null];

try {
    const {pins, load} = pinnedModules(archives, scratch);
    // Refuse to call the loader unless every archive is already local.
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    assert.equal(pins.get('@codemirror/lang-xml').version, '6.1.0');
    const {completeFromSchema, xml} = await load('@codemirror/lang-xml');
    const {EditorState, Text} = await load('@codemirror/state');
    const {syntaxTreeAvailable} = await load('@codemirror/language');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {EditorView} = await load('@codemirror/view');
    assert.equal(EditorState.create({extensions:[xml()]}).facet(EditorView.inputHandler).length, 1);
    const schemas = {
        full: {elements, attributes},
        empty: {elements: [], attributes: []},
        allTop: {elements:elements.map(e => ({...e, top:false})), attributes},
        duplicates: {elements: [
            {name: 'same'}, {name: 'same', textContent: ['yes', 'yes'],
                attributes: ['flag', 'extra', 'extra', {name: 'flag'}]},
        ], attributes: [
            {name: 'flag', global: true, values: ['on', 'on', {label: '"on"'}, {label: '"on"'}]},
            {name: 'flag', global: true},
        ]},
    };
    const sources = Object.fromEntries(Object.entries(schemas).map(([name, schema]) =>
        [name, completeFromSchema(schema.elements, schema.attributes)]));
    const extensions = Object.fromEntries(Object.entries(schemas).map(([name, schema]) =>
        [name, xml({...schema, autoCloseTags:false})]));
    const seen = Object.fromEntries(Object.keys(schemas).map(name => [name, new Map()]));
    if (!mode) console.log(JSON.stringify({probes: probes.map(units)}));
    for (const [name, marked, {explicit = false, separator = null, schema = 'full'} = {}] of [
        ['empty explicit', ['¦'], {explicit: true}],
        ['empty implicit', ['¦']],
        ['no top restrictions', ['<¦'], {schema: 'allTop'}],
        ['open name begins after delimiter', ['<¦']],
        ['open name replaces to caret only', ['<ro¦ot>']],
        ['open name at end', ['<root¦']],
        ['open options empty', ['<r¦'], {schema: 'empty'}],
        ['configured children in schema order', ['<root><¦</root>']],
        ['configured no children', ['<alpha><¦</alpha>']],
        ['unlisted parent falls back to all', ['<unknown><¦</unknown>']],
        ['bad parent without a name', ['< ><¦']],
        ['lone surrogate is not a tag name in the pin', ['<\udc00><¦']],
        ['replacement-character parent differs', ['<�><¦']],
        ['configured astral namespace parent', ['<ns:😀><¦']],
        ['mixed pairs before nested tag', ['😀\ud800<root>😀<al¦pha/>']],
        ['caret splits pair in tag name', ['<a\ud83d¦\ude00b>']],
        ['close name with delimiter', ['<root>\ud800</r¦>']],
        ['close name leaves remaining suffix', ['<root></ro¦ot>']],
        ['close name without delimiter', ['<root></r¦']],
        ['bare close delimiter', ['<root></¦>']],
        ['bare close delimiter at EOF', ['<root></¦']],
        ['orphan closer', ['</x¦>']],
        ['close tag without a parsed name (lone high)', ['<\ud800></¦>']],
        ['close tag without a parsed name (lone low)', ['<\udc00></x¦>']],
        ['close name preserves pair', ['<😀></x¦>']],
        ['close name uses recovered units after lone high', ['<\ud800:r></x¦>']],
        ['do not use configured separator as closer', ['<root></r¦', '>'], {separator: '>'}],
        ['explicit in element starts with closer', ['<root>¦'], {explicit: true}],
        ['explicit in closed element omits closer', ['<root>¦</root>'], {explicit: true}],
        ['explicit context has no name after lone high', ['<\ud800>¦'], {explicit: true}],
        ['implicit in element', ['<root>¦']],
        ['explicit after self close', ['<root/>¦'], {explicit: true}],
        ['after inner close ascends', ['<root><alpha></alpha>¦'], {explicit: true}],
        ['attribute name inside token', ['<root sh¦ared="a"/>']],
        ['name options retain globals first and unknown locals', ['<root ¦>']],
        ['unknown tag gets only globals', ['<unlisted ¦>']],
        ['after first attribute', ['<root shared="a" ¦>']],
        ['attribute equals', ['<root mode=¦>']],
        ['duplicate attribute value definition uses last', ['<root shared="¦"/>']],
        ['attribute value requires a parsed name (lone high)', ['<root \ud800="x¦"/>']],
        ['attribute name lookup uses astral namespace units', ['<root ns:😀="x¦"/>']],
        ['caret splits pair in value', ['<root mode="\ud83d¦\ude00"/>']],
        ['attribute replaces double quote', ['<root mode="o¦"/>']],
        ['attribute leaves single quote', ["<root mode='o¦'/>"], {explicit: true}],
        ['attribute with configured separator as a quote', ['<root mode="o¦', '"/>'], {separator: '"'}],
        ['quotes left of the value caret', ['<root mode="abc"¦ />']],
        ['global value fallback on unknown tag', ['<unlisted mode="f¦"/>']],
        ['inline empty values shadow global', ['<alpha mode="f¦"/>']],
        ['unknown attribute has no values', ['<root undefined=¦/>']],
        ['not an entity source', ['<root>&a¦</root>']],
        ['not an entity source without a schema', ['<root>&a¦</root>'], {schema: 'empty', explicit: true}],
        ['inside comment', ['<root><!-- <¦ --></root>'], {explicit: true}],
        ['inside CDATA', ['<root><![CDATA[<¦]]></root>'], {explicit: true}],
        ['inside processing instruction', ['<?work ¦?>'], {explicit: true}],
        ['text window exactly 19 units', ['<root>' + ' '.repeat(19) + '¦'], {explicit: true}],
        ['text window exactly 20 units', ['<root>' + ' '.repeat(20) + '¦'], {explicit: true}],
        ['whitespace matches ECMAScript', ['<root>\u00a0\ufeff\u2028\u2029¦'], {explicit: true}],
        ['NEL is not ECMAScript whitespace', ['<root>\u0085¦'], {explicit: true}],
        ['unpaired unit stops text values', ['<root>\ud800¦'], {explicit: true}],
        ['stored break coordinate shorter than rendering', ['<root>' + ' '.repeat(18), '¦'],
            {separator: ' \r\n ', explicit: true}],
        ['stored break renders as non-whitespace', ['<root>\r\n', '¦'], {separator: '::', explicit: true}],
        ['stored break renders as lone surrogate', ['<root>', '¦'], {separator: '\ud800', explicit: true}],
        ['literal LF CRLF and CR are not stored breaks', ['<root>\n\r\n\r¦'], {separator: '::', explicit: true}],
        ['stored break exact 20 units', ['<root>' + ' '.repeat(19), '¦'], {separator: '\n', explicit: true}],
        ['unknown close name', ['<unknown></u¦>']],
        ['unknown explicit closer', ['<unknown>¦'], {explicit: true}],
        ['equal elements are distinct entries', ['<sa¦'], {schema: 'duplicates'}],
        ['equal attributes and named references', ['<same ¦>'], {schema: 'duplicates'}],
        ['equal values are distinct entries', ['<same flag="o¦"/>'], {schema: 'duplicates'}],
        ['equal text choices are distinct entries', ['<same>¦'], {schema: 'duplicates', explicit: true}],
        ['close name for last duplicate', ['<same></s¦>'], {schema: 'duplicates'}],
    ]) {
        const line = marked.findIndex(s => s.includes('¦'));
        const pos = marked.slice(0, line).reduce((n, s) => n + s.length + 1, 0) + marked[line].indexOf('¦');
        const lines = marked.map(s => s.replace('¦', ''));
        const state = EditorState.create({doc: Text.of(lines), extensions: [extensions[schema],
            separator === null ? [] : EditorState.lineSeparator.of(separator)]});
        assert(syntaxTreeAvailable(state, state.doc.length), `${name}: incomplete XML tree`);
        assert.equal(state.facet(EditorView.inputHandler).length, 0, name);
        const registered = state.languageDataAt('autocomplete', pos, -1);
        assert.equal(registered.length, 1, name);
        const context = new CompletionContext(state, pos, explicit);
        const result = registered[0](context);
        assert.deepEqual(result, sources[schema](context), name);
        assert(result === null || result.validFor instanceof RegExp, name);
        if (mode === '--identity') {
            // Number each object once per source, including across editor states.
            const ids = seen[schema];
            if (name === 'equal values are distinct entries') {
                // The pin returns an already quoted object verbatim. Explicit
                // JS object aliases are not expressible in Rust's value specs.
                const quoted = {label: '"on"'};
                const aliases = completeFromSchema([], [{name: 'flag', values: [quoted, quoted]}]);
                const {options} = aliases(context);
                assert.equal(options[0], quoted);
                assert.equal(options[1], quoted);
            }
            const identity = result => result?.options.map(option => {
                if (!ids.has(option)) ids.set(option, ids.size);
                return ids.get(option);
            }) ?? null;
            const again = registered[0](new CompletionContext(state, pos, explicit));
            assert.deepEqual(again, result, name);
            console.log(JSON.stringify({name, first: identity(result), again: identity(again)}));
        } else {
            console.log(JSON.stringify({name, lines: lines.map(units), separator: units(separator), pos, explicit, schema,
                result: result && {from: result.from, to: result.to ?? null, options: result.options.map(summarize),
                    valid: probes.map(probe => result.validFor.test(probe)),
                    validCurrent: result.validFor.test(state.sliceDoc(result.from, result.to ?? pos))}}));
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
