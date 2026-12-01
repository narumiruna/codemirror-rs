// From the repository root, with curl blocked on PATH:
// node crates/parity-tests/tests/fixtures/search_explicit_regexp_lines.mjs <archive-root> | diff - crates/parity-tests/tests/fixtures/search_explicit_regexp_lines.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

// Map pinned UTF-16 positions to native UTF-8 offsets. A native break after a
// content CR uses CRLF so the content CR does not become part of the break.
function native(text) {
    const offsets = [0];
    let raw = '', bytes = 0, first = true;
    for (const line of text.iterLines()) {
        if (first) {
            first = false;
        } else {
            const separator = raw.endsWith('\r') ? '\r\n' : '\n';
            raw += separator;
            offsets.push(bytes += separator.length);
        }
        for (const ch of line) {
            if (ch.length === 2) offsets.push(undefined);
            raw += ch;
            offsets.push(bytes += Buffer.byteLength(ch));
        }
    }
    const byte = pos => {
        assert.notEqual(offsets[pos], undefined, `invalid native position ${pos}`);
        return offsets[pos];
    };
    return {raw, byte};
}

const scratch = mkdtempSync(join(tmpdir(), 'search-explicit-regexp-lines-'));
try {
    const modules = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState, Transaction} = await modules.load('@codemirror/state');
    const {EditorView} = await modules.load('@codemirror/view');
    const {SearchQuery, findNext, findPrevious, replaceAll, replaceNext, search, setSearchQuery} =
        await modules.load('@codemirror/search');
    for (const [name, version] of [['@codemirror/search', '6.7.3'], ['@codemirror/state', '6.7.6'], ['@codemirror/view', '6.44.0']]) {
        const pin = modules.pins.get(name);
        assert.equal(pin.version, version);
        console.log(JSON.stringify({kind: 'pin', name, version, integrity: pin.integrity}));
    }

    const pattern = '(A)(\\r)(\\n)(β)';
    for (const [id, command, separator, searchText, replace, selected] of [
        ['next scans logical CR plus LF with custom output', findNext, '::', pattern, '', false],
        ['previous wraps to the last logical match', findPrevious, '\r\n', pattern, '', false],
        ['physical extra CR is not regex input', findNext, '::', 'A\\r\\r\\nβ', '', false],
        ['content CR is still available to linewise search', findNext, '\n', 'A(\\x0d)$', '', false],
        ['guarded LF finds the logical content CR and line break', findNext, '\n', pattern, '', false],
        ['guarded LF wraps Find Previous', findPrevious, '\n', pattern, '', false],
        ['guarded LF replacement expands a bare captured line break', replaceAll, '\n', pattern, '[$3$4]', false],
        ['guarded LF replacement preserves a captured content CR', replaceNext, '\n', pattern, '<$&>', true],
        ['all replacements expand only the logical capture break', replaceAll, '\r\n', pattern, '[$2$3$4]', false],
        ['next replacement maps selection and scroll over the parsed insertion', replaceNext, '\r\n', pattern, '<$&>', true],
    ]) {
        const source = ['🦀A\r', 'β / A\r', 'β'].join(separator);
        let state = EditorState.create({doc: source, extensions: [search(), EditorState.lineSeparator.of(separator)]});
        const before = native(state.doc);
        const selection = selected ? {anchor: 2, head: 6} : {anchor: 0, head: 0};
        const query = new SearchQuery({search: searchText, regexp: true, caseSensitive: true, replace});
        assert.ok(query.valid, id);
        state = state.update({selection, effects: setSearchQuery.of(query)}).state;
        const matches = [...query.getCursor(state)].map(({from, to, match}) => [before.byte(from), before.byte(to), [...match]]);
        let tx;
        assert.equal(command({state, plugin() { return null; }, dispatch(spec) { tx = state.update(spec); }}), !!tx, id);
        let result = null;
        if (tx) {
            const after = native(tx.newDoc);
            const range = value => [after.byte(value.anchor), after.byte(value.head)];
            const changes = [];
            tx.changes.iterChanges((from, to, _newFrom, _newTo, insert) => {
                changes.push([before.byte(from), before.byte(to), native(insert).raw]);
            }, true);
            result = {changes, raw: after.raw, selection: range(tx.newSelection.main),
                announce: tx.effects.filter(effect => effect.is(EditorView.announce)).map(effect => effect.value),
                scroll: tx.effects.filter(effect => effect.is(EditorView.scrollIntoView(0).type)).map(effect => range(effect.value.range)),
                event: tx.annotation(Transaction.userEvent)};
        }
        console.log(JSON.stringify({kind: 'command', id, action: command === findNext ? 'findNext' : command === findPrevious ? 'findPrevious' :
            command === replaceAll ? 'replaceAll' : 'replaceNext', source, separator, pattern: searchText, replace,
            raw: before.raw, before: [before.byte(selection.anchor), before.byte(selection.head)], matches, result}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
