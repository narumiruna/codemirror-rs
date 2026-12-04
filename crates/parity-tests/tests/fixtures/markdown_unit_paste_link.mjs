// node markdown_unit_paste_link.mjs <offline npm archives>
import assert from 'node:assert/strict';
import {appendFileSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide offline npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'markdown-unit-paste-link.'));
const units = str => str.split('').map(unit => unit.charCodeAt(0));
try {
    const {install, load} = pinnedModules(archives, scratch, {offline: true});
    appendFileSync(install('@codemirror/view').url, '\nexport {doPaste};\n');
    const {EditorView, doPaste} = await load('@codemirror/view');
    const md = await load('@codemirror/lang-markdown');
    const {EditorState, Text} = await load('@codemirror/state');
    const output = tr => ({
        lines: tr.state.doc.toJSON().map(units),
        selection: [tr.state.selection.main.anchor, tr.state.selection.main.head],
        scroll: tr.scrollIntoView,
        event: tr.isUserEvent('input.paste'),
    });
    for (const [name, lines, anchor, head, clipboard, sep, disabled = false] of [
        ['between surrogate units with exact clipboard units', ['a😀\ud800b'], 2, 3, 'www.example.test/\udc00'],
        ['backward selection keeps direction', ['a\ud800bc'], 3, 1, 'https://example.test'],
        ['one paragraph across a stored break', ['a\r', '🦀b'], 0, 6, 'mailto:a@example.test'],
        ['custom separator when parsing the generated edit', ['abc'], 0, 2, 'https://x.test/\udc00::z', '::'],
        ['plain text in a paragraph that also contains a link', ['text  [label](url)'], 0, 4, 'https://x.test'],
        ['selection inside an existing link', ['text  [label](url)'], 8, 10, 'https://x.test'],
        ['selection inside inline code', ['`abc`'], 2, 3, 'http://x.test'],
        ['selection touches the marker for emphasis', ['a *b*'], 1, 2, 'https://x.test'],
        ['plain text without a URL prefix', ['abc'], 0, 2, 'ftp://x.test'],
        ['empty selection', ['abc'], 1, 1, 'https://x.test'],
        ['disabled paste link', ['abc'], 0, 2, 'https://x.test', undefined, true],
    ]) {
        const separator = sep ? EditorState.lineSeparator.of(sep) : [];
        const create = extensions => EditorState.create({doc: Text.of(lines), selection: {anchor, head}, extensions: [extensions, separator]});
        const event = {clipboardData: {getData: () => clipboard}};
        const handler = md.pasteURLAsLink.domEventHandlers.paste;
        const state = create(md.markdown().language);
        let result;
        const handled = handler(event, {state, dispatch(spec) { result = output(state.update(spec)); }});
        assert.equal(handled, !!result);

        let filterCalls = 0, installedResult;
        const filtered = 'http://filtered.test/\ud800';
        const view = {
            state: create([md.markdown({pasteURLAsLink: !disabled}), EditorView.clipboardInputFilter.of(() => {
                filterCalls++;
                return filtered;
            })]),
            dispatch(...specs) { installedResult = output(this.state.update(...specs)); },
        };
        if (disabled || !handler(event, view)) doPaste(view, clipboard);
        assert(installedResult);
        console.log(JSON.stringify({name, lines: lines.map(units), selection: [anchor, head], clipboard: units(clipboard), separator: sep && units(sep),
            result: result ?? null, disabled, installed: installedResult, filterCalls, filtered: units(filtered)}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
