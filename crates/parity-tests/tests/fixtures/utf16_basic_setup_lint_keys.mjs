// node utf16_basic_setup_lint_keys.mjs <local-archive-dir> <linux|mac|windows>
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
const scratch = mkdtempSync(join(tmpdir(), 'utf16-basic-setup-lint-keys.'));
try {
    const {load, pins} = pinnedModules(archives, scratch);
    // Require all archives in the runtime closure before the loader runs.
    for (const name of ['codemirror', '@codemirror/autocomplete', '@codemirror/commands', '@codemirror/language',
        '@codemirror/lint', '@codemirror/search', '@codemirror/state', '@codemirror/streamparser', '@codemirror/view',
        '@lezer/common', '@lezer/highlight', '@lezer/lr', '@marijn/find-cluster-break', 'crelt', 'style-mod', 'w3c-keyname']) {
        assert.ok(existsSync(join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${pins.get(name).version}.tgz`)), name);
    }
    const {basicSetup, minimalSetup} = await load('codemirror');
    const {Compartment, EditorSelection, EditorState, Text} = await load('@codemirror/state');
    const {keymap, runScopeHandlers, showPanel} = await load('@codemirror/view');
    const {diagnosticCount, lintKeymap, nextDiagnostic, openLintPanel, setDiagnostics} = await load('@codemirror/lint');
    assert.deepEqual(lintKeymap, [
        {key: 'Mod-Shift-m', run: openLintPanel, preventDefault: true},
        {key: 'F8', run: nextDiagnostic},
    ]);
    const basicKeys = EditorState.create({extensions: basicSetup}).facet(keymap);
    assert.deepEqual(basicKeys.at(-1).slice(-2), lintKeymap);

    const mod = platform === 'mac' ? 'm' : 'c', wrongMod = mod === 'm' ? 'c' : 'm';
    const open = ['M', 77, mod + 's'], next = ['F8', 119, ''];
    const lines = ['x😀\ud800 y', 'end'];
    const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
    for (const [name, initial, diagnostics, steps] of [
        ['empty', [0, 0], [], [
            {key: next}, {key: ['M', 77, wrongMod + 's']}, {key: ['m', 77, mod]},
            {key: open, scope: 'lint-panel'},
            {key: ['N', 77, mod + 's']}, // Match the base name by key code.
            {key: open}, {key: next}, {key: open, scope: 'search-panel'},
        ]],
        ['read-only', [0, 0], [[2, 3], [4, 5], [10, 10]], [
            {key: next, scope: 'lint-panel'}, {key: next, scope: 'search-panel'},
            {key: ['F8', 119, 's']}, {key: ['F8', 119, mod]},
            {key: next}, {key: next}, {key: next}, {key: next},
            {key: open}, {key: open}, {key: next}, {key: next, remove: true}, {key: open},
        ]],
        ['selected', [2, 3], [[2, 3]], [{key: next}, {key: open}, {key: next}]],
        ['minimal', [0, 0], [[2, 3]], [{key: next}, {key: open}]],
        ['filtered', [0, 0], [], [{key: open}, {key: next}]],
    ]) {
        const setup = new Compartment();
        const extensions = [setup.of(name === 'minimal' ? minimalSetup : basicSetup),
            EditorState.readOnly.of(name === 'read-only')];
        if (name === 'filtered') extensions.push(EditorState.transactionFilter.of(() => []));
        let state = EditorState.create({doc: Text.of(lines), selection: EditorSelection.single(...initial), extensions});
        if (diagnostics.length) {
            state = state.update(setDiagnostics(state, diagnostics.map(([from, to]) =>
                ({from, to, severity: 'warning', message: '\udc00'})))).state;
        }
        let tx, focused, tabToggle;
        const view = {
            get state() { return state; },
            setTabFocusMode() { tabToggle = true; },
            plugin() {
                // Expose the registered panel via getPanel without mounting a DOM.
                const specs = state.facet(showPanel).filter(Boolean);
                const panels = specs.map(() => ({dom: {querySelector(selector) {
                    assert.equal(selector, '.cm-panel-lint ul');
                    return {focus() { focused = true; }};
                }}}));
                return {specs, panels, activateHover() { /* No hover UI in this replay. */ }};
            },
            dispatch(spec) {
                assert.equal(tx, null);
                tx = state.update(spec);
                state = tx.state;
            },
        };
        const output = steps.map(step => {
            if (step.remove) state = state.update({effects: setup.reconfigure([])}).state;
            const [key, keyCode, flags] = step.key;
            tx = null; focused = false; tabToggle = false;
            let stop = false;
            const handled = runScopeHandlers(view, {key, keyCode, ctrlKey: flags.includes('c'), metaKey: flags.includes('m'),
                shiftKey: flags.includes('s'), stopPropagation() { stop = true; }}, step.scope ?? 'editor');
            return {...step, handled, stop, focused, tabToggle, open: state.facet(showPanel).some(Boolean), count: diagnosticCount(state),
                selection: [state.selection.main.anchor, state.selection.main.head],
                tx: tx && {scroll: tx.scrollIntoView, changed: tx.docChanged, selection: !!tx.selection, effects: tx.effects.length}};
        });
        console.log(JSON.stringify({platform, name, lines: lines.map(units), initial, diagnostics, steps: output}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
