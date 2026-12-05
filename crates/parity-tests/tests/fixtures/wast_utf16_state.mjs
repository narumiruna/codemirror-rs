// node crates/parity-tests/tests/fixtures/wast_utf16_state.mjs <local-archive-root> > wast_utf16_state.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'wast-utf16-state-'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));

function rows(tree) {
    const result = [];
    let depth = 0;
    tree.iterate({
        enter(node) { result.push([depth++, node.type.id, node.name, node.from, node.to]); },
        leave() { depth--; },
    });
    return result;
}

try {
    const {load, pins} = pinnedModules(archives, scratch);
    // Require local archives before the SHA-512 verifier can try its download fallback.
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    const {wastLanguage: wast} = await load('@codemirror/lang-wast');
    const {goLanguage: go} = await load('@codemirror/lang-go');
    const {jsonLanguage: json} = await load('@codemirror/lang-json');
    const {Compartment, EditorState, Prec, Text} = await load('@codemirror/state');
    const {NodeProp} = await load('@lezer/common');
    const {defineLanguageFacet, forceParsing, language, languageDataProp, syntaxTree} = await load('@codemirror/language');
    const marker = new NodeProp();
    const alternate = defineLanguageFacet({probe: 'alternate default'});
    const configured = wast.configure({props: [
        languageDataProp.add(type => type.isTop ? alternate : undefined),
        marker.add(type => type.isTop ? 7 : undefined),
    ]}, 'configured WAST');
    const strict = wast.configure({strict: true}, 'strict WAST');
    const goStrict = go.configure({strict: true}, 'strict Go');
    const jsonStrict = json.configure({strict: true}, 'strict JSON');
    const handles = {wast, configured, 'same settings': configured.configure({}), strict,
        go, json, 'strict Go': goStrict, 'strict JSON': jsonStrict};
    const slot = new Compartment();
    const extensions = [EditorState.lineSeparator.of('\r\n'), slot.of([]),
        wast.data.of({probe: 'stock entry'}), Prec.high(wast.data.of({probe: 'stock first'})),
        alternate.of({probe: 'alternate entry'}), go.data.of({probe: 'Go entry'}), json.data.of({probe: 'JSON entry'})];

    const wastDoc = Text.of([';; \ud800😀\udc00\r(hidden)\n(func $visible)', '(func (export "🦀") (; a\r\nb\ud800 ;))\r', '']);
    const goDoc = Text.of(['package p', '// 😀', 'var str = "\ud800"']);
    const jsonDoc = Text.of(['{', '"text":"\ud800😀"', '}']);
    for (const doc of [goDoc, jsonDoc]) assert.throws(() => strict.parser.parse(doc.toString()), SyntaxError);
    for (const lang of [goStrict, jsonStrict]) assert.throws(() => lang.parser.parse(wastDoc.toString()), SyntaxError);

    function complete(state) {
        if (!state.facet(language)) return state;
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, state.doc.length, 5000));
        return view.state;
    }
    function snapshot(state) {
        const lang = state.facet(language), tree = syntaxTree(state), source = state.doc.toString();
        if (lang) {
            assert.equal(tree.type, lang.parser.nodeSet.types[tree.type.id]);
            assert.deepEqual(rows(tree), rows(lang.parser.parse(source)));
        }
        const positions = [0, source.indexOf('😀') + 1, state.doc.length];
        const data = (at, side) => {
            const lookup = key => state.languageDataAt(key, at, side);
            return {
                comments: lookup('commentTokens').map(({line, block}) => [units(line), units(block.open), units(block.close)]),
                brackets: lookup('closeBrackets').map(({brackets}) => brackets.map(units)),
                probe: lookup('probe'),
            };
        };
        return {name: lang?.name ?? null, rows: lang ? rows(tree) : null,
            lines: state.doc.toJSON().map(units), units: units(source), anchor: state.selection.main.anchor,
            marker: tree.type.prop(marker) ?? null,
            regions: wast.findRegions(state).map(({from, to}) => [from, to]),
            presence: positions.map(at => [-1, 1].map(side => wast.isActiveAt(state, at, side))),
            data: positions.map(at => [-1, 1].map(side => data(at, side))),
        };
    }
    let state = EditorState.create({extensions});
    const retained = new Map();
    function witness(step, {install, change, selection, keep, read, reject} = {}) {
        const effects = install && slot.reconfigure(install.map(spec => Array.isArray(spec)
            ? Prec[spec[1]](handles[spec[0]]) : handles[spec]));
        const spec = {effects, changes: change, selection: selection === undefined ? undefined : {anchor: selection}};
        const previous = state;
        let offset;
        if (reject) {
            assert.throws(() => complete(state.update(spec).state), error => {
                assert(error instanceof SyntaxError);
                const match = /^No parse at (\d+)$/.exec(error.message);
                assert(match, error.message);
                offset = Number(match[1]);
                return true;
            });
        } else if (!read) {
            state = complete(state.update(spec).state);
        }
        if (keep) retained.set(keep, state);
        console.log(JSON.stringify({step, install, selection, offset, keep, read,
            change: change && [change.from, change.to, change.insert.toJSON().map(units)],
            same: !read && syntaxTree(previous) === syntaxTree(state), ...snapshot(read ? retained.get(read) : state)}));
    }
    const replace = insert => ({from: 0, to: state.doc.length, insert});
    witness('empty WAST', {install: ['wast']});
    witness('structured WAST', {change: replace(wastDoc), keep: 'structured'});
    witness('selection inside surrogate pair', {selection: wastDoc.toString().indexOf('😀') + 1, keep: 'selection'});
    const split = wastDoc.toString().indexOf('🦀') + 1;
    witness('split surrogate pair', {change: {from: split, to: split + 1, insert: Text.of(['x'])}});
    witness('replace root facet', {install: ['configured', 'wast']});
    witness('same handle twice', {install: ['configured', 'configured']});
    witness('new parser identity', {install: ['same settings']});
    const strictDoc = Text.of([';; 😀\r(hidden)\n(func $visible)', '(func (export "🦀\\\ud800\\\udc00") (; a\r\nb ;))\r', '']);
    witness('strict accepts exact units', {install: ['strict'], change: replace(strictDoc)});
    const close = state.doc.toString().lastIndexOf(')');
    witness('strict rejects invalid edit', {reject: true,
        change: {from: close, to: close + 1, insert: Text.of(['\ud800'])}});
    witness('WAST before inactive strict JSON and Go', {install: ['wast', 'strict JSON', 'strict Go']});
    witness('Go before inactive strict WAST', {install: ['go', 'strict'], change: replace(goDoc)});
    witness('strict WAST becomes active over Go', {install: ['strict', 'go'], reject: true});
    witness('JSON before inactive strict WAST', {install: ['json', 'strict'], change: replace(jsonDoc)});
    const low = state.doc.toString().indexOf('😀') + 1;
    witness('edit with inactive strict WAST', {change: {from: low, to: low + 1, insert: Text.of(['x'])}});
    witness('higher WAST beats first JSON', {install: ['strict JSON', ['wast', 'high']], change: replace(wastDoc)});
    witness('lower WAST loses to later Go', {install: [['strict', 'low'], 'go'], change: replace(goDoc)});
    witness('detach all', {install: []});
    witness('retained original state', {read: 'structured'});
    witness('retained selection state', {read: 'selection'});
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
