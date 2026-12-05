// node crates/parity-tests/tests/fixtures/unit_language_arbitration.mjs <local-archive-root>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'unit-language-arbitration-'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
try {
    const {load, pins} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    const {Compartment, EditorState, Prec, Text} = await load('@codemirror/state');
    const {defineLanguageFacet, forceParsing, language, languageDataProp, syntaxTree} = await load('@codemirror/language');
    const {goLanguage: go} = await load('@codemirror/lang-go');
    const {jsonLanguage: json} = await load('@codemirror/lang-json');
    const root = defineLanguageFacet({probe: 'root default'});
    const rootProps = data => ({props: [languageDataProp.add(type => type.isTop ? data : undefined)]});
    const handles = {
        go, json,
        'go another': go.configure({}, 'go another'),
        'go strict': go.configure({strict: true}, 'go strict'),
        'json strict': json.configure({strict: true}, 'json strict'),
        'go root': go.configure(rootProps(root), 'go root'),
        'json root': json.configure(rootProps(root), 'json root'),
        'json go root': json.configure(rootProps(go.data), 'json go root'),
        'json no root': json.configure(rootProps(null), 'json no root'),
    };
    const slot = new Compartment();
    const extra = [go.data.of({probe: 'go entry'}), json.data.of({probe: 'json entry'}),
        root.of({probe: 'root entry'}), Prec.high(json.data.of({probe: 'json first'}))];
    function complete(state) {
        if (!state.facet(language)) return state;
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, state.doc.length, 5000));
        return view.state;
    }
    function snapshot(state) {
        const active = state.facet(language);
        const rows = [];
        if (active) syntaxTree(state).iterate({enter: node => rows.push([node.name, node.from, node.to])});
        const positions = [0, Math.floor(state.doc.length / 2), state.doc.length];
        return {
            active: active?.name ?? null, rows, units: units(state.doc.toString()),
            goRegions: go.findRegions(state).map(({from, to}) => [from, to]),
            goPresence: positions.map(at => [-1, 1].map(side => go.isActiveAt(state, at, side))),
            data: positions.map(at => [-1, 1].map(side => ({
                probe: state.languageDataAt('probe', at, side),
                brackets: state.languageDataAt('closeBrackets', at, side).map(({brackets}) => brackets),
                comments: state.languageDataAt('commentTokens', at, side).map(({line}) => line),
            }))),
        };
    }
    let state = EditorState.create({extensions: [slot.of([]), extra]});
    const retained = new Map();
    function witness(step, {install, edit, reject, keep, read} = {}) {
        const effects = install && slot.reconfigure(install.map(spec => {
            if (Array.isArray(spec)) return Prec[spec[1]](handles[spec[0]]);
            return handles[spec];
        }));
        if (reject) {
            assert.throws(() => complete(state.update({effects, changes: edit}).state), SyntaxError);
        } else if (!read) {
            state = complete(state.update({effects, changes: edit}).state);
        }
        if (keep) retained.set(keep, state);
        console.log(JSON.stringify({step, install, edit: edit && [edit.from, edit.to, units(edit.insert.toString())],
            reject, keep, read, ...snapshot(read ? retained.get(read) : state)}));
    }
    const jsonDoc = '{\n"text":"\ud800😀",\n"list":[1,2]\n}';
    const goDoc = 'package p\n// \udc00 😀\nvar n = 1';
    const replace = insert => ({from: 0, to: state.doc.length, insert: Text.of(insert.split('\n'))});
    witness('JSON before inactive strict Go', {install: ['json', 'go strict'], edit: replace(jsonDoc), keep: 'json'});
    witness('strict Go becomes active and rejects', {install: ['go strict', 'json'], reject: true});
    const split = jsonDoc.indexOf('😀') + 1;
    witness('edit with inactive strict Go', {edit: {from: split, to: split + 1, insert: 'q'}});
    witness('Go before inactive strict JSON', {install: ['go', 'json strict'], edit: replace(goDoc), keep: 'go'});
    witness('strict JSON becomes active and rejects', {install: ['json strict', 'go'], reject: true});
    witness('edit with inactive strict JSON', {edit: {from: goDoc.length - 1, to: goDoc.length, insert: '20'}});
    witness('Prec.high Go beats earlier JSON', {install: ['json strict', ['go', 'high'], 'go another']});
    witness('Go clone dedups even at higher Prec', {install: ['json strict', 'go', ['go', 'high']]});
    witness('Prec.low Go loses to later JSON', {install: [['go strict', 'low'], 'json', 'json'], edit: replace(jsonDoc)});
    witness('JSON replacement facet', {install: [['go strict', 'low'], 'json root', 'go another', 'json root']});
    witness('JSON root advertises Go data without a Go region', {install: ['json go root', 'go']});
    witness('JSON root without data', {install: ['json no root', 'go', 'go another']});
    witness('Go replacement facet', {install: ['go root', 'json strict', 'go another'], edit: replace(goDoc)});
    witness('detach JSON, Go still owns syntax', {install: ['go root']});
    witness('detach all', {install: []});
    witness('retained JSON', {read: 'json'});
    witness('retained Go', {read: 'go'});
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
