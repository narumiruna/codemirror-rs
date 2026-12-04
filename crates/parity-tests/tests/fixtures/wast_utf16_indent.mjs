// node wast_utf16_indent.mjs <local-archive-root> > wast_utf16_indent.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'wast-utf16-indent-'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));

try {
    const {pins, load} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const archive = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(archive), `missing offline archive: ${archive}`);
    }
    const {EditorState, Text} = await load('@codemirror/state');
    const {getIndentation, IndentContext, indentNodeProp, indentUnit, forceParsing} = await load('@codemirror/language');
    const {insertNewlineAndIndent} = await load('@codemirror/commands');
    const {wastLanguage} = await load('@codemirror/lang-wast');
    const variants = {
        stock: wastLanguage,
        configured: wastLanguage.configure({props: [indentNodeProp.add({
            Module: () => 17,
            App: context => context.baseIndent + context.continue() + 5,
        })]}),
        removed: wastLanguage.configure({props: [indentNodeProp.add(type => type.name === 'App' ? null : undefined)]}),
    };
    const nested = ['\t(module (func', '  (result i32)', '    (i32.const 1)', '   )', ')'];
    for (const [variant, lines, splits = [], enter = null] of [
        ['stock', nested, [1, 10, 33, 49]],
        ['configured', nested, [33, 49]],
        ['removed', nested, [33, 49]],
        ['stock', ['  (module (data "🦀"', '   "bang\\u{21}"', ' \t)  )'], [18, 21, 42]],
        ['stock', [' (module\r', '  (data "🦀")\n (func\r\n)', ')'], [19, 25, 30]],
        ['stock', ['  (module', '  (func', '    (local', '  '], [10, 17]],
        ['stock', ['  (module (func   ))'], [16, 17, 18], 17],
        ['stock', ['  (module (  ))'], [11, 12, 13], 12],
        ['stock', ['']],
    ]) {
        const doc = Text.of(lines);
        const view = {
            state: EditorState.create({doc, selection: {anchor: enter ?? 0}, extensions: [
                EditorState.tabSize.of(8), EditorState.lineSeparator.of('::'), indentUnit.of('   '), variants[variant],
            ]}),
            dispatch(tr) { view.state = tr.state; },
        };
        assert(forceParsing(view, doc.length, 5000));
        const state = view.state;
        const columns = Array.from({length: doc.length + 1}, (_, pos) => getIndentation(state, pos));
        const queries = splits.flatMap(pos => [false, true].map(simulateDoubleBreak => {
            assert(pos <= doc.length);
            return [pos, simulateDoubleBreak, getIndentation(new IndentContext(state, {simulateBreak: pos, simulateDoubleBreak}), pos)];
        }));
        const reference = new IndentContext(state, {overrideIndentation: from => from === 0 ? 11 : -1});
        const overridden = lines.map((_, i) => getIndentation(reference, doc.line(i + 1).from));
        let newline = null;
        if (enter !== null) {
            assert(insertNewlineAndIndent(view));
            newline = {at: enter, lines: view.state.doc.toJSON().map(units), head: view.state.selection.main.head};
        }
        console.log(JSON.stringify({variant, lines: lines.map(units), columns, queries, overridden, newline}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
