// Run with Node 26 and curl blocked on PATH:
// node crates/parity-tests/tests/fixtures/search_regexp_whole_word.mjs <archive-root> | diff - crates/parity-tests/tests/fixtures/search_regexp_whole_word.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

// Convert between the logical UTF-16 document and the original UTF-8 source.
function offsets(raw) {
    const indices = new Map([[0, 0]]);
    const units = new Map([[0, 0]]);
    let at = 0;
    for (const {0: token, index} of raw.matchAll(/\r\n|./gsu)) {
        at += token === '\r\n' ? 1 : token.length;
        indices.set(at, index + token.length);
        units.set(Buffer.byteLength(raw.slice(0, index + token.length)), at);
    }
    const index = at => {
        assert.ok(indices.has(at), `invalid source boundary ${at}`);
        return indices.get(at);
    };
    const byte = at => Buffer.byteLength(raw.slice(0, index(at)));
    const unit = byte => {
        assert.ok(units.has(byte), `invalid source byte ${byte}`);
        return units.get(byte);
    };
    return {index, byte, unit};
}

const scratch = mkdtempSync(join(tmpdir(), 'search-regexp-whole-word-'));
try {
    const modules = pinnedModules(resolve(process.argv[2]), scratch);
    const {SearchQuery, replaceAll, replaceNext, search, setSearchQuery} = await modules.load('@codemirror/search');
    const {EditorState, Transaction} = await modules.load('@codemirror/state');
    const {EditorView} = await modules.load('@codemirror/view');
    for (const [name, version] of [['@codemirror/search', '6.7.3'], ['@codemirror/state', '6.7.6'],
        ['@codemirror/view', '6.44.0'], ['@marijn/find-cluster-break', '1.0.4']]) {
        const pin = modules.pins.get(name);
        assert.equal(pin.version, version);
        console.log(JSON.stringify({kind: 'pin', name, version, integrity: pin.integrity}));
    }

    const linewise = '(foo)';
    const multiline = '(foo)|\\n#';
    for (const {id, raw, pattern = linewise, from = 0, to = Buffer.byteLength(raw),
        extra = '', head = 0, reject = null, wholeWord = true} of [
        {id: 'left joiner includes the word before punctuation', raw: '🦀 x\u200d!foo / foo'},
        {id: 'right joiner includes the word after punctuation', raw: 'foo!\u200dx / foo'},
        {id: 'linewise range starts after left context', raw: 'x\u200d!foo / foo', from: 5},
        {id: 'range end removes right context', raw: 'foo!\u200dx / foo', to: 3},
        {id: 'multiline range starts without left context', raw: 'x\u200d!foo\r\nfoo', from: 5, pattern: multiline},
        {id: 'joiner after projected CRLF joins word context', raw: 'foo\r\n\u200dx / foo\rfoo', pattern: multiline},
        {id: 'linewise search does not read the next line', raw: 'foo\r\n\u200dx / foo\rfoo'},
        {id: 'word characters are read at the selection head', raw: 'foo!\u200d§ / foo', extra: '§', head: 1},
        {id: 'control: configured characters outside their scope', raw: 'foo!\u200d§ / foo', extra: '§'},
        {id: 'a configured extending mark participates in the word test', raw: 'foo!\u093e / foo', extra: '\u093e', head: 1},
        {id: 'whole-word filtering precedes the query test', raw: 'x\u200d!foo / foo / foo', reject: 11},
        {id: 'control: no whole-word filter', raw: 'x\u200d!foo / foo', wholeWord: false},
        {id: 'control: empty matches bypass whole-word filtering', raw: 'foo!\u200dx / foo', pattern: '(?=o)'},
    ]) {
        const replace = '<$1:$&>';
        const {byte, index, unit} = offsets(raw);
        const visits = [];
        const query = new SearchQuery({search: pattern, replace, regexp: true, caseSensitive: true, wholeWord,
            test(text, _state, from, to) {
                visits.push([byte(from), byte(to), text]);
                return byte(from) !== reject;
            }});
        assert.ok(query.valid, id);
        const state = EditorState.create({doc: raw, selection: {anchor: unit(head)}, extensions: [search(),
            EditorState.languageData.of((_state, pos) => pos === 1 ? [{wordChars: extra}] : [])]})
            .update({effects: setSearchQuery.of(query)}).state;
        const hit = ({from, to, match}) => [byte(from), byte(to), ...match];
        const collect = run => {
            visits.length = 0;
            const result = run();
            return {result, visits: visits.slice()};
        };
        const cursor = collect(() => [...query.getCursor(state, unit(from), unit(to))].map(hit));
        const next = collect(() => {
            const found = query.create().nextMatch(state, state.doc.length, state.doc.length);
            return found ? hit(found) : null;
        });
        const previous = collect(() => {
            const found = query.create().prevMatch(state, 0, 0);
            return found ? hit(found) : null;
        });
        const run = (command, before) => collect(() => {
            let tx;
            if (!command({state: before, dispatch(spec) { tx = before.update(spec); }})) return null;
            const changes = [];
            let after = '', last = 0;
            tx.changes.iterChanges((from, to, _newFrom, _newTo, insert) => {
                after += raw.slice(last, index(from)) + insert.toString();
                last = index(to);
                changes.push([byte(from), byte(to), insert.toString()]);
            }, true);
            after += raw.slice(last);
            assert.equal(before.toText(after).toString(), tx.newDoc.toString(), id);
            const afterByte = offsets(after).byte;
            const selection = range => [afterByte(range.anchor), afterByte(range.head)];
            const announce = tx.effects.filter(e => e.is(EditorView.announce)).map(e => e.value);
            const scroll = tx.effects.filter(e => e.is(EditorView.scrollIntoView(0).type)).map(e => selection(e.value.range));
            return {changes, after, selection: selection(tx.newSelection.main), announce, scroll,
                event: tx.annotation(Transaction.userEvent)};
        });
        const first = next.result;
        // Keep the selection-dependent word rule in place for Replace All.
        const selected = first && state.update({selection: {anchor: unit(first[0]), head: unit(first[1])}}).state;
        console.log(JSON.stringify({kind: 'search', id, raw, pattern, from, to, extra, head, reject, wholeWord,
            replace, cursor, next, previous, replaceNext: selected && run(replaceNext, selected),
            replaceAll: run(replaceAll, state)}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
