// From the repository root, pass the local npm archive root:
// node crates/parity-tests/tests/fixtures/search_multiline_navigation.mjs <archive-root> | diff - crates/parity-tests/tests/fixtures/search_multiline_navigation.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

// Convert a reference UTF-16 position to a raw source index, then to bytes.
// A default logical line break can occupy two source bytes.
function offsets(raw, separator) {
    let at = 0;
    const indices = new Map([[0, 0]]);
    for (const match of raw.matchAll(separator === undefined ? /\r\n|[^]/gu : /[^]/gu)) {
        const text = match[0];
        at += text === '\r\n' ? 1 : text.length;
        indices.set(at, match.index + text.length);
    }
    const index = pos => {
        assert.ok(indices.has(pos), `not a source boundary: ${pos}`);
        return indices.get(pos);
    };
    return {index, byte: pos => Buffer.byteLength(raw.slice(0, index(pos)))};
}

const scratch = mkdtempSync(join(tmpdir(), 'search-multiline-navigation-'));
try {
    const modules = pinnedModules(resolve(process.argv[2]), scratch);
    const {SearchQuery, findNext, findPrevious, openSearchPanel, replaceAll, replaceNext, search, selectMatches, setSearchQuery} =
        await modules.load('@codemirror/search');
    const {EditorState, Transaction} = await modules.load('@codemirror/state');
    const {EditorView, ViewPlugin} = await modules.load('@codemirror/view');
    for (const [name, version] of [['@codemirror/search', '6.7.3'], ['@codemirror/state', '6.7.6'], ['@codemirror/view', '6.44.0']]) {
        const pin = modules.pins.get(name);
        assert.equal(pin.version, version);
        console.log(JSON.stringify({kind: 'pin', name, version, integrity: pin.integrity}));
    }

    const commands = {findNext, findPrevious, selectMatches, replaceNext, replaceAll};
    const source = parts => parts.map(part => typeof part === 'string' ? part : part[0].repeat(part[1])).join('');
    const mixed = {parts: ['🦀 A\r\nβ / A\rβ / A\nβ'], pattern: '(A)(\\n)(β)'};
    const literal = {...mixed, regexp: false, pattern: 'A\\nβ'};
    const overlap = {parts: ['🦀A\r\nβ\r\nZ!'], regexp: false, pattern: 'A\\nβ\\nZ'};
    for (const example of [
        {...mixed, id: 'next wraps across CRLF', action: 'findNext', at: 'end'},
        {...mixed, id: 'previous wraps to the last match', action: 'findPrevious'},
        {...mixed, id: 'select all three break forms', action: 'selectMatches'},
        {...mixed, id: 'replace reversed last match and wrap in the old text', action: 'replaceNext', selected: 'A\nβ', reverse: true, replace: '<$3:$1$2>'},
        {...mixed, id: 'copy lone CR capture before an LF insertion', action: 'replaceNext', selected: 'A\rβ', replace: '$1$2\\n$3'},
        {...mixed, id: 'replace all and copy the full capture', action: 'replaceAll', replace: '<$&>'},
        {...mixed, id: 'raw CRLF pattern does not match default line breaks', action: 'findNext', pattern: 'A\\r\\nβ'},
        {id: 'bounded backreference sees equal logical breaks', action: 'findNext', parts: ['🦀\r\n\rA'], pattern: '(\\n)\\1'},
        {id: 'empty matches advance across complete logical breaks', action: 'selectMatches', parts: ['x\r\n🦀\r\nβ'], pattern: '\\s*?'},
        {id: 'folded capture offsets compose with CRLF offsets', action: 'replaceAll', parts: ['🦀 ſ\r\nK'], pattern: '\\b(ſ)\\n(K)\\b', replace: '$2$1'},
        {id: 'explicit LF keeps a lone CR as content', action: 'findNext', parts: ['🦀 A\rβ'], separator: '\n', pattern: 'A\\rβ'},
        {id: 'forward scan grows a logical chunk', action: 'findNext', parts: ['🦀', ['x\r\n', 2498], 'A\r\nβ'], pattern: 'A\\nβ'},
        {id: 'reverse window counts one unit per CRLF', action: 'findPrevious', at: 'end', parts: ['A\rβ\r', ['x\r\n', 3750], 'A\nβ\r', ['z\r\n', 200]], pattern: 'A\\nβ'},
        {id: 'linewise find next starts after a lone CR', action: 'findNext', parts: ['🦀 A\rβ1\r\nβ2\nβ3'], pattern: '(?-m:^(β)(.)$)'},
        {id: 'linewise reverse window counts CRLF as one unit', action: 'findPrevious', at: 'end',
            parts: ['🦀\rβ1\r', ['x\r\n', 3750], 'β2'], pattern: '(?-m:^(β)(.)$)'},
        {id: 'linewise dotAll cannot consume a logical break', action: 'selectMatches',
            parts: ['🦀 A\rβ / A\u2028β'], pattern: 'A(?s:(.))β'},
        {id: 'linewise replace next wraps to a lone CR line', action: 'replaceNext',
            parts: ['🦀 A\rβ1\r\nβ2'], pattern: '(?-m:^(β)(.)$)', selected: 'β2', reverse: true, replace: '<$2$1>'},
        {id: 'linewise bounded lookbehind cannot cross a logical break', action: 'replaceAll',
            parts: ['🦀\rβ!\r\nβ!\rβ!'], pattern: '(?<=\\x0d)(β)|(?<=(β))(!)', replace: '<$2$3>'},
        {id: 'linewise empty and trailing lines keep original offsets', action: 'selectMatches',
            parts: ['🦀\r\r\nβ\r\n'], pattern: '(?-m:^$)'},
        {id: 'linewise explicit LF keeps a lone CR as content', action: 'findNext',
            parts: ['🦀 A\rβ'], separator: '\n', pattern: 'A(?s:(.))β'},
        {...literal, id: 'literal select all three line break forms', action: 'selectMatches'},
        {...literal, id: 'literal CRLF query is not normalized', action: 'findNext', pattern: 'A\\r\\nβ'},
        {...literal, id: 'literal escape opt out retains a backslash n', action: 'selectMatches', literal: true,
            parts: [...literal.parts, ' / A\\nβ']},
        {...literal, id: 'literal replace all preserves unmatched endings', action: 'replaceAll',
            parts: [...literal.parts, '\r\ntail\r'], replace: '$&\\rnew'},
        {id: 'literal replace all skips an imprecise scalar match after CRLF', action: 'replaceAll', regexp: false,
            parts: ['🦀\r\nﬃ\rf\r'], pattern: '\\nf', replace: '@'},
        {...literal, id: 'literal replace reversed last match then wrap', action: 'replaceNext',
            selected: 'A\nβ', reverse: true, replace: '<\\n>'},
        {...overlap, id: 'literal forward wrap adds logical units', action: 'findNext', atText: '\r\nβ'},
        {...overlap, id: 'literal backward wrap subtracts logical units', action: 'findPrevious', atText: 'Z'},
        {...literal, id: 'literal reverse window counts one unit per CRLF', action: 'findPrevious', at: 'end',
            parts: ['A\r\nβ\r', ['x\r\n', 3750], 'A\rβ\r', ['z\r\n', 200]]},
        {...literal, id: 'literal explicit LF keeps lone CR content', action: 'findNext',
            parts: ['🦀 A\rβ'], separator: '\n', pattern: 'A\\rβ'},
    ]) {
        const {id, parts, pattern, action, separator, at, atText, selected, reverse, replace = '', regexp = true} = example;
        const raw = source(parts);
        const before = offsets(raw, separator);
        const extensions = [search(), EditorState.allowMultipleSelections.of(true)];
        if (separator !== undefined) extensions.push(EditorState.lineSeparator.of(separator));
        let state = EditorState.create({doc: raw, extensions});
        let anchor = at === 'end' ? state.doc.length : 0;
        if (atText !== undefined) {
            const rawAt = raw.indexOf(atText);
            assert.ok(rawAt >= 0, id);
            anchor = state.toText(raw.slice(0, rawAt)).length;
        }
        let head = anchor;
        if (selected !== undefined) {
            const rawStart = raw.indexOf(selected);
            assert.ok(rawStart >= 0, id);
            anchor = state.toText(raw.slice(0, rawStart)).length;
            head = anchor + state.toText(selected).length;
            if (reverse) [anchor, head] = [head, anchor];
        }
        const visits = [];
        const query = new SearchQuery({search: pattern, regexp, literal: example.literal, replace,
            test(_text, _state, from, to) { visits.push([before.byte(from), before.byte(to)]); return true; }});
        assert.ok(query.valid, id);
        state = state.update({selection: {anchor, head}, effects: setSearchQuery.of(query)}).state;
        let tx;
        const handled = commands[action]({state, plugin() { return null; }, dispatch(spec) { tx = state.update(spec); }});
        assert.equal(handled, !!tx, id);
        let result = null;
        if (tx) {
            const changes = [];
            let rawAfter = '', last = 0;
            tx.changes.iterChanges((from, to, _newFrom, _newTo, insert) => {
                rawAfter += raw.slice(last, before.index(from)) + insert.toString();
                last = before.index(to);
                changes.push([before.byte(from), before.byte(to), insert.toString()]);
            }, true);
            rawAfter += raw.slice(last);
            assert.equal(state.toText(rawAfter).toString(), tx.newDoc.toString(), id);
            const after = offsets(rawAfter, separator);
            const range = value => [after.byte(value.anchor), after.byte(value.head)];
            result = {
                changes, selected: tx.selection?.ranges.map(range) ?? null,
                selection: tx.newSelection.ranges.map(range),
                announce: tx.effects.filter(e => e.is(EditorView.announce)).map(e => e.value),
                scroll: tx.effects.filter(e => e.is(EditorView.scrollIntoView(0).type)).map(e => range(e.value.range)),
                event: tx.annotation(Transaction.userEvent),
            };
        }
        console.log(JSON.stringify({kind: 'command', id, parts, separator, pattern, replace, action,
            regexp: regexp ? undefined : false, literal: example.literal,
            before: [before.byte(anchor), before.byte(head)], visits, result}));
    }

    for (const {id, raw, pattern, from, to, reject} of [
        {id: 'linewise cursor keeps the first line prefix and clips the last line', raw: '🦀 β0\r\nβ1\rβ2tail\nβ3',
            pattern: '(?-m:^(β)(.)$)', from: 'β0', to: 'tail', reject: 'β1'},
        {id: 'linewise bounded cursor keeps capture context before the scan start', raw: '🦀\rβ!\r\nβ!',
            pattern: '(?-m:(?<=^(β))(!)$)', from: '!', to: '\n'},
    ]) {
        const state = EditorState.create({doc: raw});
        const byte = offsets(raw).byte;
        const doc = state.doc.toString();
        const start = doc.indexOf(from), end = doc.indexOf(to, start);
        assert.ok(start >= 0 && end > start, id);
        const visits = [];
        const query = new SearchQuery({search: pattern, regexp: true, test(text, _state, from, to) {
            visits.push([byte(from), byte(to)]);
            return text !== reject;
        }});
        assert.ok(query.valid, id);
        const matches = Array.from(query.getCursor(state, start, end), hit => [byte(hit.from), byte(hit.to), ...hit.match]);
        console.log(JSON.stringify({kind: 'cursor', id, raw, pattern, range: [byte(start), byte(end)], reject, visits, matches}));
    }

    for (const {id, raw, pattern, from, to, rejectAt, wholeWord} of [
        {id: 'literal clipping and normalization precision', raw: '🦀 e\rＥ\r\né\r\nf\nℯ\rf',
            pattern: 'e\\n', from: 'Ｅ', to: 'ℯ'},
        {id: 'literal whole word applies before rejecting a candidate', raw: '🦀 xA\nβ / A\r\nβy / A\rβ! / A\nβ!',
            pattern: 'a\\nβ', wholeWord: true, rejectAt: 'A\rβ!'},
        {id: 'literal whole word treats a lone CR as a fragment boundary', raw: 'p\ra\u200d\u200db a',
            pattern: 'a', wholeWord: true},
        {id: 'literal raw LF in the query matches a full CRLF', raw: '🦀\r\nﬃ\r\nffi\r\nfF',
            pattern: '\nf', from: '\nﬃ'},
    ]) {
        const state = EditorState.create({doc: raw});
        const byte = offsets(raw).byte;
        const doc = state.doc.toString();
        const start = from === undefined ? 0 : doc.indexOf(from);
        const end = to === undefined ? doc.length : doc.indexOf(to);
        const rejected = rejectAt === undefined ? undefined : Buffer.byteLength(raw.slice(0, raw.indexOf(rejectAt)));
        assert.ok(start >= 0 && end > start && (rejectAt === undefined || raw.includes(rejectAt)), id);
        const visits = [];
        const query = new SearchQuery({search: pattern, wholeWord, test(text, _state, from, to) {
            assert.equal(text, doc.slice(from, to), id);
            visits.push([byte(from), byte(to)]);
            return byte(from) !== rejected;
        }});
        const matches = Array.from(query.getCursor(state, start, end), hit => [byte(hit.from), byte(hit.to), hit.precise]);
        console.log(JSON.stringify({kind: 'literalCursor', id, raw, pattern, range: [byte(start), byte(end)],
            wholeWord, rejected, visits, matches}));
    }

    // Run the pinned ViewPlugin with measured ranges supplied by a test host.
    // The highlighter reads only state and visibleRanges, so no DOM is needed.
    const extensions = search();
    const highlighter = extensions.find(ext => ext.inner instanceof ViewPlugin)?.inner;
    assert.ok(highlighter);
    for (const {id, parts, pattern, spans, selected} of [
        {id: 'clipped viewport expands logical margins', ...overlap, spans: [[3, 4]], selected: [2, 7]},
        ...[499, 500].map(gap => ({id: `visible ranges separated by ${gap} logical units`,
            parts: ['[', ['x\r\n', 125], 'A\r\nβ', ['x\r\n', 122], ['x', gap - 497], ']'],
            pattern: 'A\\nβ', spans: [[0, 1], [gap + 1, gap + 2]]})),
    ]) {
        const raw = source(parts);
        const byte = offsets(raw).byte;
        const query = new SearchQuery({search: pattern});
        const visibleRanges = spans.map(([from, to]) => ({from, to}));
        const selection = selected && {anchor: selected[0], head: selected[1]};
        const view = {state: EditorState.create({doc: raw, extensions, selection}), visibleRanges,
            dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert.ok(openSearchPanel(view));
        view.dispatch({effects: setSearchQuery.of(query)});
        const matches = [];
        const cursor = highlighter.create(view).decorations.iter();
        for (; cursor.value; cursor.next()) {
            matches.push([byte(cursor.from), byte(cursor.to), cursor.value.spec.class]);
        }
        console.log(JSON.stringify({kind: 'literalHighlight', id, parts, pattern,
            ranges: spans.map(span => span.map(byte)), selected: selected?.map(byte), matches}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
