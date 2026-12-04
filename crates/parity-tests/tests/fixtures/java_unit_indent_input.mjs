// node java_unit_indent_input.mjs <local npm archives>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'java-unit-indent-input-'));
const units = str => Array.from({length: str.length}, (_, i) => str.charCodeAt(i));
const now = Date.now;
try {
    Date.now = () => 1;
    const {pins, load} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const archive = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(archive), `missing offline archive: ${archive}`);
    }
    const {javaLanguage} = await load('@codemirror/lang-java');
    const {EditorSelection, EditorState, Text} = await load('@codemirror/state');
    const {indentOnInput, indentUnit} = await load('@codemirror/language');
    for (const [name, top, lines, line, token, userEvent, enable] of [
        ['case space', 'Program', ['class A {', '  void f() {', '    switch (a) {', '           case', '    }', '  }', '}'], 4, ' ', 'input.type', true],
        ['default colon', 'ClassContent', ['void f() {', '  switch (a) {', '          default', '  }', '}'], 3, ':', 'input.complete', true],
        ['close block after literal units', 'Program', ['class A {', '  String s = "😀\ud800";', '       '], 3, '}', 'input.type', true],
        ['close block without hook', 'Program', ['class A {', '  String s = "😀\ud800";', '       '], 3, '}', 'input.type', false],
        ['pasted brace', 'ClassContent', ['void f() {', '  String s = "😀\udc00";', '      '], 3, '}', 'input.paste', true],
        ['prefixed literal CR', 'ClassContent', ['void f() {', '  \r    '], 2, '}', 'input.type', true],
        ['FEFF whitespace', 'ClassContent', ['void f() {', '  \ufeff    '], 2, '}', 'input.type', true],
        ['NEL does not trigger', 'ClassContent', ['void f() {', '  \u0085    '], 2, '}', 'input.type', true],
    ]) {
        const doc = Text.of(lines), at = doc.line(line).to;
        const state = EditorState.create({doc, selection: {anchor: at}, extensions: [
            javaLanguage.configure({top}), indentUnit.of('  '), enable ? indentOnInput() : [],
        ]});
        const tr = state.update({changes: {from: at, insert: token},
            selection: EditorSelection.create([EditorSelection.cursor(at + token.length, -1)]),
            userEvent, scrollIntoView: true});
        console.log(JSON.stringify({name, top, lines: lines.map(units), at, token: units(token), userEvent, enable,
            result: tr.newDoc.toJSON().map(units), head: tr.newSelection.main.head, scroll: tr.scrollIntoView}));
    }
} finally {
    Date.now = now;
    rmSync(scratch, {recursive: true, force: true});
}
