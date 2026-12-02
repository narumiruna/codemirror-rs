// From the repository root, capture with the SRI-verified npm archives:
// fixtures=crates/parity-tests/tests/fixtures
// node "$fixtures/capture_browser_fixture.mjs" "$archives" "$chrome" @codemirror/lang-markdown,@codemirror/lang-json "$fixtures/markdown_clipboard_browser.mjs" > "$fixtures/markdown_clipboard_browser.jsonl"
import {markdown} from '@codemirror/lang-markdown';
import {jsonLanguage} from '@codemirror/lang-json';
import {Compartment, EditorSelection, EditorState, Transaction} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const encoder = new TextEncoder();
const bytes = (state, pos) => encoder.encode(state.doc.sliceString(0, pos, '\n')).length;
const ranges = state => state.selection.ranges.map(({anchor, head}) =>
    [bytes(state, anchor), bytes(state, head)]);
const url = 'www.example.test/猫';
const filtered = 'https://filtered.test/';
const rows = [];

for (const [name, doc, selections, main, modes, clip = url, separator] of [
    ['reconfigure with reversed main range', '> first 😀 then 選択 and tail',
        [['first'], ['選択', true]], 1, ['enabled', 'disabled', 'removed', 'enabled']],
    ['filter cannot promote clipboard text into a link paste', 'before 猫 then after',
        [['猫']], 0, ['enabled'], 'not a URL'],
    ['cursor falls through', 'before 猫 then after', [['猫', false, true]], 0, ['enabled']],
    ['inline markup falls through', 'before **猫** and after', [['**猫**']], 0, ['enabled']],
    ['HTML mount falls through', '> <div>猫</div>', [['猫']], 0, ['enabled']],
    ['configured code mount falls through', '> ```json\n> {"猫": 1}\n> ```',
        [['猫']], 0, ['enabled']],
    ['explicit LF keeps the CR before a stored break', 'before 選\r\nafter',
        [['選\r']], 0, ['enabled'], url, '\n'],
    ['custom separator parses URL text only after wrapping', 'first|before 選 then after',
        [['選']], 0, ['enabled'], 'https://example.test/a|b', '|'],
]) {
    const slot = new Compartment();
    const filters = [], transactions = [];
    const extension = mode => mode === 'removed' ? [] : markdown({
        pasteURLAsLink: mode === 'enabled',
        codeLanguages: lang => lang === 'json' ? jsonLanguage : null,
    });
    const docOffset = pos => (separator
        ? doc.slice(0, pos).split(separator).join('\n')
        : doc.slice(0, pos).replace(/\r\n?|\n/g, '\n')).length;
    const selection = EditorSelection.create(selections.map(([token, reverse, cursor]) => {
        const at = doc.indexOf(token);
        if (at < 0) throw new Error(`Missing ${token}`);
        const from = docOffset(at), to = docOffset(at + token.length);
        return cursor ? EditorSelection.cursor(from)
            : EditorSelection.range(reverse ? to : from, reverse ? from : to);
    }), main);
    const view = new EditorView({doc, selection, parent: document.body, extensions: [
        EditorState.allowMultipleSelections.of(true),
        separator ? EditorState.lineSeparator.of(separator) : [],
        slot.of(extension('enabled')),
        EditorView.clipboardInputFilter.of(text => { filters.push(text); return filtered; }),
        EditorView.updateListener.of(update => transactions.push(...update.transactions.filter(tr => tr.docChanged))),
    ]});
    try {
        for (const mode of modes) {
            view.dispatch({effects: slot.reconfigure(extension(mode))});
            const start = view.state;
            const clipboardData = new DataTransfer();
            clipboardData.setData('text/plain', clip);
            const event = new ClipboardEvent('paste', {clipboardData, bubbles: true, cancelable: true});
            view.contentDOM.dispatchEvent(event);
            if (transactions.length !== 1 || !event.defaultPrevented) throw new Error(`Paste not dispatched: ${name}`);
            const tr = transactions.pop(), changes = [];
            tr.changes.iterChanges((from, to, _fromB, _toB, insert) =>
                changes.push([bytes(start, from), bytes(start, to), insert.toString()]));
            rows.push({name, mode, doc, separator, clip, selection: ranges(start), main,
                filters: filters.splice(0), changes, event: tr.annotation(Transaction.userEvent),
                scroll: tr.scrollIntoView, output: tr.state.doc.toString(), serialized: tr.state.sliceDoc(),
                ranges: ranges(tr.state), outputMain: tr.state.selection.mainIndex});
            view.setState(start);
        }
    } finally {
        view.destroy();
    }
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
