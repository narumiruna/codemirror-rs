// node crates/parity-tests/tests/fixtures/completion_keyboard_utf16.mjs <local pinned archives>
import assert from 'node:assert/strict';
import {appendFileSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {fileURLToPath} from 'node:url';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'completion-keyboard-pins-'));
const emit = row => console.log(JSON.stringify(row));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
try {
    const ac = '@codemirror/autocomplete';
    const pins = pinnedModules(process.argv[2], scratch, {offline: true});
    const pin = pins.pins.get(ac);
    assert.equal(pin.version, '6.20.4');
    appendFileSync(fileURLToPath(pins.install(ac).url), '\nexport {completionPlugin, completionState};\n');
    emit({package: `${ac}@${pin.version}`, integrity: pin.integrity});
    await capture(await pins.load(ac), await pins.load('@codemirror/state'), await pins.load('@codemirror/view'));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}

async function capture({autocompletion, completionPlugin, completionState, startCompletion, closeCompletion,
    acceptCompletion, moveCompletionSelection, currentCompletions, selectedCompletionIndex}, {EditorState, Text}, {ViewUpdate}) {
    const steps = [[0, 'start'], [50, 'poll'], [51, 'reply']];
    const cases = [
        {name: 'reuse', actions: [...steps, [52, 'accept'], [64, 'type'], [125, 'next'],
            [126, 'next'], [126, 'next'], [126, 'pageBack'], [127, 'accept']]},
        {name: 'disabled', refresh: true, actions: [...steps, [60, 'type'], [62, 'next'],
            [75, 'poll'], [76, 'reply'], [125, 'accept'], [126, 'accept']]},
        {name: 'reopen', actions: [...steps, [126, 'close'], [127, 'start'], [177, 'poll'],
            [180, 'reply'], [254, 'next'], [255, 'next'], [255, 'accept']]},
        {name: 'read-only', readOnly: true, delay: 3, actions: [...steps, [53, 'next'], [54, 'next'], [54, 'accept']]},
    ];
    for (const {name, refresh = false, readOnly = false, delay, actions} of cases) {
        emit({case: name, refresh, readOnly, delay: delay ?? 75});
        const queries = [], timers = new Map();
        let now = 0, timerId = 0;
        const source = context => new Promise(resolve => queries.push({context, resolve}));
        const options = ['a\ud800', 'b\udc00', 'c😀'].map(label => ({label, apply: label}));
        const view = {
            state: EditorState.create({doc: Text.of(['x😀', '\udc00z']), selection: {anchor: 2},
                extensions: [EditorState.readOnly.of(readOnly), autocompletion({override: [source], activateOnTypingDelay: 15,
                    ...(delay === undefined ? {} : {interactionDelay: delay})})]}),
            plugin() { return null; },
            dispatch(spec) {
                const tr = this.state.update(spec);
                const update = ViewUpdate.create(this, tr.state, [tr]);
                this.state = tr.state;
                plugin.update(update);
            },
        };
        const plugin = completionPlugin.create(view);
        const {setTimeout, clearTimeout} = globalThis, dateNow = Date.now;
        Date.now = () => now;
        globalThis.setTimeout = (run, delay) => {
            timers.set(++timerId, {due: now + delay, run});
            return timerId;
        };
        globalThis.clearTimeout = id => timers.delete(id);
        try {
            for (const [at, action] of actions) {
                for (;;) {
                    const next = [...timers].sort((a, b) => a[1].due - b[1].due)[0];
                    if (!next || next[1].due > at) break;
                    const [id, {due, run}] = next;
                    timers.delete(id);
                    now = due;
                    run();
                    await Promise.resolve();
                }
                now = at;
                let did = null;
                if (action === 'start') did = startCompletion(view);
                else if (action === 'close') did = closeCompletion(view);
                else if (action === 'next') did = moveCompletionSelection(true)(view);
                else if (action === 'pageBack') did = moveCompletionSelection(false, 'page')(view);
                else if (action === 'accept') did = acceptCompletion(view);
                else if (action === 'type') {
                    const pos = view.state.selection.main.head;
                    view.dispatch({changes: {from: pos, insert: '\ud801'}, selection: {anchor: pos + 1}, userEvent: 'input.type'});
                } else if (action === 'reply') {
                    const query = queries.find(q => !q.done);
                    assert.ok(query);
                    query.done = true;
                    query.resolve({from: 1, options, filter: false, validFor: () => !refresh});
                    await Promise.resolve();
                } else assert.equal(action, 'poll');
                const open = view.state.field(completionState).open;
                emit({at, action, did, timestamp: open?.timestamp ?? null, mode: !open ? 'closed' : open.disabled ? 'disabled' : 'open',
                    selection: selectedCompletionIndex(view.state) ?? null, head: view.state.selection.main.head,
                    doc: units(view.state.sliceDoc()), rows: currentCompletions(view.state).map(row => units(row.label))});
            }
        } finally {
            Date.now = dateNow;
            Object.assign(globalThis, {setTimeout, clearTimeout});
        }
    }
}
