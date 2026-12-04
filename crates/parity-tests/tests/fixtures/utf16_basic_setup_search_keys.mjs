// node utf16_basic_setup_search_keys.mjs <local-archive-dir> <linux|mac|windows>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 4);
const archives = resolve(process.argv[2]), platform = process.argv[3];
const navigatorPlatform = {linux: 'Linux x86_64', mac: 'MacIntel', windows: 'Win32'}[platform];
assert.ok(navigatorPlatform);
Object.defineProperty(globalThis, 'navigator', {value: {platform: navigatorPlatform, userAgent: '', vendor: ''}});
const scratch = mkdtempSync(join(tmpdir(), 'utf16-basic-setup-search-keys.'));
try {
    const {load, pins} = pinnedModules(archives, scratch);
    // Preflight the full dependency closure so the loader cannot download.
    for (const name of ['codemirror', '@codemirror/autocomplete', '@codemirror/commands', '@codemirror/language',
        '@codemirror/lint', '@codemirror/search', '@codemirror/state', '@codemirror/streamparser', '@codemirror/view',
        '@lezer/common', '@lezer/highlight', '@lezer/lr', '@marijn/find-cluster-break', 'crelt', 'style-mod', 'w3c-keyname']) {
        assert.ok(existsSync(join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${pins.get(name).version}.tgz`)), name);
    }
    const {basicSetup, minimalSetup} = await load('codemirror');
    const {EditorSelection, EditorState, Text, Transaction} = await load('@codemirror/state');
    const {EditorView, runScopeHandlers, showPanel} = await load('@codemirror/view');
    const search = await load('@codemirror/search');
    const {SearchQuery, getSearchQuery, searchKeymap, searchPanelOpen, setSearchQuery} = search;
    const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
    const command = f => Object.keys(search).find(name => search[name] === f) ?? null;
    assert.deepEqual(searchKeymap.map(b => [b.key, command(b.run), command(b.shift), b.scope ?? 'editor', !!b.preventDefault]), [
        ['Mod-f', 'openSearchPanel', null, 'editor search-panel', false],
        ['F3', 'findNext', 'findPrevious', 'editor search-panel', true],
        ['Mod-g', 'findNext', 'findPrevious', 'editor search-panel', true],
        ['Escape', 'closeSearchPanel', null, 'editor search-panel', false],
        ['Mod-Shift-l', 'selectSelectionMatches', null, 'editor', false],
        ['Mod-Alt-g', 'gotoLine', null, 'editor', false],
        ['Mod-d', 'selectNextOccurrence', null, 'editor', true],
    ]);
    assert.ok(searchKeymap.every(b => !b.mac && !b.linux && !b.win && !b.stopPropagation));
    const mod = platform === 'mac' ? 'm' : 'c', wrongMod = mod === 'm' ? 'c' : 'm';
    const find = ['f', 70, mod], next = ['g', 71, mod], prev = ['G', 71, mod + 's'];
    const f3 = ['F3', 114, ''], shiftF3 = ['F3', 114, 's'], esc = ['Escape', 27, ''];
    const add = ['d', 68, mod], all = ['L', 76, mod + 's'], go = ['g', 71, mod + 'a'];
    const panel = 'search-panel', editor = 'editor';
    const lines = ['  \ud800 cat \ud800 cat(', 'cat 😀 cat'];
    for (const [name, initial, steps] of [
        ['stock', [2, 3], [
            {key: ['f', 70, wrongMod], scope: panel}, {key: find}, {key: find, scope: panel, input: 'focused'},
            {key: f3, scope: panel, input: 'focused'}, {key: find, select: [4, 7], input: 'unfocused'},
            {key: f3, scope: panel, input: 'focused'}, {key: shiftF3, scope: panel, input: 'focused'},
            {key: next, input: 'unfocused', query: 'c(a)t', regexp: true}, {key: prev, input: 'unfocused'},
            {key: esc, scope: panel, input: 'focused'}, {key: esc, scope: panel}, {key: f3},
        ]],
        ['guards', [0, 0], [
            {key: all}, {key: add}, {key: f3}, {key: next, scope: panel, input: 'focused'},
            {key: next, scope: panel, input: 'unfocused', query: '(', regexp: true},
            {key: f3, query: 'absent', input: 'unfocused'}, {key: prev, scope: panel, input: 'focused'},
            {key: ['Enter', 13, ''], scope: panel, input: 'focused'},
            {key: esc, scope: editor, input: 'unfocused'}, {key: esc},
        ]],
        ['selection', [4, 4], [
            {key: add}, {key: add, scope: panel}, {key: add}, {key: all},
            {key: find}, {key: esc}, {key: all}, {key: all, scope: panel},
            {key: esc, scope: panel, input: 'unfocused', inside: true},
        ]],
        ['dialog', [0, 0], [{key: go, scope: panel}, {key: go}]],
        // Use the base key code except on Windows, where Ctrl-Alt can be AltGr.
        ['dialog-layout-key', [0, 0], [{key: ['©', 71, mod + 'a']}]],
        ['minimal', [4, 7], [{key: find}, {key: f3}, {key: add}, {key: all}, {key: go}]],
    ]) {
        let state = EditorState.create({doc: Text.of(lines), selection: EditorSelection.single(...initial),
            extensions: [name === 'minimal' ? minimalSetup : basicSetup, EditorState.readOnly.of(name === 'selection')]});
        let tx, calls, active, specs = [], panels = [];
        const other = {};
        const field = {select() { calls.push('select'); }, focus() { calls.push('focus'); active = field; }};
        // The real stock constructor and mount run against only the node
        // operations they need. No browser, drawing, or layout is involved.
        globalThis.document = {
            createTextNode() { return {nodeType: 3}; },
            createElement() { return {nodeType: 1, appendChild() {}, setAttribute(name) {
                if (name === 'main-field') Object.assign(this, field);
            }}; },
        };
        const view = {
            get state() { return state; }, root: {get activeElement() { return active; }},
            focus() { calls.push('editor'); },
            plugin() { return {specs, panels}; },
            dispatch(spec) {
                assert.equal(tx, null);
                tx = spec instanceof Transaction ? spec : state.update(spec);
                state = tx.state;
                const nextSpecs = state.facet(showPanel).filter(Boolean);
                panels = nextSpecs.map(ctor => {
                    if (specs.includes(ctor)) return panels[specs.indexOf(ctor)];
                    if (!searchPanelOpen(state)) {
                        // The real gotoLine command registered a dialog. Its
                        // rendering and transaction belong to the native host.
                        calls.push('goto');
                        return null;
                    }
                    const instance = ctor(view);
                    instance.mount();
                    return {dom: {querySelector: selector => selector === '[main-field]' ? field : null,
                        contains: node => node === field || node === other}};
                });
                specs = nextSpecs;
            },
        };
        const output = steps.map(step => {
            if (step.select) state = state.update({selection: EditorSelection.single(...step.select)}).state;
            if (step.query) state = state.update({effects: setSearchQuery.of(new SearchQuery({search: step.query, regexp: step.regexp}))}).state;
            active = step.input === 'focused' ? field : step.inside ? other : null;
            const [key, keyCode, flags] = step.key;
            tx = null; calls = [];
            let stop = false;
            const handled = runScopeHandlers(view, {key, keyCode, altKey: flags.includes('a'), ctrlKey: flags.includes('c'),
                metaKey: flags.includes('m'), shiftKey: flags.includes('s'), stopPropagation() { stop = true; }}, step.scope ?? editor);
            const host = calls.join('+') || null;
            return {...step, handled, stop, host, open: searchPanelOpen(state), queryUnits: units(getSearchQuery(state).search),
                selection: state.selection.ranges.map(r => [r.anchor, r.head]), main: state.selection.mainIndex,
                tx: tx && host !== 'goto' ? {event: tx.annotation(Transaction.userEvent) ?? null,
                    announce: tx.effects.filter(e => e.is(EditorView.announce)).map(e => units(e.value))} : null};
        });
        console.log(JSON.stringify({platform, name, lines: lines.map(units), initial, steps: output}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
