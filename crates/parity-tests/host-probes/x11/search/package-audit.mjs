// Run through capture_browser_fixture.mjs to load the SHA-512-verified archive.
import {EditorState, Text} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import * as search from '@codemirror/search';

const rows = [];
const record = (...row) => rows.push(JSON.stringify(row));
record('runtime', Object.keys(search).sort());
function configure(...inputs) {
    return EditorState.create({extensions: inputs.map(input => search.search(input))});
}
const merged = search.getSearchQuery(configure({literal: true}, {regexp: true}));
record('merged defaults', merged.literal, merged.regexp);
for (const [name, a, b] of [
    ['literal', true, false], ['top', false, true], ['caseSensitive', true, false],
    ['regexp', true, false], ['wholeWord', true, false],
    ['createPanel', () => null, () => null], ['scrollToMatch', () => null, () => null],
]) {
    let conflict = false;
    try { configure({[name]: a}, {[name]: b}); } catch (e) {
        if (!String(e).includes('Config merge conflict')) throw e;
        conflict = true;
    }
    record('conflicting inputs', name, conflict);
}
const state = configure({createPanel(view) {
    record('createPanel', view.hasFocus, search.searchPanelOpen(view.state));
    const dom = document.createElement('div');
    dom.textContent = view.hasFocus ? 'Focused panel' : 'Sibling panel';
    dom.onclick = () => search.closeSearchPanel(view);
    return {dom, top: view.hasFocus};
}});
const views = [0, 1].map(() => new EditorView({state, parent: document.body}));
views[0].focus();
for (const v of views) search.openSearchPanel(v);
for (const v of views) {
    const panel = v.dom.querySelector('.cm-panel');
    const top = panel.parentElement.classList.contains('cm-panels-top');
    const box = panel.getBoundingClientRect(), editor = v.contentDOM.getBoundingClientRect();
    record('presented panel', panel.textContent, top, top ? box.bottom <= editor.top : box.top >= editor.bottom);
}
for (const v of [...views].reverse()) {
    v.dom.querySelector('.cm-panel').click();
    record('bound click', ...views.map(view => search.searchPanelOpen(view.state)));
}
for (const v of views) v.destroy();

const doc = EditorState.create({doc: 'x\nzoo'}).doc;
new search.RegExpCursor(doc, '(?<word>o+)', {test(from, to, m) {
    record('regex callback', from, to, m.index, m.input, m.groups.word);
    return true;
}}).next();
const raw = EditorState.create({doc: '\ud800'.repeat(3)}).doc;
const cursor = new search.SearchCursor(raw, '\ud800'.repeat(2));
const overlaps = [];
while (!cursor.nextOverlapping().done) overlaps.push([cursor.value.from, cursor.value.to]);
record('lone surrogate overlap', overlaps);
const huge = 'a'.repeat(2 ** 20 + 1);
record('long pattern valid', new search.SearchQuery({regexp: true, search: huge}).valid);
record('long grouped pattern valid', new search.SearchQuery({regexp: true, search: huge + '(?:b)'}).valid);
for (const [name, pattern] of [['long pattern', huge], ['long grouped pattern', huge + '(?:b)']]) {
    const hugeCursor = new search.RegExpCursor(doc, pattern);
    try { record(name + ' exec', hugeCursor.next().done); }
    catch (e) { record(name + ' exec', e.name, e.message.endsWith('Regular expression too large')); }
}
const decorated = '^(?<v>\\p{ASCII}[a-z]{2}\\x61' + huge + ')(?i:\\k<v>)$';
record('long capture valid', new search.SearchQuery({regexp: true, search: decorated}).valid);
for (const tail of ['(', '[z-a]', '\\p{Unknown}', '{3,2}', '\\2(a)'])
    record('long invalid', tail, new search.SearchQuery({regexp: true, search: huge + tail}).valid);
const prefix = 'OK|^(a|aa)+';
const copies = Array.from({length: 8}, (_, i) => '\\' + (i + 1)).join('');
const partition = 'OK|^' + '(a+)'.repeat(8) + '(b|c)\\9' + copies + '$';
const suffix = 'a'.repeat(30);
// The ambiguous Z branch precedes a copy containing two different letters.
const mixed = 'OK|^(?:a|aa)+Z|' + partition.slice(3).replace('(a+)(b|c)', '(b+)(c|d)');
for (const [pattern, tail] of [[prefix + '\\1$', '!'], ...['bc', 'bb', 'cc'].map(s => [prefix + '(b|c)\\2$', s]),
    [prefix + '(b|c)\\2$|^(a+)(bc)$', 'bc'], [prefix + '(?<letter>b|c)(?i:\\k<letter>)$|END', 'bCEND'],
    [prefix + '(b|c)\\2$|(?<tail>END)$', 'bcEND'], [prefix + '(?<letter>b|c)(?i:\\k<letter>)$', 'bB'],
    [prefix + '(b|c)\\2(?=$)', 'bc'], [prefix + '(b|c)\\2(?=$)', 'cc'],
    [prefix + '(b|c)\\2$|^(?=(a+)(bc)$)\\3\\4', 'bc'],
    [prefix + '(b|c)\\2$|(?<=(?<before>bc))(?<!zz)\\k<before>$', 'bcbc'],
    [prefix + '(b|c)\\2$|(?:(?<x>bc)|(?<x>ab))\\k<x>$', 'bcbc'],
    ...['bc', 'bb', 'bc' + suffix, 'bb' + suffix, 'cc' + suffix, 'bb' + suffix.slice(1)].map(s => [partition, s]),
    [partition.replace('(a+)', '(a+?)'), 'bb' + suffix], [partition + '|(?<later>END)$', 'bcEND'],
    [mixed, 'bbcc' + suffix + 'bb'], [mixed, 'bbccbb' + suffix],
    [partition.replace(copies, '(?i:' + copies + ')'), 'cc' + suffix.toUpperCase()]]) {
    const finiteDoc = EditorState.create({doc: 'OK\n' + 'a'.repeat(30) + tail}).doc;
    const finite = new search.RegExpCursor(finiteDoc, pattern);
    const hits = [];
    while (!finite.next().done) {
        const {from, to, match} = finite.value;
        hits.push([from, to, [...match], match.groups ? Object.entries(match.groups) : null]);
    }
    record('finite backreference', pattern, tail, hits);
}
const edits = new EditorView({state: EditorState.create({doc: 'OK\n' + 'a'.repeat(30) + 'bc', extensions: search.search()})});
const replacement = new search.SearchQuery({regexp: true, caseSensitive: true, search: prefix + '(b|c)\\2$|^(a+)(bc)$', replace: '<$3|$4>'});
edits.dispatch({effects: search.setSearchQuery.of(replacement)});
record('replace winning captures', search.replaceAll(edits), edits.state.doc.toString());
edits.destroy();
for (const tail of ['bc', 'bb' + suffix]) {
    const view = new EditorView({state: EditorState.create({doc: 'OK\n' + suffix + tail, extensions: search.search()})});
    const replace = '<$1|$8|$9>';
    view.dispatch({effects: search.setSearchQuery.of(new search.SearchQuery({regexp: true, caseSensitive: true, search: partition, replace}))});
    record('replace partition', tail, partition, replace, search.replaceAll(view), view.state.doc.toString());
    view.destroy();
}
// Exercise the stock controls, not a synthetic command target. Keep the
// ambiguous reference subjects short; the native scale tests use algebra.
for (const [letter, n, lazy, folded] of [['a', 11, false, false], ['α', 12, true, true], ['😀', 11, false, false]]) {
    const source = letter.repeat(n), copy = folded ? source.toUpperCase() : source;
    const pattern = `OK|^(${letter}+${lazy ? '?' : ''})` + `(${letter}+)`.repeat(7) + '(b|c)\\9' +
        (folded ? `(?i:${copies})$|never\\nHERE` : copies + '$');
    for (const tail of ['bc', 'bb' + copy, 'bc' + copy]) {
        const line = source + tail;
        const view = new EditorView({parent: document.body, state: EditorState.create({doc:'OK\n'+line,
            extensions:[search.search({regexp:true}), search.search({caseSensitive:true, top:true})]})});
        search.openSearchPanel(view);
        const field = name => view.dom.querySelector(`.cm-search [name=${name}]`);
        if (!field('re').checked || !field('case').checked || !view.dom.querySelector('.cm-panels-top .cm-search'))
            throw new Error('stock config did not reach the mounted controls');
        field('search').value = pattern;
        field('replace').value = '<$1|$2|$8|$9>';
        field('replace').dispatchEvent(new Event('change'));
        const cursor = search.getSearchQuery(view.state).getCursor(view.state);
        const hits = [];
        while (!cursor.next().done) hits.push([cursor.value.from, cursor.value.to, [...cursor.value.match]]);
        field('next').click();
        const {from,to} = view.state.selection.main;
        field('replaceAll').click();
        record('stock copy form', pattern, line, hits, [from,to], view.state.doc.toString());
        view.destroy();
    }
}
// Keep the two original audit controls as well as the full exec arrays.
const limited = new search.RegExpCursor(EditorState.create({doc: 'OK\n' + 'a'.repeat(30) + 'bc'}).doc, partition);
record('live capture budget control', partition, limited.next().value.match[0], limited.next().done);
const deep = '(?:'.repeat(512) + 'a' + ')'.repeat(512);
const one = EditorState.create({doc: 'a'}).doc;
record('nesting budget control', new search.SearchQuery({regexp: true, search: deep}).valid,
    new search.RegExpCursor(one, deep).next().value.match[0]);
for (const [prefix, body, tail, subject] of [
    ['', 'a', '', 'banana'], ['', 'a', '', 'x'],
    ['^x', '(a)|b', '+(c)$', 'xabbc'], ['', String.raw`[()]\)`, '', '())'],
    ['^(?i:', '(?<v>a+)', String.raw`\k<v>)$`, 'aAAa'],
    ['', '[z-a]', '', 'z'], ['', String.raw`(a)\2`, '', 'a'], ['', 'a', '(', 'a'], ['', 'a', ')', 'a'],
]) {
    const p = prefix + '(?:'.repeat(512) + body + ')'.repeat(512) + tail;
    const q = new search.SearchQuery({regexp: true, caseSensitive: true, search: p});
    let c;
    try { c = new search.RegExpCursor(Text.of([subject]), p); }
    catch (err) { if (err.name !== 'SyntaxError' || q.valid) throw err; }
    const hits = c ? [] : null;
    if (c) while (!c.next().done) hits.push([c.value.from, c.value.to, [...c.value.match]]);
    record('nested wrappers', prefix, body, tail, subject, q.valid, hits);
}
// LF and CR in a Text.of entry are content. Only the inserted separator
// starts another cursor fragment or a new linewise regex input.
for (const lines of [['A\nB\r', 'X'], ['A', 'B\r', 'X']]) {
    const text = Text.of(lines);
    const calls = [];
    const literal = new search.SearchCursor(text, 'B', 0, text.length, undefined, (from, to, buf, start) => {
        calls.push([from, to, buf, start]); return true;
    });
    literal.next();
    const pattern = String.raw`A\x0aB\x0d$|X`;
    const hits = [];
    const re = new search.RegExpCursor(text, pattern);
    while (!re.next().done) hits.push([re.value.from, re.value.to, re.value.match.input, re.value.match.index]);
    record('stored cursor windows', lines, calls, pattern, hits);
}
for (const regexp of [false, true]) {
    const state = EditorState.create({doc: 'xy\nz', extensions: search.search({regexp})});
    const q = new search.SearchQuery({search: '', regexp});
    const cursor = q.getCursor(state, 1, 4), hits = [];
    while (!cursor.next().done) hits.push([cursor.value.from, cursor.value.to]);
    const view = new EditorView({state});
    const handled = search.selectMatches(view);
    record('empty query cursor', regexp, q.valid, hits, handled, search.searchPanelOpen(view.state));
    view.destroy();
}
for (const [opening, head, input, current] of [
    ['α\n🦀Z', 2, ':1', '0123456789'], // The opening offset is inside a pair.
    ['a\nbc', 0, '+1:1', 'éa🦀!'], // The current offset is inside a pair.
    ['α\n🦀Z', 2, 'bad', 'unchanged selection'],
]) {
    const scrolls = [];
    const view = new EditorView({state: EditorState.create({doc: opening, selection: {anchor: head}, extensions: EditorView.updateListener.of(update => {
        for (const tr of update.transactions) for (const e of tr.effects)
            if (e.is(EditorView.scrollIntoView(0).type)) scrolls.push([e.value.range.head, e.value.y]);
    })}), parent: document.body});
    search.gotoLine(view);
    view.dispatch({changes: {from: 0, to: view.state.doc.length, insert: current}, selection: {anchor: 0}});
    const field = view.dom.querySelector('.cm-goto-line input');
    field.value = input;
    field.form.requestSubmit();
    await new Promise(resolve => setTimeout(resolve, 0));
    record('edited goto', opening, head, input, current, view.state.selection.main.head, scrolls, !view.dom.querySelector('.cm-goto-line'));
    view.destroy();
}
globalThis.nativeSupport = rows;
