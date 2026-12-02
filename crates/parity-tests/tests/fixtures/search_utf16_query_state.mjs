// node crates/parity-tests/tests/fixtures/search_utf16_query_state.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'search-unit-query-state.'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2] ?? root), root);
    assert.equal(pins.get('@codemirror/search').version, '6.7.3');
    const {EditorState, EditorSelection, StateEffect, Text, Transaction} = await load('@codemirror/state');
    const {EditorView, ViewPlugin, showPanel} = await load('@codemirror/view');
    const {SearchQuery, search, getSearchQuery, searchPanelOpen, openSearchPanel, closeSearchPanel, setSearchQuery,
        findNext, findPrevious, replaceNext, replaceAll, selectMatches} = await load('@codemirror/search');
    const units = text => Array.from({length: text.length}, (_, at) => text.charCodeAt(at));
    const spec = ({test, ...input}) => new SearchQuery({...input, test: test ? (value, state, from) => state.doc.lineAt(from).number >= test : undefined});
    const wireSpec = ({search, replace = '', ...options}) => ({search: units(search), replace: units(replace), ...options});
    const describe = ({search, replace, caseSensitive, literal, regexp, wholeWord, valid, test}) =>
        ({search: units(search), replace: units(replace), caseSensitive, literal, regexp, wholeWord, valid, test: !!test});
    const doc = Text.of(['A\ud800 Cat cat', '\tcat \\n']);
    let state = EditorState.create({doc, selection: EditorSelection.single(1, 2)});
    const commands = {findNext, findPrevious, replaceNext, replaceAll, selectMatches};
    const viewFor = (active, dispatch) => {
        const input = {focus() {}, select() {}};
        return {
            state, root: {activeElement: active === 'focused' ? input : null}, focus() {},
            dispatch,
            plugin() {
                if (active === 'missing') return null;
                const specs = state.facet(showPanel);
                return {specs, panels: specs.map(() => ({dom: {querySelector: () => input, contains: element => element === input}}))};
            },
        };
    };
    for (const action of [
        {op: 'probe'},
        {op: 'set', queries: [{search: 'ignored', replace: 'x'}]},
        {op: 'command', cmd: 'findNext', input: 'missing'},
        {op: 'open', input: 'focused'},
        {op: 'select', range: [3, 6]},
        {op: 'open', input: 'missing'},
        {op: 'open', input: 'unfocused'},
        {op: 'set', queries: [{search: 'c(a)t', regexp: true, wholeWord: true, replace: '$1\\n'}]},
        {op: 'cursor'},
        {op: 'command', cmd: 'replaceNext', input: 'focused'},
        {op: 'set', queries: [{search: 'cat', wholeWord: true, test: 2, replace: '\\t\udfff'}]},
        {op: 'cursor'},
        {op: 'command', cmd: 'replaceAll', input: 'focused'},
        {op: 'close', input: 'focused'},
        {op: 'close', input: 'missing'},
        {op: 'select', range: [0, 0]},
        {op: 'open', input: 'missing'},
        {op: 'set', queries: [{search: 'unused', literal: true}, {search: '(', regexp: true, replace: '*'}]},
        {op: 'command', cmd: 'findPrevious', input: 'unfocused'},
        {op: 'close', input: 'focused'},
        {op: 'command', cmd: 'selectMatches', input: 'missing'},
        {op: 'remove'},
    ]) {
        let tr;
        const dispatch = spec => { assert.equal(tr, undefined); tr = spec instanceof Transaction ? spec : state.update(spec); };
        let handled = null, hits = null;
        switch (action.op) {
            case 'select': dispatch({selection: EditorSelection.single(...action.range)}); break;
            case 'set': dispatch({effects: action.queries.map(input => setSearchQuery.of(spec(input)))}); break;
            case 'open': handled = openSearchPanel(viewFor(action.input, dispatch)); break;
            case 'close': handled = closeSearchPanel(viewFor(action.input, dispatch)); break;
            case 'command': handled = commands[action.cmd](viewFor(action.input, dispatch)); break;
            case 'remove': dispatch({effects: StateEffect.reconfigure.of([])}); break;
            case 'cursor': hits = [...getSearchQuery(state).getCursor(state)].map(hit => ({
                range: [hit.from, hit.to], precise: hit.precise, captures: hit.match ? [...hit.match].map(text => text == null ? null : units(text)) : []})); break;
        }
        const tx = tr ? {event: tr.annotation(Transaction.userEvent) ?? null,
            effects: tr.effects.length, announce: tr.effects.filter(e => e.is(EditorView.announce)).map(e => units(e.value))} : null;
        if (tr) state = tr.state;
        const {anchor, head} = state.selection.main;
        console.log(JSON.stringify({kind: 'step', action: {...action, queries: action.queries?.map(wireSpec)}, handled, hits, tx,
            panel: searchPanelOpen(state), query: describe(getSearchQuery(state)), doc: state.doc.toJSON().map(units), selection: [anchor, head]}));
    }
    for (const {name, lines, range, separator, options, configs, selectionAfter} of [
        {name: '100 logical units before expanding separator', lines: ['a'.repeat(98), '\ud800'], range: [0, 100], separator: '<news>'},
        {name: '101 logical units', lines: ['a'.repeat(99), '😀'], range: [0, 101], separator: '\r\n'},
        {name: 'escape only LF in mixed stored content', lines: ['\udfff\r', 'a\n'], range: [0, 5], separator: '\r\n'},
        {name: 'configured flags and literal selected units', lines: ['\udfff\r', 'a\n'], range: [0, 5], separator: ':', options: {caseSensitive: true, wholeWord: true, literal: true}},
        {name: 'append derives from starting rather than result selection', lines: ['abc\ud800'], range: [3, 4], selectionAfter: [0, 2]},
        {name: 'disjoint defaults and repeated equal values merge', lines: ['before cat'], range: [7, 10],
            configs: [{caseSensitive: true}, {literal: true, wholeWord: true, caseSensitive: true}]},
    ]) {
        const config = separator ? [EditorState.lineSeparator.of(separator)] : [];
        const extension = configs?.map(flags => search(flags)) ?? (options ? [search(options)] : []);
        let state = EditorState.create({doc: Text.of(lines), selection: EditorSelection.single(...range),
            extensions: [...config, ...extension]});
        if (selectionAfter) state = state.update({effects: StateEffect.appendConfig.of(search()), selection: EditorSelection.single(...selectionAfter)}).state;
        console.log(JSON.stringify({kind: 'derived', name, lines: lines.map(units), range, separator: units(separator ?? ''), options,
            configs, selectionAfter, query: describe(getSearchQuery(state))}));
    }
    const conflict = [{caseSensitive: true}, {caseSensitive: false}];
    assert.throws(() => EditorState.create({extensions: conflict.map(config => search(config))}), /Config merge conflict/);
    const before = EditorState.create({doc: 'cat', selection: EditorSelection.single(0, 3), extensions: search(conflict[0])});
    assert.throws(() => before.update({effects: StateEffect.appendConfig.of(search(conflict[1]))}).state, /Config merge conflict/);
    const kept = before.update({effects: StateEffect.reconfigure.of(search(conflict[1]))}).state;
    console.log(JSON.stringify({kind: 'config', inputs: conflict, before: describe(getSearchQuery(before)), kept: describe(getSearchQuery(kept))}));
    const highlighter = search()[1].inner;
    assert.ok(highlighter instanceof ViewPlugin);
    for (const {name, lines, ranges, visible, input, open = true} of [
        {name: 'literal scan may enter a paired scalar from the visible edge', lines: ['x😀x😀'], ranges: [[0, 3]],
            visible: [[2, 4]], input: {search: 'x😀'}},
        {name: 'unescaped literal margin crosses a stored break', lines: ['x\ud800', 'X\n\r'], ranges: [[1, 4]],
            visible: [[2, 3]], input: {search: '\ud800\\nX', caseSensitive: true}},
        {name: 'merge viewports when separation is 499 units', lines: ['x'.repeat(251) + 'QQ' + 'y'.repeat(350)],
            ranges: [[0, 0]], visible: [[0, 2], [501, 503]], input: {search: 'Q{2}', regexp: true}},
        {name: 'keep viewports separate when separation is 500 units', lines: ['x'.repeat(251) + 'QQ' + 'y'.repeat(350)],
            ranges: [[0, 0]], visible: [[0, 2], [502, 504]], input: {search: 'Q{2}', regexp: true}},
        {name: 'zero length regex mark can match a caret', lines: ['xx cat cat'], ranges: [[3, 3], [7, 10]],
            visible: [[0, 10]], input: {search: '(?=cat)', regexp: true}},
        {name: 'no marks while the panel is closed', lines: ['x cat cat'], ranges: [[2, 5]],
            visible: [[0, 9]], input: {search: 'cat'}, open: false},
        {name: 'invalid query has no marks', lines: ['cat ( dog'], ranges: [[2, 2]],
            visible: [[0, 5]], input: {search: '(', regexp: true}},
    ]) {
        state = EditorState.create({doc: Text.of(lines), selection: EditorSelection.create(ranges.map(([a, h]) => EditorSelection.range(a, h))),
            extensions: [search(), EditorState.allowMultipleSelections.of(true)]});
        if (open) openSearchPanel(viewFor('missing', spec => {state = state.update(spec).state;}));
        state = state.update({effects: setSearchQuery.of(spec(input))}).state;
        const marks = [];
        const decorations = highlighter.create({state, visibleRanges: visible.map(([from, to]) => ({from, to}))}).decorations;
        for (let mark = decorations.iter(); mark.value; mark.next()) {
            marks.push({range: [mark.from, mark.to], selected: mark.value.spec.class.includes('selected')});
        }
        console.log(JSON.stringify({kind: 'marks', name, lines: lines.map(units), ranges, visible, input: wireSpec(input), open, marks}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
