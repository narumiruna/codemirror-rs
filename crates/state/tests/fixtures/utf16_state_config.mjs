// node crates/state/tests/fixtures/utf16_state_config.mjs <archive-root>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-utf16-config.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {EditorSelection, EditorState, Text} = await load('@codemirror/state');
    const H = '\ud83d', L = '\ude00';
    const units = string => Array.from({length: string.length}, (_, i) => string.charCodeAt(i));
    const encode = value => JSON.stringify(value.toJSON());
    const extensions = (separator, multiple) => [EditorState.lineSeparator.of(separator),
        EditorState.allowMultipleSelections.of(multiple)];
    const selection = ({ranges, main}) => EditorSelection.create(
        ranges.map(([anchor, head]) => EditorSelection.range(anchor, head)), main);
    const record = state => ({lines: encode(state.doc), state: encode(state)});
    const input = value => typeof value === 'string' ? {units: units(value)} : {lines: encode(value)};

    for (const {name, separator, multiple, doc, ranges, main, specs, explicit} of [
        {name: 'literal overlapping separator with three mapped ranges', separator: '||', multiple: true,
            doc: '||ab|||cd\r\n||', ranges: [[7, 5], [0, 0], [3, 3]], main: 0,
            specs: [{from: 0, insert: 'q||'}, {from: 4, insert: 'p|||||r\r'}]},
        {name: 'lone surrogate separator can split a pair', separator: H, multiple: true,
            doc: H + 'a😀b\r\n' + H + 'c' + H, ranges: [[2, 2], [8, 7]], main: 1,
            specs: [{from: 3, insert: H + 'X\n' + H + L}, {from: 7, insert: Text.of(['x\n', 'y\r\n'])}]},
        {name: 'structured input bypasses separator parsing until JSON restore', separator: H, multiple: true,
            doc: Text.of(['ab' + H + '\r\n', 'q' + L + H, 'z']), ranges: [[1, 1], [4, 2]], main: 1,
            specs: [{from: 0, insert: Text.of([H + 'i\n', 'T'])}, {from: 6, to: 7, insert: H}]},
        {name: 'literal LF retains CR; explicit ranges use the result length', separator: '\n', multiple: false,
            doc: 'x\ry', ranges: [[2, 1], [3, 3]], main: 1, specs: [{from: 0, insert: 'a\r\nb\n'}],
            explicit: {ranges: [[8, 7], [1, 1]], main: 0}},
        {name: 'explicit empty separator uses default CRLF CR LF split', separator: '', multiple: false,
            doc: 'a\r\nb\rc\n', ranges: [[1, 1], [6, 5]], main: 0, specs: [{from: 1, to: 4, insert: '\r\nA\r\n'}]},
    ]) {
        const config = {extensions: extensions(separator, multiple)};
        const state = EditorState.create({doc, selection: selection({ranges, main}), ...config});
        const defaults = EditorState.create({doc: state.doc, selection: state.selection});
        const tx = state.update({changes: specs, selection: explicit && selection(explicit)});
        const restored = EditorState.fromJSON(tx.state.toJSON(), config);
        const codecDoc = EditorState.fromJSON(tx.state.toJSON(), {extensions: extensions(separator, false)});
        const codecOnly = EditorState.create({doc: codecDoc.doc, selection: codecDoc.selection});
        const follow = {from: 0, insert: 'x' + separator + 'y\r\nz'};
        const outputOverride = EditorState.create({doc: tx.state.doc, selection: tx.state.selection,
            extensions: extensions('<>', true)});
        console.log(JSON.stringify({name, separator: units(separator), multiple, doc: input(doc), ranges, main,
            specs: specs.map(({from, to, insert}) => ({from, to: to ?? from, insert: input(insert)})),
            explicit: explicit ?? null, before: record(state), after: record(tx.state), restored: record(restored),
            changes: encode(tx.changes), reparsed: encode(defaults.changes(specs)),
            inverse: encode(tx.changes.invert(state.doc)), override: encode(outputOverride),
            follow: units(follow.insert), retained: record(restored.update({changes: follow}).state),
            codecOnly: record(codecOnly.update({changes: follow}).state)}));
    }

    const raw = {doc: 'abcdef', selection: {ranges: [{anchor: 4, head: 2}, {anchor: 0, head: 0},
        {anchor: 2, head: 5}], main: 2}};
    for (const multiple of [true, false]) {
        const config = {extensions: extensions('', multiple)};
        const restored = EditorState.fromJSON(raw, config);
        const edited = restored.update({changes: {from: 0, insert: 'x'}}).state;
        console.log(JSON.stringify({name: 'JSON selection order with multiple = ' + multiple, multiple,
            restoreInput: JSON.stringify(raw), before: record(restored), after: record(edited)}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
