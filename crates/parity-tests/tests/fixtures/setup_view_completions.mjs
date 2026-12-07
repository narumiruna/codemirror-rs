// node setup_view_completions.mjs <local npm archives>
import assert from 'node:assert/strict';
import {appendFileSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {fileURLToPath} from 'node:url';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'setup-view-completions-'));
const real = [Date.now, globalThis.setTimeout, globalThis.clearTimeout];
Object.defineProperty(globalThis, 'navigator', {value: {platform: 'Linux', userAgent: '', vendor: ''}});
try {
    const {load, install} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const ac = '@codemirror/autocomplete';
    appendFileSync(fileURLToPath(install(ac).url), '\nexport {completionPlugin, completionState, commitCharacters, startCompletionEffect, closeCompletionEffect};\n');
    const {basicSetup, minimalSetup} = await load('codemirror');
    const {Compartment, EditorState, Prec, Transaction} = await load('@codemirror/state');
    const {ViewUpdate, runScopeHandlers} = await load('@codemirror/view');
    const {autocompletion, completionPlugin, completionState, commitCharacters, startCompletionEffect, closeCompletionEffect, completionStatus, currentCompletions,
        selectedCompletionIndex, pickedCompletion} = await load(ac);
    for (const scenario of ['explicit', 'standalone', 'keys-off', 'basic-keys-off', 'instant', 'blur', 'blur-off', 'blur-filter', 'typing', 'filtered', 'detached', 'minimal', 'no-source']) {
        let now = 0, next = 0, calls = [], picks = [], timers = new Map(), plugin;
        Date.now = () => now;
        globalThis.setTimeout = (fn, ms) => (timers.set(++next, [now + ms, fn]), next);
        globalThis.clearTimeout = id => timers.delete(id);
        const setup = new Compartment();
        const installed = ['standalone', 'keys-off'].includes(scenario) ? autocompletion() : scenario === 'minimal' ? minimalSetup : basicSetup;
        const source = ctx => {
            calls.push([ctx.pos, ctx.explicit]);
            return {from: ctx.pos - 1, filter: false, options: [{label: 'alpha'}, {label: 'alpine'}], commitCharacters: ['.']};
        };
        const extensions = [setup.of(installed)];
        if (scenario.endsWith('keys-off')) extensions.push(autocompletion({defaultKeymap: true}), autocompletion({defaultKeymap: false}));
        if (scenario === 'blur-off') extensions.push(autocompletion({closeOnBlur: false}), autocompletion({closeOnBlur: true}));
        if (scenario === 'instant') extensions.push(autocompletion({interactionDelay: 0}));
        if (scenario !== 'no-source') extensions.push(EditorState.languageData.of(() => [{autocomplete: source}]));
        if (scenario === 'filtered') extensions.push(Prec.highest(EditorState.transactionFilter.of(tr =>
            tr.effects.some(e => e.is(startCompletionEffect)) ? [] : tr)));
        if (scenario === 'blur-filter') extensions.push(EditorState.transactionFilter.of(tr =>
            tr.effects.some(e => e.is(closeCompletionEffect)) ? [] : tr));
        const popup = {};
        const view = {
            state: EditorState.create({doc: 'a', selection: {anchor: 1}, extensions}),
            moveVertically(range) { return range; },
            moveToLineBoundary(range) { return range; },
            plugin() {
                if (!scenario.startsWith('blur')) return null;
                return {manager: {tooltips: [this.state.field(completionState).tooltip],
                    tooltipViews: [{dom: {contains: node => node === popup}}]}};
            },
            dispatch(...specs) {
                const tr = this.state.update(...specs), update = ViewUpdate.create(this, tr.state, [tr]);
                this.state = tr.state;
                if (tr.annotation(pickedCompletion)) picks.push([tr.annotation(Transaction.userEvent), tr.annotation(pickedCompletion).label]);
                plugin?.update(update);
            },
        };
        if (scenario !== 'minimal') plugin = completionPlugin.create(view);
        const snap = (event, handled = null) => console.log(JSON.stringify({scenario, event, now, handled,
            status: completionStatus(view.state), labels: currentCompletions(view.state).map(o => o.label),
            selected: selectedCompletionIndex(view.state), doc: view.state.doc.toString(), head: view.state.selection.main.head,
            calls: [...calls], picks: [...picks]}));
        const key = (name, keyCode, ctrlKey = false) => runScopeHandlers(view, {key: name, keyCode, ctrlKey, stopPropagation() {}}, 'editor');
        const fire = async () => {
            for (;;) {
                const due = [...timers].find(([, [at]]) => at <= now);
                if (!due) break;
                timers.delete(due[0]); due[1][1]();
                await Promise.resolve(); await Promise.resolve();
            }
        };
        snap('created');
        if (scenario === 'typing') {
            view.dispatch(view.state.replaceSelection('x'), {userEvent: 'input.type'});
            snap('type');
        } else snap('start', key(' ', 32, true));
        now = scenario === 'typing' ? 100 : 50;
        await fire(); snap('wake');
        if (scenario === 'detached') {
            plugin = null;
            view.dispatch({effects: setup.reconfigure(minimalSetup)});
            snap('remove');
        }
        if (scenario.startsWith('blur')) {
            const blur = target => completionPlugin.domEventHandlers.blur.call(plugin, {relatedTarget: target});
            blur(popup); snap('blur-popup');
            now += 10; await fire(); snap('wake');
            blur(null); snap('blur-away');
            now += 9; await fire(); snap('wake');
            now++; await fire(); snap('wake');
        } else if (currentCompletions(view.state).length) {
            if (scenario !== 'instant') now += 75;
            snap('next', key('ArrowDown', 40));
            assert.equal(commitCharacters.inner.domEventHandlers.keydown({key: '.'}, view), false);
            snap('commit');
            view.dispatch(view.state.replaceSelection('.'), {userEvent: 'input.type'});
            snap('insert');
        }
    }
} finally {
    [Date.now, globalThis.setTimeout, globalThis.clearTimeout] = real;
    rmSync(scratch, {recursive: true, force: true});
}
