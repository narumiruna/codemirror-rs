// node utf16_basic_setup_completion_keys.mjs <local-archive-dir> <linux|mac|windows>
import assert from 'node:assert/strict';
import {appendFileSync, existsSync, mkdtempSync, rmSync} from 'node:fs';
import {fileURLToPath} from 'node:url';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 4);
const archives = resolve(process.argv[2]), platform = process.argv[3];
const navigatorPlatform = {linux: 'Linux x86_64', mac: 'MacIntel', windows: 'Win32'}[platform];
assert.ok(navigatorPlatform);
Object.defineProperty(globalThis, 'navigator', {value: {platform: navigatorPlatform, userAgent: '', vendor: ''}});
const scratch = mkdtempSync(join(tmpdir(), 'utf16-basic-setup-completion-keys.'));
const realNow = Date.now;
try {
    const {load, install, pins} = pinnedModules(archives, scratch);
    // Keep this replay offline, including the runtime dependency closure.
    for (const name of ['codemirror', '@codemirror/autocomplete', '@codemirror/commands', '@codemirror/language',
        '@codemirror/lint', '@codemirror/search', '@codemirror/state', '@codemirror/streamparser', '@codemirror/view',
        '@lezer/common', '@lezer/highlight', '@lezer/lr', '@marijn/find-cluster-break', 'crelt', 'style-mod', 'w3c-keyname']) {
        assert.ok(existsSync(join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${pins.get(name).version}.tgz`)), name);
    }
    const name = '@codemirror/autocomplete';
    assert.equal(pins.get(name).version, '6.20.4');
    // Expose only ready publication and effect identities. Do not replace key callbacks.
    appendFileSync(fileURLToPath(install(name).url), '\nexport {ActiveResult, completionConfig, completionState, '
        + 'setActiveEffect, setSelectedEffect, startCompletionEffect, closeCompletionEffect};\n');
    const {basicSetup, minimalSetup} = await load('codemirror');
    const {EditorSelection, EditorState, Prec, Transaction} = await load('@codemirror/state');
    const {keymap, runScopeHandlers} = await load('@codemirror/view');
    const {cursorDocEnd} = await load('@codemirror/commands');
    const {ActiveResult, completionConfig, completionState, setActiveEffect, setSelectedEffect,
        startCompletionEffect, closeCompletionEffect, pickedCompletion, completionKeymap,
        selectedCompletionIndex, startCompletion, closeCompletion, acceptCompletion} = await load(name);
    assert.deepEqual(completionKeymap.map(k => k.key ?? k.mac),
        ['Ctrl-Space', 'Alt-`', 'Alt-i', 'Escape', 'ArrowDown', 'ArrowUp', 'PageDown', 'PageUp', 'Enter']);
    for (const i of [0, 1, 2]) assert.equal(completionKeymap[i].run, startCompletion);
    assert.equal(completionKeymap[3].run, closeCompletion);
    assert.equal(completionKeymap[8].run, acceptCompletion);
    const basicKeys = EditorState.create({extensions: basicSetup}).facet(keymap);
    assert.equal(basicKeys[0], completionKeymap);
    assert.deepEqual(basicKeys.at(-1).slice(-11, -2), completionKeymap);

    const arrowDown = ['ArrowDown', 40, ''], arrowUp = ['ArrowUp', 38, ''];
    const pageDown = ['PageDown', 34, ''], pageUp = ['PageUp', 33, ''];
    const enter = ['Enter', 13, ''], escape = ['Escape', 27, ''];
    const labels = ['zero', 'one', 'two', 'three', 'four', 'five'];
    const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
    const options = labels.map(label => ({label, apply: label === 'two' ? '😀\ud800' : label}));
    const source = () => { throw new Error('this replay must not execute a source'); };
    const doc = 'x\udc00!';
    for (const [scenario, steps] of [
        ['ready', [
            {key: arrowDown, age: 74}, {key: pageUp, age: 74},
            {key: arrowDown, age: 75}, {key: pageDown, visible: 5}, {key: pageDown, visible: 5},
            {key: arrowDown}, {key: arrowUp}, {key: pageUp, visible: 1}, {key: pageUp},
            {key: arrowDown, scope: 'search-panel'}, {key: enter}, {key: escape},
        ]],
        ['unselected', [{key: pageUp, visible: 4}, {key: escape}]],
        ['unselected-forward', [{key: pageDown, visible: 4}, {key: pageUp, visible: 4}]],
        ['unselected-enter', [{key: enter}]],
        ['delayed-enter', [{key: enter, age: 74}]],
        ['read-only', [{key: arrowUp}, {key: pageUp, visible: 4}, {key: enter}, {key: escape}, {key: enter}]],
        ['early-close', [{key: escape, age: 0}, {key: escape, age: 1}]],
        ['start', [{key: [' ', 32, 'm']}, {key: [' ', 32, 'c'], scope: 'search-panel'},
            {key: [' ', 32, 'c']}, {key: ['`', 192, 'a']}, {key: ['i', 73, 'a']}, {key: ['I', 73, 'as']}]],
        ['home', [{key: ['Home', 36, '']}]],
        ['custom-highest', [{key: arrowDown}]],
        ['custom-high', [{key: arrowDown}]],
        ['minimal', [{key: escape}, {key: [' ', 32, 'c']}, {key: enter}]],
        ['filtered', [{key: enter}]],
    ]) {
        const config = {override: [source], selectOnOpen: !scenario.startsWith('unselected')};
        const extensions = scenario === 'minimal' ? [minimalSetup] : [basicSetup, completionConfig.of(config)];
        if (scenario === 'read-only') extensions.push(EditorState.readOnly.of(true));
        if (scenario.startsWith('custom-')) {
            const custom = keymap.of([{key: 'ArrowDown', run: cursorDocEnd, stopPropagation: true}]);
            extensions.unshift((scenario === 'custom-highest' ? Prec.highest : Prec.high)(custom));
        }
        if (scenario === 'filtered') extensions.push(EditorState.transactionFilter.of(tr =>
            tr.annotation(pickedCompletion) ? [] : tr));
        let state = EditorState.create({doc, selection: {anchor: 2}, extensions});
        let now = 100, tx, visible;
        Date.now = () => now;
        const view = {
            get state() { return state; },
            moveVertically(range) { return range; },
            moveToLineBoundary(range) { return scenario === 'home' ? EditorSelection.cursor(0) : range; },
            lineBlockAt(pos) { return state.doc.lineAt(pos); },
            scrollDOM: {clientHeight: 20, scrollHeight: 30},
            defaultLineHeight: 10,
            plugin() {
                if (visible == null) return null;
                const tooltip = state.field(completionState).open.tooltip;
                return {manager: {tooltips: [tooltip], tooltipViews: [{dom: {
                    offsetHeight: 10 * visible + 9,
                    querySelector(selector) { assert.equal(selector, 'li'); return {offsetHeight: 10}; },
                }}]}};
            },
            dispatch(...specs) {
                assert.equal(tx, null);
                tx = state.update(...specs);
                state = tx.state;
            },
        };
        tx = null;
        if (scenario !== 'start' && scenario !== 'minimal')
            view.dispatch({effects: setActiveEffect.of([new ActiveResult(source, true, 0, {options, filter: false}, 0, 2)])});
        const output = steps.map(step => {
            now = 100 + (step.age ?? 100);
            visible = step.visible;
            tx = null;
            const [key, keyCode, flags] = step.key;
            let stop = false;
            const handled = runScopeHandlers(view, {key, keyCode, ctrlKey: flags.includes('c'), metaKey: flags.includes('m'),
                altKey: flags.includes('a'), shiftKey: flags.includes('s'), stopPropagation() { stop = true; }}, step.scope ?? 'editor');
            const effect = type => tx?.effects.some(e => e.is(type));
            const route = effect(startCompletionEffect) ? 'start' : effect(closeCompletionEffect) ? 'close'
                : effect(setSelectedEffect) ? 'move' : key === 'Enter' && tx && scenario === 'filtered' ? 'filtered'
                : tx?.annotation(pickedCompletion) ? 'pick' : tx ? 'editor' : null;
            const result = {handled, stop, route, selected: selectedCompletionIndex(state)};
            if (route === 'editor' || route === 'pick' || route === 'filtered') Object.assign(result, {
                lines: state.doc.toJSON().map(units), head: state.selection.main.head, changed: tx.docChanged,
                scroll: tx.scrollIntoView, pick: tx.annotation(pickedCompletion)?.label ?? null,
                event: tx.annotation(Transaction.userEvent) ?? null,
            });
            return {...step, ...result};
        });
        console.log(JSON.stringify({platform, scenario, doc: units(doc),
            options: options.map(({label, apply}) => [units(label), units(apply)]), steps: output}));
    }
} finally {
    Date.now = realNow;
    rmSync(scratch, {recursive: true, force: true});
}
