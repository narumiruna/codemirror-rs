// node crates/autocomplete/tests/fixtures/completion_activation_utf16.mjs <local-archive-root>
// Use the pinned completion plugin and real picks with a virtual timer and no DOM.
import assert from 'node:assert/strict';
import {appendFileSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3);
const scratch = mkdtempSync(join(tmpdir(), 'completion-activation.'));
try {
    const {install, load, pins} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const name = '@codemirror/autocomplete';
    const pin = pins.get(name);
    assert.equal(pin.version, '6.20.4');
    appendFileSync(install(name).url, '\nexport {completionPlugin};\n');
    const {autocompletion, completionPlugin, completionStatus, currentCompletions,
        pickedCompletion, startCompletion, acceptCompletion} = await load(name);
    const {Compartment, EditorState, Text, Transaction} = await load('@codemirror/state');
    const {ViewUpdate} = await load('@codemirror/view');
    const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
    const initial = Text.of(['x😀', '\udc00tail']);
    const picked = {label: 'pick\ud800', apply: 'x\udc00', detail: '\udfff', commitCharacters: ['\ud800']};
    const next = {label: 'next\udc00'};
    console.log(JSON.stringify({package: `${name}@${pin.version}`, integrity: pin.integrity,
        lines: initial.toJSON().map(units), pos: 2, label: units(picked.label),
        detail: units(picked.detail), insert: units(picked.apply), next: units(next.label)}));
    for (const scenario of ['allow', 'deny', 'stripped annotation', 'stripped edit',
        'reconfigure on pick', 'pick subtype', 'other event']) {
        const calls = [], slot = new Compartment();
        const accepts = item => item.label === picked.label && item.detail === picked.detail;
        const configuration = activateOnCompletion => autocompletion({
            activateOnTyping: false, activateOnTypingDelay: 113, activateOnCompletion,
            compareCompletions: () => 0, interactionDelay: 0,
        });
        const policy = configuration(scenario === 'deny' || scenario === 'reconfigure on pick' ? () => false : accepts);
        let now = 0, timer, id = 0, last;
        const source = cx => {
            calls.push({at: now, pos: cx.pos, explicit: cx.explicit, doc: units(cx.state.sliceDoc())});
            return {from: cx.pos, filter: false, options: [calls.length === 1 ? picked : next]};
        };
        const state = EditorState.create({doc: initial, selection: {anchor: 2}, extensions: [
            slot.of(policy), EditorState.languageData.of(() => [{autocomplete: source}]),
            EditorState.transactionFilter.of(tr => {
                if (!tr.isUserEvent('input.complete')) return tr;
                switch (scenario) {
                case 'stripped annotation':
                    return {changes: tr.changes, selection: tr.selection, userEvent: 'input.complete'};
                case 'reconfigure on pick':
                    return [tr, {effects: slot.reconfigure(configuration(accepts))}];
                case 'pick subtype': case 'other event':
                    return {changes: tr.changes, selection: tr.selection,
                        annotations: [pickedCompletion.of(tr.annotation(pickedCompletion)),
                            Transaction.userEvent.of(scenario === 'pick subtype' ? 'input.complete.followup' : 'input.paste')]};
                default: return tr;
                }
            }),
            ...(scenario === 'stripped edit' ? [EditorState.changeFilter.of(() => false)] : []),
        ]});
        const view = {state, dispatch(spec) {
            const tr = spec instanceof Transaction ? spec : this.state.update(spec);
            const update = ViewUpdate.create(this, tr.state, [tr]);
            this.state = tr.state;
            last = tr;
            plugin.update(update);
        }};
        const plugin = completionPlugin.create(view);
        const {setTimeout, clearTimeout} = globalThis;
        const realNow = Date.now;
        Date.now = () => now;
        globalThis.setTimeout = (run, delay) => {
            assert.equal(timer, undefined);
            timer = {id: ++id, due: now + delay, run};
            return id;
        };
        globalThis.clearTimeout = key => { if (timer?.id === key) timer = undefined; };
        const read = () => ({status: completionStatus(view.state), due: timer?.due ?? null,
            rows: currentCompletions(view.state).map(item => units(item.label))});
        const tick = async at => {
            while (timer && timer.due <= at) {
                const scheduled = timer;
                timer = undefined;
                now = scheduled.due;
                scheduled.run();
                await Promise.resolve();
            }
            now = at;
        };
        try {
            assert(startCompletion(view));
            await tick(50);
            assert.equal(completionStatus(view.state), 'active');
            await tick(61);
            assert(acceptCompletion(view));
            const accepted = last.annotation(pickedCompletion);
            const after = {changed: last.docChanged, event: last.annotation(Transaction.userEvent),
                picked: accepted ? units(accepted.label) : null,
                pos: view.state.selection.main.head, doc: units(view.state.sliceDoc()), ...read()};
            await tick(173);
            const beforeDeadline = read();
            await tick(174);
            console.log(JSON.stringify({scenario, after, beforeDeadline, final: read(), calls}));
        } finally {
            Date.now = realNow;
            globalThis.setTimeout = setTimeout;
            globalThis.clearTimeout = clearTimeout;
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
