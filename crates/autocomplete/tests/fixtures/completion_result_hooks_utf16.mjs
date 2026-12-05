// Run from the repo root: node crates/autocomplete/tests/fixtures/completion_result_hooks_utf16.mjs <archive directory>
import assert from 'node:assert/strict';
import {appendFileSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {fileURLToPath} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'completion-result-hooks-pins-'));
try {
    const pins = pinnedModules(process.argv[2], root, {offline: true});
    const ac = '@codemirror/autocomplete', state = '@codemirror/state', view = '@codemirror/view';
    for (const [name, expected] of [[ac, '6.20.4'], [state, '6.7.6'], [view, '6.44.0']]) {
        const {version, integrity} = pins.pins.get(name);
        assert.equal(version, expected);
        console.log(`# ${name} ${version} ${integrity}`);
    }
    // Expose the stock plugin factory and field for headless dispatch and inspection.
    appendFileSync(fileURLToPath(pins.install(ac).url), '\nexport {completionPlugin, completionState};\n');
    await run(await pins.load(ac), await pins.load(state), await pins.load(view));
} finally {
    rmSync(root, {recursive: true, force: true});
}

async function run({acceptCompletion, autocompletion, closeCompletion, completionPlugin, completionState, completionStatus,
    currentCompletions, selectedCompletionIndex, setSelectedCompletion, startCompletion}, {EditorState, Text}, {ViewUpdate}) {
    const start = [[0, 'start'], [49, 'poll'], [50, 'poll']];
    const implicit = [[0, 'low'], [99, 'poll'], [100, 'poll']];
    const cases = [
        ['active', 'sync', [...start, [51, 'prefix'], [52, 'low'], [53, 'high'],
            [54, 'unselect'], [55, 'empty'], [56, 'unselect'], [57, 'empty'], [58, 'back'], [59, 'touch']]],
        ['active-retry', 'sync', [...start, [51, 'high'], [150, 'poll'], [151, 'poll']]],
        ['drop-typing', 'sync', [...start, [51, 'low'], [150, 'poll'], [151, 'poll']]],
        ['drop-other', 'sync', [...start, [51, 'prefix']]],
        ['guard-caret', 'sync', [...start, [51, 'past']]],
        ['guard-backspace', 'sync', [...implicit, [101, 'back']]],
        ['stale-update', 'deferred', [...start, [51, 'empty'], [52, 'type-start'],
            [53, 'high'], [54, 'empty-selected'], [55, 'reply'], [56, 'low'], [57, 'accept']]],
        ['stale-retry', 'deferred', [...start, [51, 'high'], [52, 'reply'], [53, 'fresh']]],
        ['drop-stale', 'deferred', [...start, [51, 'low'], [52, 'reply'], [53, 'fresh']]],
        ['stale-canceled', 'deferred', [...start, [51, 'move'], [52, 'reply']]],
        ['stale-dismissed', 'deferred', [...start, [51, 'high'], [52, 'close'],
            [53, 'type-unit'], [154, 'reply'], [155, 'fresh']]],
        ['get-match-sync', 'sync', [...start, [51, 'unselect'], [52, 'empty'], [53, 'prefix'],
            [54, 'high'], [55, 'low'], [56, 'empty']]],
        ['get-match-deferred', 'deferred', [...start, [51, 'high'], [52, 'reply'], [53, 'empty'],
            [54, 'low'], [55, 'unselect']]],
        ['get-match-retain', 'sync', [...start, [51, 'prefix'], [52, 'unselect'], [53, 'empty'], [54, 'low']]],
    ];
    const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i).toString(16)).join('.') || '-';
    const emit = (...fields) => console.log(fields.join('\t'));
    console.log('# ms action deadline status caret doc rows selection events');
    for (const [name, mode, actions] of cases) {
        emit('case', name, mode);
        const requests = [], events = [], timers = new Map();
        let now = 0, timerId = 0, calls = 0;
        const customMatch = name.startsWith('get-match');
        const options = version => [{label: String.fromCharCode(0xd810 + version),
            ...(customMatch ? {displayLabel: 'a😀'} : {})}];
        const getMatch = tag => (option, found) => {
            assert.equal(found, undefined);
            events.push(`match:${tag}:${units(option.label)}`);
            return tag % 2 === 0 ? [1, 2] : [2, 3];
        };
        const version = result => result.options[0].label.charCodeAt(0) - 0xd810;
        const validFor = tag => (text, from, to, state) => {
            events.push(`valid:${tag}:${from}:${to}:${state.selection.main.head}:${units(text)}`);
            return tag !== 0 && (text.endsWith('\udc00') || text.endsWith('\udc01'));
        };
        const result = context => ({
            from: name === 'guard-backspace' ? context.pos - 1 : 2,
            // Leave the tagged rows visible independently of matching. This pin
            // still runs its validity check on an unfiltered result.
            options: options(0), filter: false, validFor: name === 'get-match-retain' ? () => true : validFor(0),
            getMatch: customMatch ? getMatch(0) : undefined,
            map: name === 'get-match-retain' ? undefined : (current, changes) => {
                const tag = version(current);
                const ranges = [];
                changes.iterChangedRanges((a, b, c, d) => ranges.push(`${a}-${b}-${c}-${d}`), true);
                events.push(`map:${tag}:${current.from}:${current.to ?? '-'}:${changes.length}:${changes.newLength}:${ranges.join('/')}`);
                if (name.startsWith('drop-')) return null;
                // These fields are not the tracked range. The replacement validity
                // below must run instead of the one on the original result.
                return {...current, from: 0, to: 0, options: options(tag + 1), validFor: validFor(tag + 1),
                    getMatch: customMatch ? getMatch(tag + 1) : undefined};
            },
            update: name === 'get-match-retain' ? undefined : (current, from, to, context) => {
                const tag = version(current);
                events.push(`update:${tag}:${current.from}:${current.to ?? '-'}:${from}:${to}:${context.pos}:${+context.explicit}:${units(context.state.sliceDoc())}`);
                if (name.endsWith('-retry')) return null;
                if (name === 'active' && tag === 5) return current;
                return {...current, from: from + 1,
                    to: current.to === undefined ? context.pos + 1 : undefined,
                    options: options(tag + 1), validFor: validFor(tag + 1),
                    getMatch: customMatch && tag < 2 ? getMatch(tag + 1) : undefined};
            },
        });
        const source = context => {
            events.push(`call:${calls++}:${now}:${context.pos}:${+context.explicit}:${units(context.state.sliceDoc())}`);
            if (mode === 'sync') return result(context);
            return new Promise(resolve => requests.push({context, resolve}));
        };
        const view = {
            state: EditorState.create({doc: Text.of(['a😀', '\udc00z']), selection: {anchor: 5},
                extensions: [EditorState.lineSeparator.of('\ud800|'), autocompletion({override: [source], interactionDelay: 0})]}),
            dispatch(spec) {
                const tr = this.state.update(spec);
                const update = ViewUpdate.create(this, tr.state, [tr]);
                this.state = tr.state;
                plugin.update(update);
            },
        };
        const plugin = completionPlugin.create(view);
        const {setTimeout, clearTimeout} = globalThis;
        const realNow = Date.now;
        Date.now = () => now;
        globalThis.setTimeout = (run, delay) => {
            timers.set(++timerId, {due: now + delay, run});
            return timerId;
        };
        globalThis.clearTimeout = id => timers.delete(id);
        const next = () => [...timers].sort((a, b) => a[1].due - b[1].due)[0];
        try {
            for (const [at, action] of actions) {
                for (let timer; (timer = next()) && timer[1].due <= at;) {
                    const [id, {due, run}] = timer;
                    timers.delete(id);
                    now = due;
                    run();
                    await Promise.resolve();
                }
                now = at;
                const pos = view.state.selection.main.head;
                const typing = 'input.type.compose';
                if (['low', 'high', 'past', 'type-unit'].includes(action)) {
                    view.dispatch({changes: {from: pos, insert: ['low', 'type-unit'].includes(action) ? '\udc01' : '\ud802'},
                        selection: {anchor: pos + (action === 'past' ? 2 : 1)},
                        userEvent: action === 'type-unit' ? 'input.type' : typing});
                } else if (action === 'back') {
                    view.dispatch({changes: {from: pos - 1, to: pos}, selection: {anchor: pos - 1},
                        userEvent: 'delete.backward'});
                } else if (action === 'prefix' || action === 'type-start' || action === 'touch') {
                    view.dispatch({changes: {from: action === 'touch' ? pos : action === 'type-start' ? 2 : 0, insert: '\ud801'},
                        userEvent: action === 'type-start' ? typing : undefined});
                } else if (action === 'empty' || action === 'empty-selected') {
                    view.dispatch({selection: action === 'empty-selected' ? {anchor: pos} : undefined,
                        userEvent: typing});
                } else if (action === 'move') {
                    view.dispatch({selection: {anchor: 2}});
                } else if (action === 'unselect') {
                    view.dispatch({effects: setSelectedCompletion(-1)});
                } else if (action === 'start') {
                    assert.ok(startCompletion(view));
                } else if (action === 'close') {
                    assert.ok(closeCompletion(view));
                } else if (action === 'accept') {
                    assert.ok(acceptCompletion(view));
                } else if (action === 'reply' || action === 'fresh') {
                    const id = action === 'reply' ? 0 : 1;
                    const {context, resolve} = requests[id];
                    events.push(`reply:${id}:${+context.aborted}`);
                    resolve(result(context));
                    await Promise.resolve();
                } else {
                    assert.equal(action, 'poll');
                }
                const field = view.state.field(completionState);
                const rows = currentCompletions(view.state).map((item, i) => {
                    const row = field.open.options[i];
                    const {from, to} = field.active.find(a => a.source === row.source);
                    return `${from}:${to}:${units(item.label)}${customMatch ? ':' + (row.match.join('.') || '-') : ''}`;
                });
                emit(at, action, next()?.[1].due ?? '-', completionStatus(view.state) ?? 'inactive',
                    view.state.selection.main.head, units(view.state.sliceDoc()), rows.join(',') || '-',
                    selectedCompletionIndex(view.state) ?? '-', events.splice(0).join(',') || '-');
            }
        } finally {
            Date.now = realNow;
            Object.assign(globalThis, {setTimeout, clearTimeout});
        }
    }
}
