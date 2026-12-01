// Replay with Node and the directory of SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert(process.argv.length === 3 || process.argv.slice(3).join() === 'frontmatter',
    'expected a directory of pinned npm archives and optional frontmatter');
const frontmatter = process.argv[3] === 'frontmatter';
const scratch = mkdtempSync(join(tmpdir(), 'xml-viewport-close-tags.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {autoCloseTags, xmlLanguage} = await load('@codemirror/lang-xml');
    const {EditorSelection, EditorState, Text, Transaction} = await load('@codemirror/state');
    const {EditorView} = await load('@codemirror/view');
    const {LanguageSupport} = await load('@codemirror/language');
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const support = new LanguageSupport(xmlLanguage, autoCloseTags);
    const parser = frontmatter ? yamlFrontmatter({content: support}) : support;
    const header = '---\r\ntitle: 説明 😀\n---\r\n';

    const cases = [
        ['close open tag', '<root><子 note="😀"|', '>'],
        ['slash over current closer', '<root>\r plain\r\n  <child>é<|>tail', '/'],
        ['already closed', '<root>\r  <child|</child>\r\n</root>', '>'],
        ['parent already closed', '<root>\r\n <child|</root>', '>'],
        ['replace following angle', '<root|>text', '>'],
        ['comment', '<root><!-- <child| -->', '>'],
        ['attribute', '<root note="<|">', '/'],
        ['multiple carets', '<a note="😀"|\r\n<b|\rplain|', '>', 2],
        ['unrelated text', '<root><a|', 'x'],
    ].map(([name, text, typed, main]) => [name, (frontmatter ? header : '') + text, typed, main]);
    if (frontmatter) {
        cases.push(['header', header.replace('説明', '説|明') + '<root/>', '>']);
        cases.push(['body plus header caret', header.replace('説明', '説|明') + '<root|', '>', 1]);
    }
    for (const [name, marked, typed, main = 0] of cases) for (const separator of [null, '||']) {
        let raw = '';
        const ranges = marked.split('|').slice(0, -1).map(part => {
            raw += part;
            return EditorSelection.cursor(projectedOffsets(raw).units);
        });
        raw += marked.slice(marked.lastIndexOf('|') + 1);
        const source = raw;
        const input = separator === null ? source : Text.of(source.split(/\r?\n/));
        const selection = EditorSelection.create(ranges, main);
        let state = EditorState.create({doc: input, selection, extensions: [
            parser, EditorState.allowMultipleSelections.of(true),
            separator === null ? [] : EditorState.lineSeparator.of(separator),
        ]});
        const capture = () => {
            const {byteAt} = projectedOffsets(raw);
            return state.selection.ranges.map(r => [byteAt(r.anchor), byteAt(r.head), r.assoc]);
        };
        const before = capture();
        const steps = [];
        const view = {state, composing: false, dispatch(transactions) {
            for (const tr of transactions) {
                assert.equal(tr.startState, state);
                const old = Buffer.from(raw);
                const {byteAt} = projectedOffsets(raw);
                const edits = [], shards = [];
                let cursor = 0;
                tr.changes.iterChanges((from, to, _fromB, _toB, insert) => {
                    const start = byteAt(from), end = byteAt(to), value = insert.toString();
                    shards.push(old.subarray(cursor, start), Buffer.from(value));
                    cursor = end;
                    edits.push([start, end, value]);
                });
                raw = Buffer.concat([...shards, old.subarray(cursor)]).toString();
                state = tr.state;
                steps.push({event: tr.annotation(Transaction.userEvent), edits, selection: capture()});
            }
            this.state = state;
        }};
        const [handler] = state.facet(EditorView.inputHandler);
        let builds = 0;
        let base;
        const defaultInput = () => {
            if (!base) {
                builds++;
                base = state.update({...state.replaceSelection(typed), userEvent: 'input.type', scrollIntoView: true});
            }
            return base;
        };
        const head = state.selection.main.head;
        const handled = handler(view, head, head, typed, defaultInput);
        if (!handled) view.dispatch([defaultInput()]);
        assert.equal(builds, 1);
        assert.equal(state.selection.mainIndex, main);
        console.log(JSON.stringify({name, source, separator, before, main, typed, handled, result: raw, steps}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
