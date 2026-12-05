// node crates/parity-tests/tests/fixtures/json_utf16_indent_input.mjs <archive-root>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'cm-json-unit-indent-input.'));
const units = text => Array.from({length: text.length}, (_, pos) => text.charCodeAt(pos));
try {
    const {load, pins} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    const {EditorSelection, EditorState, Text} = await load('@codemirror/state');
    const {indentOnInput, indentUnit} = await load('@codemirror/language');
    const {json} = await load('@codemirror/lang-json');
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    for (const [name, lines, marks, event, enabled, style, mounted = false] of [
        ['typed closer after lone surrogate', ['[', '  "\ud800",', '      '], [[3, ']']], 'input.type', true, '  '],
        ['not installed by JSON', ['[', '  "\ud800",', '      '], [[3, ']']], 'input.type', false, '  '],
        ['manual completion uses configured tabs', ['  {', '    "x": [', '      "🦀"', '          '], [[4, ']']], 'input.complete', true, '\t'],
        ['paste does not indent', ['[', '  "😀"', '      '], [[3, ']']], 'input.paste', true, '  '],
        ['use the main trigger, then indent every selected line', ['{', '  "a": [', '      ', '  ,"b": [', '         ', '}'], [[3, ']'], [5, ']']], 'input.type.compose', true, '  '],
        ['a secondary closer does not trigger indentation', ['{', '  "a": [', '      ', '  ,"b": [', '         ', '}'], [[3, 'x'], [5, ']']], 'input.type', true, '  '],
        ['trigger can span retained carriage return', ['[', '  "x"', '  \r   '], [[3, ']']], 'input.type', true, '  '],
        ['do not evaluate a prefix past the cap', ['[', ' '.repeat(200)], [[2, ']']], 'input.type', true, '  '],
        ['the cap itself still matches', ['[', ' '.repeat(199)], [[2, ']']], 'input.type', true, '  '],
        ['mounted array does not align to its opener', ['---', 'label: "😀\ud800"', '---', '{', '  "items": [1,', '       '], [[6, ']']], 'input.type', true, '  ', true],
        ['mounted YAML closer uses its own rule', ['---', 'items: [', '  "😀\udc00"', '       ', '---', '{}'], [[4, ']']], 'input.type', true, '  ', true],
        ['mounted paste does not indent', ['---', 'items: [', '  "😀\udc00"', '       ', '---', '{}'], [[4, ']']], 'input.paste', true, '  ', true],
    ]) {
        const doc = Text.of(lines);
        const heads = marks.map(([line]) => doc.line(line).to);
        const selection = EditorSelection.create(heads.map(head => EditorSelection.cursor(head)));
        const language = mounted ? yamlFrontmatter({content: json()}) : json();
        const state = EditorState.create({doc, selection, extensions: [language,
            EditorState.allowMultipleSelections.of(true), indentUnit.of(style), enabled ? indentOnInput() : []]});
        const edits = marks.map(([_line, insert], index) => [heads[index], heads[index], units(insert)]);
        const changes = state.changes(marks.map(([_line, insert], index) => ({from: heads[index], insert})));
        const rawSelection = EditorSelection.create(heads.map(head => EditorSelection.cursor(changes.mapPos(head, 1), -1)));
        const tx = state.update({changes, selection: rawSelection, userEvent: event, scrollIntoView: true});
        console.log(JSON.stringify({name, lines: lines.map(units), heads, edits, rawSelection: rawSelection.toJSON(), event,
            enabled, style, ...(mounted ? {mounted} : {}), changes: tx.changes.toJSON().map(part => Array.isArray(part)
                ? [part[0], ...part.slice(1).map(units)] : part),
            result: tx.newDoc.toJSON().map(units), selection: tx.newSelection.toJSON(), reveal: tx.scrollIntoView}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
