// node crates/parity-tests/tests/fixtures/utf16_fold_state.mjs <archive-root>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-unit-fold-state.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {Compartment, EditorSelection, EditorState, Text} = await load('@codemirror/state');
    const {codeFolding, foldEffect, foldedRanges, foldState, unfoldEffect} = await load('@codemirror/language');
    const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
    const fields = {folds: foldState};
    const slot = new Compartment();
    const doc = Text.of(['a😀b\r\n', '\ud800x', '\udc00qrs']);
    const separator = EditorState.lineSeparator.of('||');
    const source = EditorState.create({doc, extensions: [separator, slot.of(codeFolding())]});
    const fold = (from, to) => foldEffect.of({from, to});
    const unfold = (from, to) => unfoldEffect.of({from, to});
    let current = source;
    function capture(name) {
        const set = foldedRanges(current);
        const iter = [];
        for (let next = set.iter(); next.value; next.next()) iter.push([next.from, next.to]);
        const wire = current.toJSON(fields);
        console.log(JSON.stringify({name, lines: current.doc.toJSON().map(units),
            head: current.selection.main.head, iter, wire: JSON.stringify(wire),
            installed: Object.hasOwn(wire, 'folds')}));
    }
    function step(name, ...specs) {
        current = current.update(...specs).state;
        capture(name);
    }
    step('nested', {effects: [fold(2, 13), fold(2, 8), fold(10, 14)]});
    const retained = current;
    step('existing-is-not-duplicated', {effects: fold(2, 8)});
    step('queue-before-unfold', {effects: [fold(8, 13), unfold(8, 13)]});
    step('unfold-existing', {effects: unfold(2, 13)});
    step('duplicate-effects-in-one-update', {effects: [fold(2, 13), fold(2, 13)]});
    step('cursor-on-edge', {selection: EditorSelection.cursor(2)});
    step('ordinary-edit', {changes: {from: 3, to: 5, insert: Text.of(['\ud800\n', ''])}});
    step('delete-opens-intersecting-folds', {changes: {from: 4, to: 5}, userEvent: 'delete.selection'});
    step('fold-then-clear-at-head', {effects: fold(2, 8), selection: {anchor: 3}});
    step('fold-effect-maps-in-specs', {effects: fold(2, 8)}, {changes: {from: 2, insert: '\udc00'}});
    step('reconfigure-away', {effects: slot.reconfigure([])});
    step('reinstall-empty', {effects: slot.reconfigure(codeFolding())});
    current = retained;
    capture('retained');
    current = EditorState.fromJSON(retained.toJSON(fields), {extensions: [separator, codeFolding()]}, fields);
    capture('restored');
} finally {
    rmSync(root, {recursive: true, force: true});
}
