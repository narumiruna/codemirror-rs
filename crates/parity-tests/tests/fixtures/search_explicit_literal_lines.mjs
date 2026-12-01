// From the repository root, with curl blocked on PATH:
// node crates/parity-tests/tests/fixtures/search_explicit_literal_lines.mjs <archive-root> | diff - crates/parity-tests/tests/fixtures/search_explicit_literal_lines.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

// Native storage uses an extra CR in the break when line content ends in CR.
function native(doc) {
    const offsets = new Map([[0, 0]]);
    let raw = '', utf16 = 0, bytes = 0, first = true;
    for (const line of doc.iterLines()) {
        if (!first) {
            const ending = raw.endsWith('\r') ? '\r\n' : '\n';
            raw += ending;
            offsets.set(++utf16, bytes += ending.length);
        }
        first = false;
        for (const ch of line) {
            raw += ch;
            offsets.set(utf16 += ch.length, bytes += Buffer.byteLength(ch));
        }
    }
    return {raw, byte(at) { assert.ok(offsets.has(at), `invalid position ${at}`); return offsets.get(at); }};
}

const scratch = mkdtempSync(join(tmpdir(), 'search-explicit-literal-lines-'));
try {
    const modules = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState} = await modules.load('@codemirror/state');
    const {ViewPlugin} = await modules.load('@codemirror/view');
    const {SearchQuery, findNext, findPrevious, openSearchPanel, replaceAll, search, setSearchQuery} =
        await modules.load('@codemirror/search');
    for (const [name, version] of [['@codemirror/search', '6.7.3'], ['@codemirror/state', '6.7.6'], ['@codemirror/view', '6.44.0']]) {
        const pin = modules.pins.get(name);
        assert.equal(pin.version, version);
        console.log(JSON.stringify({kind: 'pin', name, version, integrity: pin.integrity}));
    }

    function example(separator, lines, pattern, options) {
        const extensions = search();
        const source = lines.join(separator);
        const state = EditorState.create({doc: source, extensions: [extensions, EditorState.lineSeparator.of(separator)]});
        const {raw, byte} = native(state.doc);
        const {wholeWord, reject, replacement} = options ?? {};
        const visits = [];
        const query = new SearchQuery({search: pattern, wholeWord, replace: replacement, test(text, _state, from, to) {
            assert.equal(text, state.doc.sliceString(from, to));
            visits.push([byte(from), byte(to)]);
            return from !== reject;
        }});
        return {extensions, state, query, byte, visits, input: {separator, source, raw, pattern, wholeWord, reject: reject === undefined ? undefined : byte(reject), replacement}};
    }

    for (const [id, separator, lines, pattern, options, from = 0, trailing = 0] of [
        ['whole-word test and rejection across a content CR', '::', ['🦀 A\r', 'β / A\r', 'β / A\r', 'βx / A', 'β'], 'a\\r\\nβ', {wholeWord: true, reject: 3}, 3, 1],
        ['LF alone matches the complete native terminator', '\r\n', ['🦀 A\r', 'β A', 'β'], '\\nβ'],
        ['LF without a content CR does not skip that content', '::', ['🦀 A\r', 'β A', 'β'], 'A\\nβ'],
        ['preserve a lone CR as line content', '\r\n', ['🦀 A\rβ'], 'A\\rβ'],
    ]) {
        const {state, query, input, byte, visits} = example(separator, lines, pattern, options);
        const to = state.doc.length - trailing;
        const matches = [...query.getCursor(state, from, to)].map(hit => [byte(hit.from), byte(hit.to), hit.precise]);
        console.log(JSON.stringify({kind: 'cursor', id, ...input, range: [byte(from), byte(to)], visits, matches}));
    }

    for (const [id, command, at] of [['forward wrap', findNext, 3], ['backward wrap', findPrevious, 8], ['replace all', replaceAll, 0]]) {
        const {state: initial, query, input, byte, visits} = example('::', ['🦀A\r', 'B\r', 'β!'], 'A\\r\\nB\\r\\nβ', {replacement: 'X::Y'});
        const state = initial.update({selection: {anchor: at}, effects: setSearchQuery.of(query)}).state;
        let tx;
        assert.ok(command({state, plugin() { return null; }, dispatch(spec) { tx = state.update(spec); }}), id);
        const after = native(tx.newDoc);
        const {anchor, head} = tx.newSelection.main;
        const action = command === findNext ? 'findNext' : command === findPrevious ? 'findPrevious' : 'replaceAll';
        console.log(JSON.stringify({kind: 'command', id, ...input, action, at: byte(at), visits,
            selected: [after.byte(anchor), after.byte(head)], result: after.raw}));
    }

    for (const gap of [499, 500]) {
        const lines = ['[\r', ...Array(124).fill('\r'), 'A\r', 'β\r', ...Array(121).fill('\r'), 'x'.repeat(gap - 498) + ']'];
        const {state, query, extensions, input, byte, visits} = example('::', lines, 'A\\r\\nβ');
        const visibleRanges = [{from: 0, to: 1}, {from: gap + 1, to: gap + 2}];
        assert.equal(visibleRanges[1].to, state.doc.length);
        const view = {state, visibleRanges, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert.ok(openSearchPanel(view));
        view.dispatch({effects: setSearchQuery.of(query)});
        const plugin = extensions.find(ext => ext.inner instanceof ViewPlugin)?.inner;
        assert.ok(plugin);
        const cursor = plugin.create(view).decorations.iter();
        const matches = [];
        for (; cursor.value; cursor.next()) matches.push([byte(cursor.from), byte(cursor.to), cursor.value.spec.class]);
        console.log(JSON.stringify({kind: 'highlight', id: `gap of ${gap} logical units`, ...input, visits, matches,
            ranges: visibleRanges.map(({from, to}) => [byte(from), byte(to)])}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
