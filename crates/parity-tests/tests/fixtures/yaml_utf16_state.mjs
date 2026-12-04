// node yaml_utf16_state.mjs <local-archive-root> > yaml_utf16_state.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'yaml-utf16-state-'));
const units = string => Array.from({length: string.length}, (_, i) => string.charCodeAt(i));
const emit = row => console.log(JSON.stringify(row));
const sides = [-1, 1];
function rows(tree) {
    const result = [];
    let depth = 0;
    tree.iterate({
        enter(node) { result.push([depth++, node.type.id, node.name, node.from, node.to]); },
        leave() { depth--; },
    });
    return result;
}
function refusal(error) {
    const match = /^No parse at (\d+)$/.exec(error.message);
    if (!(error instanceof SyntaxError) || !match) throw error;
    return Number(match[1]);
}

try {
    const {pins, installed, load} = pinnedModules(archives, scratch);
    // Disable the loader's missing-archive download path.
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    assert.equal(pins.get('@codemirror/lang-yaml').version, '6.1.3');
    assert.equal(pins.get('@lezer/yaml').version, '1.0.4');
    const {yamlLanguage} = await load('@codemirror/lang-yaml');
    const {xmlLanguage} = await load('@codemirror/lang-xml');
    const {Compartment, EditorState, Prec, Text} = await load('@codemirror/state');
    const {DocInput, defineLanguageFacet, forceParsing, language, languageDataProp, syntaxTree} =
        await load('@codemirror/language');
    // Follow the raw unit contract: unbuffered YAML ranges, not packed wraparound.
    const stock = yamlLanguage.configure({bufferLength: 0});
    const strict = stock.configure({strict: true}, 'strict YAML');
    const alternate = defineLanguageFacet({probe: 'alternate default'});
    const rootProp = data => languageDataProp.add(type => type.isTop ? data : undefined);
    const configured = stock.configure({props: [rootProp(alternate)]}, 'configured YAML');
    const newIdentity = configured.configure({});
    const noRoot = stock.configure({props: [rootProp(null)]}, 'no YAML data');
    const xml = xmlLanguage.configure({strict: true}, 'strict XML');
    const xmlYamlRoot = xml.configure({props: [rootProp(stock.data)]}, 'XML with YAML data');
    const handles = {stock, clone: stock, strict, configured, newIdentity, noRoot, xml, xmlYamlRoot};
    const input = ['# 😀\rignored: ok', '# b\r\nk: \uDC00', 'a: "😀\r\n  \uD800\n  text"', 'b: [\uD800, 😀, \uDC00]', ''];
    const prefixes = [']', '}', '\r\n\u00A0\uFEFF\t}', '\u2028\u2029]', '\u0085]', '\uD800}', ']\n', 'x}', '} '];
    const invalid = ['ok: "😀\r\n  \uDC00"', 'a: [😀, \uD800'];
    let initialError;
    assert.throws(() => EditorState.create({doc: Text.of(invalid), extensions: strict}),
        error => (initialError = refusal(error)) >= 0);
    emit({pins: [...installed.keys()].sort().map(name => {
        const {version, integrity} = pins.get(name);
        return [name, version, integrity];
    }), input: input.map(units), prefixes: prefixes.map(units), invalid: invalid.map(units), initialError});

    const slot = new Compartment();
    const separator = new Compartment();
    let state = EditorState.create({doc: Text.of(input), extensions: [
        slot.of(stock), separator.of(EditorState.lineSeparator.of('||')),
        stock.data.of({probe: 'stock entry'}), alternate.of({probe: 'alternate entry'}),
        xml.data.of({probe: 'XML entry'}), Prec.high(stock.data.of({probe: 'stock first'})),
    ]});
    function complete(state) {
        if (!state.facet(language)) return state;
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, state.doc.length, 5000));
        return view.state;
    }
    state = complete(state);
    const retained = new Map();
    function snapshot(state) {
        const active = state.facet(language), tree = syntaxTree(state), {doc} = state;
        const isYaml = active && active.data === stock.data;
        const source = doc.toString();
        if (active) {
            assert.equal(tree.length, doc.length);
            assert.deepEqual(rows(tree), rows(active.parser.parse(new DocInput(doc))));
            assert.deepEqual(rows(tree), rows(active.parser.parse(source)));
        }
        const pair = source.indexOf('😀');
        const positions = [0, pair < 0 ? 0 : pair + 1, doc.length];
        return {
            active: active?.name ?? null,
            head: state.selection.main.head,
            lines: Array.from({length: doc.lines}, (_, i) => units(doc.line(i + 1).text)),
            units: units(source),
            rendered: units(state.sliceDoc()),
            rows: isYaml ? rows(tree) : null,
            regions: stock.findRegions(state).map(({from, to}) => [from, to]),
            positions,
            data: positions.map(at => sides.map(side => ({
                presence: stock.isActiveAt(state, at, side),
                probe: state.languageDataAt('probe', at, side),
                comments: state.languageDataAt('commentTokens', at, side)
                    .map(tokens => [tokens.line ? units(tokens.line) : null,
                        tokens.block ? [units(tokens.block.open), units(tokens.block.close)] : null]),
                indent: state.languageDataAt('indentOnInput', at, side)
                    .map(pattern => prefixes.map(prefix => pattern.test(prefix))),
                closeBrackets: state.languageDataAt('closeBrackets', at, side),
            }))),
        };
    }
    function step(name, {install, edit, select, output, keep, read, reject} = {}) {
        const previous = state;
        let offset;
        if (!read) {
            const effects = [];
            if (install) effects.push(slot.reconfigure(install.map(spec => Array.isArray(spec)
                ? Prec[spec[1]](handles[spec[0]]) : handles[spec])));
            if (output) effects.push(separator.reconfigure(EditorState.lineSeparator.of(output)));
            const update = () => complete(state.update({
                effects,
                changes: edit && {from: edit[0], to: edit[1], insert: Text.of(edit[2])},
                selection: select == null ? undefined : {anchor: select},
            }).state);
            if (reject) assert.throws(update, error => (offset = refusal(error)) >= 0, name);
            else if (effects.length || edit || select != null) state = update();
        }
        if (keep) retained.set(keep, state);
        const current = read ? retained.get(read) : state;
        const result = snapshot(current);
        emit({name, install, edit: edit && [edit[0], edit[1], edit[2].map(units)], select,
            output: output && units(output), keep, read, offset,
            sameYaml: result.rows !== null && syntaxTree(current) === syntaxTree(previous), ...result});
    }
    const replace = lines => [0, state.doc.length, lines];
    step('stock with literal CRLF, LF and stored breaks', {keep: 'stock'});
    const pairInterior = input[0].indexOf('😀') + 1;
    step('selection inside pair', {select: pairInterior});
    step('clone deduplicates metadata', {install: ['stock', ['clone', 'high']]});
    step('changing the output separator does not change syntax', {output: '\r\n'});
    const quotedPair = state.doc.toString().indexOf('😀', input[0].length) + 1;
    step('edit inside a pair', {edit: [quotedPair, quotedPair + 1, ['X']]});
    const boundary = input[0].length;
    step('replace a stored break with content LF', {edit: [boundary, boundary + 1, ['\n']]});
    step('replace the root facet, with stock still installed', {install: ['configured', 'stock'], keep: 'configured'});
    step('replace the handle with an identical configuration', {install: ['newIdentity']});
    step('remove the root facet', {install: ['noRoot', 'stock']});
    step('accept strict YAML', {install: ['strict'], edit: replace(['a: [😀, \uD800, \uDC00]']), keep: 'strict'});
    step('strict rejects an edit after lone units', {edit: replace(invalid), select: 1, reject: true});
    step('permissive keeps an error tree', {install: ['stock'], edit: replace(invalid), keep: 'recovered'});
    step('strict rejects reconfiguration', {install: [['strict', 'high'], 'stock'], reject: true});
    step('repair and enable strict YAML together', {install: ['strict'], edit: replace(['a: [😀, \uD800, <]'])});
    assert.throws(() => xml.parser.parse(state.doc.toString()), error => refusal(error) >= 0);
    step('higher YAML skips strict XML', {install: ['xml', ['strict', 'high']]});
    assert.throws(() => strict.parser.parse('@😀'), error => refusal(error) >= 0);
    step('higher XML skips strict YAML', {install: ['strict', ['xml', 'high']], edit: replace(['@😀'])});
    step('XML has YAML data but not a YAML region', {install: ['xmlYamlRoot', ['stock', 'low']]});
    step('detach', {install: []});
    step('retain stock', {read: 'stock'});
    step('retain configured', {read: 'configured'});
    step('retain strict', {read: 'strict'});
    step('retain recovery', {read: 'recovered'});
    step('reattach to an empty document', {install: ['stock'], edit: replace([''])});
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
