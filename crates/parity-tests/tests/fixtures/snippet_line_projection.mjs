// Capture with capture_browser_fixture.mjs and @codemirror/autocomplete.
import {EditorSelection, EditorState} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import {indentUnit} from '@codemirror/language';
import {
    hasNextSnippetField, hasPrevSnippetField, nextSnippetField, prevSnippetField, snippet,
} from '@codemirror/autocomplete';

const template = '${1:λ}\r\n\t${2:文}\r${0}';
const encoder = new TextEncoder();
const bytes = text => encoder.encode(text).length;
const rows = [];
for (const [name, source, separator] of [
    ['lone CR', '  pré\r\t   αZZ\nlast', null],
    ['empty separator and Unicode indent', 'é\n\u3000prev\r\uFEFFαZZ\nlast', ''],
    ['explicit LF keeps CR in the line', '  pré\r\t   αZZ\nlast', '\n'],
    ['LF', '🧪\n  αZZ\nlast', null],
    ['CRLF', '  pré\r\n\t   αZZ\nlast', null],
]) {
    const extensions = [indentUnit.of('  ')];
    if (separator !== null) extensions.push(EditorState.lineSeparator.of(separator));
    const view = new EditorView({doc: source, parent: document.body, extensions});
    const steps = [];
    try {
        const initial = view.state.doc.toString();
        const from = initial.indexOf('αZZ');
        const to = from + 'α'.length, end = from + 'αZZ'.length;
        const rawFrom = source.indexOf('αZZ'), rawEnd = rawFrom + 'αZZ'.length;
        const prefix = source.slice(0, rawFrom), suffix = source.slice(rawEnd);
        // Keep the original bytes of the unchanged prefix and suffix. CodeMirror
        // stores default document breaks as one unit; the native buffer keeps them raw.
        function record(action) {
            const doc = view.state.doc.toString();
            const insertedEnd = doc.length - suffix.length;
            if (doc.slice(0, from) !== initial.slice(0, from) || doc.slice(insertedEnd) !== suffix)
                throw new Error(`Changed text outside the snippet: ${name}`);
            const byte = pos => bytes(prefix + doc.slice(from, pos));
            const {anchor, head} = view.state.selection.main;
            steps.push({action, text: prefix + doc.slice(from, insertedEnd) + suffix,
                selection: [byte(anchor), byte(head)],
                next: hasNextSnippetField(view.state), previous: hasPrevSnippetField(view.state)});
        }
        view.dispatch({selection: EditorSelection.single(end, to)});
        snippet(template)(view, null, from, to);
        record('insert');
        view.dispatch(view.state.replaceSelection('é😀'));
        record('edit');
        for (const [action, command] of [['next', nextSnippetField], ['previous', prevSnippetField],
            ['next', nextSnippetField], ['next', nextSnippetField]]) {
            if (!command(view)) throw new Error(`Snippet declined ${action}: ${name}`);
            record(action);
        }
        const fromByte = bytes(prefix), toByte = bytes(prefix + 'α');
        rows.push({name, source, separator, template, range: [fromByte, toByte],
            selection: [bytes(source.slice(0, rawEnd)), toByte], steps});
    } finally {
        view.destroy();
    }
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
