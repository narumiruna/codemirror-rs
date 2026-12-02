// Regenerate from the repository root:
// node crates/parity-tests/tests/fixtures/snippet_stored_lines.mjs ARCHIVES
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'usage: node snippet_stored_lines.mjs ARCHIVES');
const scratch = mkdtempSync(join(tmpdir(), 'snippet-stored-lines-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorSelection, EditorState, Text} = await load('@codemirror/state');
    const {indentUnit} = await load('@codemirror/language');
    const {snippet, hasNextSnippetField, hasPrevSnippetField, nextSnippetField, prevSnippetField} =
        await load('@codemirror/autocomplete');
    const cases = [
        {name: 'an empty snippet line inherits a content CR',
            lines: ['  \rtoken suffix', 'untouched'], separator: '\n',
            template: '${1:😀}\r\n\r\n\t${2:文} / #{1:é}${0}'},
        {name: 'inherited LF and CRLF are content under a custom separator',
            lines: [' \n\r\ntoken suffix', 'untouched'], separator: '||',
            template: '${1:猫}\n\t${2:文}\n${0}'},
        {name: 'a leading template break follows a content CR at the splice',
            lines: ['λ\rtoken suffix', 'untouched'], separator: null,
            template: '\n${1:🎉} / #{1:茶}\n${2:ok}${0}'},
        {name: 'ordinary indentation and the configured output separator',
            lines: ['  token suffix', 'untouched'], separator: '\r\n',
            template: '${1:α}\r\t${2:β}\n${0}'},
    ];
    for (const {name, lines, separator, template} of cases) {
        const doc = Text.of(lines);
        const from = doc.toString().indexOf('token'), to = from + 'token'.length;
        const extensions = [EditorState.allowMultipleSelections.of(true), indentUnit.of('  ')];
        if (separator !== null) extensions.push(EditorState.lineSeparator.of(separator));
        let state = EditorState.create({doc, selection: EditorSelection.single(to), extensions});
        let tx;
        const editor = {
            get state() { return state; },
            dispatch(transaction) { tx = transaction; state = transaction.state; },
        };
        const byte = (text, at) => Buffer.byteLength(text.slice(0, at));
        const record = action => {
            const text = state.doc.toString();
            return {action, lines: state.doc.toJSON(), slice: state.sliceDoc(),
                selection: state.selection.ranges.map(r => [byte(text, r.anchor), byte(text, r.head)]),
                main: state.selection.mainIndex, next: hasNextSnippetField(state),
                previous: hasPrevSnippetField(state), scroll: tx.scrollIntoView};
        };
        snippet(template)(editor, null, from, to);
        const insertion = [];
        tx.changes.iterChanges((_from, _to, _newFrom, _newTo, insert) => insertion.push(insert.toJSON()));
        const steps = [record('insert')];
        editor.dispatch(state.update(state.replaceSelection('é🦀')));
        steps.push(record('edit'));
        for (const [action, command] of [['next', nextSnippetField], ['previous', prevSnippetField],
            ['next', nextSnippetField], ['next', nextSnippetField]]) {
            assert(command(editor), `${name}: ${action}`);
            steps.push(record(action));
        }
        const original = doc.toString();
        console.log(JSON.stringify({name, lines, separator, template, range: [byte(original, from), byte(original, to)],
            insertion, steps}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
