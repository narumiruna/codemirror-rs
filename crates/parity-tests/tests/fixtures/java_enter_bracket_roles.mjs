// Replay Java Enter behavior with stock and configured Lezer delimiter roles.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';
import {projectedOffsets} from './editor_line_offsets.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'cm-java-enter-roles.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState, Transaction} = await load('@codemirror/state');
    const {insertNewlineAndIndent} = await load('@codemirror/commands');
    const {forceParsing} = await load('@codemirror/language');
    const {NodeProp} = await load('@lezer/common');
    const {javaLanguage} = await load('@codemirror/lang-java');
    const {markdown} = await load('@codemirror/lang-markdown');
    for (const [name, top, config, marked, context = 'document'] of [
        ['stock spaced class body', 'Program', 'stock', 'class Café {  ¦  }'],
        ['stock parameter and astral prefix', 'ClassContent', 'stock', 'String s = "😀"; void run(  ¦  ) {}'],
        ['stock multiline body with CRLF', 'Program', 'stock', 'class Demo {\r\n  void f() {  ¦  }\r\n}'],
        ['literal CR is same-line whitespace under explicit LF', 'Program', 'stock', 'class Demo {  ¦\r  }'],
        ['empty closer list suppresses syntax split', 'Program', 'empty', 'class Café {  ¦  }'],
        ['plain adjacency is still a pair', 'Program', 'empty', 'class Café {¦}'],
        ['custom field closer', 'Program', 'field', 'class Café {  ¦  int count; }'],
        ['custom method closer', 'Program', 'method', 'class Café {  ¦  void f() {} }'],
        ['nonmatching sibling remains plain', 'Program', 'field', 'class Café {  ¦  void f() {} }'],
        ['existing line break does not split', 'Program', 'field', 'class Demo {\r\n    ¦int count;\r\n}'],
        ['comments do not hide another child', 'Program', 'field', 'class Demo {  ¦  /* é */ int count; }'],
        ['configured default Java fence', 'Program', 'field', '```\nclass Café {  ¦  int count; }\n```', 'Markdown'],
        ['configured Java fence in a quote', 'ClassContent', 'stock', '> ```\n> void f(  ¦  ) {}\n> ```', 'Markdown'],
    ]) {
        const source = marked.replace('¦', '');
        const at = marked.slice(0, marked.indexOf('¦')).replace(/\r\n/g, '\n').length;
        const sep = source.includes('\r\n') ? '\r\n' : '\n';
        const roles = {empty: [], field: ['FieldDeclaration'], method: ['MethodDeclaration']}[config];
        const language = javaLanguage.configure({top, props: roles ? [NodeProp.closedBy.add({'{': roles})] : []});
        const syntax = context === 'Markdown' ? markdown({defaultCodeLanguage: language}) : language;
        const state = EditorState.create({doc: source, selection: {anchor: at}, extensions: [syntax, EditorState.lineSeparator.of(sep)]});
        const read = projectedOffsets(source);
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, read.units, 5000));
        let transaction;
        assert(insertNewlineAndIndent({state: view.state, dispatch(tr) { transaction = tr; }}));
        const output = transaction.newDoc.toString().replace(/\n/g, sep);
        const after = projectedOffsets(output).byteAt(transaction.newSelection.main.head);
        const changes = [];
        transaction.changes.iterChanges((from, to, _fromB, _toB, insert) => changes.push([read.byteAt(from), read.byteAt(to), insert.toString().replace(/\n/g, sep)]));
        console.log(JSON.stringify({name, top, config, context, source, sep, head: read.byteAt(at), output, after, changes,
            event: transaction.annotation(Transaction.userEvent), reveal: transaction.scrollIntoView}));
    }
} finally {
    rmSync(scratch, {recursive:true, force:true});
}
