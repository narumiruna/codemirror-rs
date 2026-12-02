// node crates/parity-tests/tests/fixtures/search_utf16_scroll_override.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'search-utf16-scroll-'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), scratch);
    const {Compartment, EditorSelection, EditorState, Prec, StateEffect, Text, Transaction} = await load('@codemirror/state');
    const {EditorView} = await load('@codemirror/view');
    const {findNext, findPrevious, replaceNext, replaceAll, selectMatches, search, SearchQuery,
        setSearchQuery} = await load('@codemirror/search');
    for (const [name, version] of [['search', '6.7.3'], ['state', '6.7.6'], ['view', '6.44.0']]) {
        assert.equal(pins.get(`@codemirror/${name}`).version, version);
    }

    const commands = {findNext, findPrevious, replaceNext, replaceAll, selectMatches};
    const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
    const linesOf = doc => doc.toJSON().map(units);
    const range = ({anchor, head}) => [anchor, head];
    const selection = sel => sel ? [sel.mainIndex, sel.ranges.map(range)] : null;
    const custom = StateEffect.define();
    const scrollEffect = EditorView.scrollIntoView(0).type;
    const cases = [
        {name: 'default selection reveal', callbacks: []},
        {name: 'one callback reused in two configurations', callbacks: ['custom', 'custom']},
        {name: 'distinct callbacks conflict', callbacks: ['custom', 'center'], conflict: true},
        {name: 'distinct callbacks conflict across precedence', callbacks: ['custom', 'high-center'], conflict: true},
        {name: 'adding a conflicting callback is rejected', callbacks: ['custom', 'center'], conflict: 'reconfigure'},
        {name: 'removing callbacks restores default', remove: true},
        {name: 'literal find previous wraps', action: 'findPrevious', before: [0, 0]},
        {name: 'read-only find still calls override', readOnly: true},
        {name: 'regex find next from a surrogate interior', regexp: true, lines: ['x😀a'], before: [2, 2], query: 'a'},
        {name: 'regex find previous selects a surrogate interior', regexp: true, action: 'findPrevious',
            lines: ['x😀a'], before: [4, 4], query: '\\B', callbacks: ['high-center']},
        {name: 'replace next only selects', action: 'replaceNext', before: [0, 0]},
        {name: 'literal replacement maps after parsing stored breaks', action: 'replaceNext', callbacks: ['center']},
        {name: 'regex replacement expands captures before mapping', action: 'replaceNext', regexp: true,
            query: '(h)(it)', replacement: '$2$1::\ud800!', callbacks: ['center']},
        {name: 'change filter maps the override back', action: 'replaceNext', regexp: true,
            query: '(h)(it)', replacement: '$2$1::\ud800!', callbacks: ['center'], filter: 'reject'},
        {name: 'transaction filter drops the override without default reveal', filter: 'drop'},
        {name: 'replace next with no following match', action: 'replaceNext', lines: ['😀 hit']},
        {name: 'imprecise replace next with no following match', action: 'replaceNext', lines: ['ﬃ'],
            before: [0, 0], query: 'i'},
        {name: 'read-only replace next does not invoke the override', action: 'replaceNext', readOnly: true},
        {name: 'no hit does not invoke the override', action: 'findPrevious', lines: ['no hit here'], query: 'miss'},
        {name: 'replace all does not invoke the override', action: 'replaceAll'},
        {name: 'select matches does not invoke the override', action: 'selectMatches', regexp: true},
    ];

    for (const spec of cases) {
        const {name, action = 'findNext', lines = ['😀 hit hit', 'tail\udc00'], before = [6, 3],
            query = 'hit', replacement = 'longer::\ud800', regexp = false, filter = null,
            callbacks = ['custom'], remove = false, readOnly = false, conflict = false} = spec;
        const separator = '::';
        const calls = [];
        const slot = new Compartment();
        const handlers = new Map(callbacks.map(kind => [kind, (sel, view) => {
            calls.push({kind, target: range(sel), before: range(view.state.selection.main), lines: linesOf(view.state.doc)});
            return kind === 'custom' ? custom.of(kind) : EditorView.scrollIntoView(
                EditorSelection.range(sel.head, sel.anchor), {x: 'end', y: 'center', xMargin: 12, yMargin: 24});
        }]));
        const overrides = callbacks.map(kind => {
            const ext = search({scrollToMatch: handlers.get(kind)});
            return kind === 'high-center' ? Prec.high(ext) : ext;
        });
        const initial = conflict === 'reconfigure' ? overrides.slice(0, 1) : overrides;
        const extensions = [search(), slot.of(initial), EditorState.allowMultipleSelections.of(true),
            EditorState.readOnly.of(readOnly), EditorState.lineSeparator.of(separator)];
        if (filter === 'reject') extensions.push(EditorState.changeFilter.of(tr => !tr.docChanged));
        if (filter === 'drop') extensions.push(EditorState.transactionFilter.of(tr => {
            if (!tr.isUserEvent('select.search')) return tr;
            return {selection: tr.selection, userEvent: 'select.search',
                effects: tr.effects.filter(effect => effect.is(EditorView.announce))};
        }));

        const searchQuery = new SearchQuery({search: query, replace: replacement, literal: true, caseSensitive: true, regexp});
        assert.ok(searchQuery.valid, name);
        const create = () => EditorState.create({doc: Text.of(lines), selection: EditorSelection.single(...before), extensions});
        if (conflict) {
            const check = conflict === 'reconfigure' ? () => create().update({effects: slot.reconfigure(overrides)}).state : create;
            assert.throws(check, /Config merge conflict for field scrollToMatch/, name);
            assert.deepEqual(calls, [], name);
            console.log(JSON.stringify({name, callbacks, conflict}));
            continue;
        }
        let state = create().update({effects: setSearchQuery.of(searchQuery)}).state;
        if (remove) state = state.update({effects: slot.reconfigure([])}).state;
        let tx;
        const handled = commands[action]({state, plugin() { return null; }, dispatch(spec) {
            assert.equal(tx, undefined, name);
            tx = spec instanceof Transaction ? spec : state.update(spec);
        }});
        assert.equal(handled, !!tx, name);
        assert.ok(calls.length <= 1, name);
        const result = tx ? {
            lines: linesOf(tx.newDoc), selected: selection(tx.selection), selection: selection(tx.newSelection),
            event: tx.annotation(Transaction.userEvent),
            effects: tx.effects.map(effect => {
                if (effect.is(EditorView.announce)) return ['announce', units(effect.value)];
                if (effect.is(custom)) return ['custom', effect.value];
                assert.ok(effect.is(scrollEffect), name);
                const {range: target, x, y, xMargin, yMargin} = effect.value;
                return ['scroll', range(target), x, y, xMargin, yMargin];
            }),
        } : null;
        assert.ok(!tx?.scrollIntoView, name);
        console.log(JSON.stringify({name, action, lines: lines.map(units), before, query: units(query),
            replacement: units(replacement), separator: units(separator), regexp, filter, callbacks, remove,
            readOnly, expected: {handled, calls, result}}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
