// Run from the repository root with Node 26 and curl blocked on PATH:
// node crates/parity-tests/tests/fixtures/search_regexp_empty_iterations.mjs <archive-root> | diff - crates/parity-tests/tests/fixtures/search_regexp_empty_iterations.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

// Map CodeMirror UTF-16 positions back to unsplit UTF-8 source boundaries.
function sourceOffsets(raw) {
    const indices = new Map([[0, 0]]);
    let at = 0;
    for (const {0: token, index} of raw.matchAll(/\r\n|./gsu)) {
        at += token === '\r\n' ? 1 : token.length;
        indices.set(at, index + token.length);
    }
    const index = at => {
        assert.ok(indices.has(at), `invalid source boundary ${at}`);
        return indices.get(at);
    };
    return {index, byte: at => Buffer.byteLength(raw.slice(0, index(at)))};
}

const scratch = mkdtempSync(join(tmpdir(), 'search-regexp-empty-iterations-'));
try {
    const modules = pinnedModules(resolve(process.argv[2]), scratch);
    const {SearchQuery, replaceAll, replaceNext, search, setSearchQuery} = await modules.load('@codemirror/search');
    const {EditorState, Transaction} = await modules.load('@codemirror/state');
    const {EditorView} = await modules.load('@codemirror/view');
    for (const [name, version] of [['@codemirror/search', '6.7.3'], ['@codemirror/state', '6.7.6'], ['@codemirror/view', '6.44.0']]) {
        const pin = modules.pins.get(name);
        assert.equal(pin.version, version);
        console.log(JSON.stringify({kind: 'pin', name, version, integrity: pin.integrity}));
    }

    for (const [id, raw, pattern] of [
        ['optional capture that can be empty', '🦀b ab\r\nb\rb', '(a?)?b'],
        ['backtrack from empty branch to consuming branch', '🦀éb b\r\néb', '(|é)?b'],
        ['nested captures distinguish required empty from unset', '🦀b ab\nb', '((a?)?)b'],
        ['counted optional capture', '🦀b ab\r\nb', '((a)?){0,1}b'],
        ['lazy alternative inside an optional group', '🦀a ba\ra', '(?:(a??)|b)?a'],
        ['alternatives without any captures change the full range', '🦀éb b\réb', '(?:|é)?b'],
        ['optional capture before a projected line break', '🦀\r\nb a\rb\nb', '(?:(a?)?\\n)b'],
        ['empty groups are skipped together', '🦀bb\r\nb', '(())?b'],
        ['hexadecimal escape can be skipped', '🦀b ab', '(\\x61?)?b'],
        ['Unicode surrogate-pair escape can be skipped', 'b 🦀b', '(\\uD83E\\uDD80?)?b'],
        ['control: optional nonempty group', '🦀b ab', '(a)?b'],
        ['control: required iteration can match empty', '🦀b ab', '((a)?){1}b'],
        ['control: required iteration in a variable repeat', '🦀b ab', '((a)?){1,2}b'],
    ]) {
        const replace = '[$1/$2:$&]';
        const {byte, index} = sourceOffsets(raw);
        const query = new SearchQuery({search: pattern, replace, regexp: true, caseSensitive: true});
        assert.ok(query.valid, id);
        const state = EditorState.create({doc: raw, extensions: [search()]})
            .update({effects: setSearchQuery.of(query)}).state;
        const matches = [...query.getCursor(state)];
        const hit = ({from, to, match}) => [byte(from), byte(to), raw.slice(index(from), index(to)), ...match.slice(1)];
        const first = matches[0];
        assert.ok(first, id);
        const selected = state.update({selection: {anchor: first.from, head: first.to}}).state;
        const run = (command, before) => {
            let tx;
            assert.ok(command({state: before, dispatch(spec) { tx = before.update(spec); }}), id);
            const changes = [];
            let after = '', last = 0;
            tx.changes.iterChanges((from, to, _newFrom, _newTo, insert) => {
                after += raw.slice(last, index(from)) + insert.toString();
                last = index(to);
                changes.push([byte(from), byte(to), insert.toString()]);
            }, true);
            after += raw.slice(last);
            assert.equal(before.toText(after).toString(), tx.newDoc.toString(), id);
            const afterByte = sourceOffsets(after).byte;
            const selection = range => [afterByte(range.anchor), afterByte(range.head)];
            const announce = tx.effects.filter(e => e.is(EditorView.announce)).map(e => e.value);
            const scroll = tx.effects.filter(e => e.is(EditorView.scrollIntoView(0).type)).map(e => selection(e.value.range));
            return {changes, after, selection: selection(tx.newSelection.main), announce, scroll,
                event: tx.annotation(Transaction.userEvent)};
        };
        console.log(JSON.stringify({kind: 'search', id, raw, pattern, replace, matches: matches.map(hit),
            next: hit(query.create().nextMatch(state, state.doc.length, state.doc.length)),
            previous: hit(query.create().prevMatch(state, 0, 0)),
            replaceNext: run(replaceNext, selected), replaceAll: run(replaceAll, state)}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
