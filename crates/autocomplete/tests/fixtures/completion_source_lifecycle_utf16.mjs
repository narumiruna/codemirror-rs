// Run: node completion_source_lifecycle_utf16.mjs <archive directory> <pin manifest>
// Use the real autocomplete plugin, state field, and commands. Only dispatch
// and the clock are driven here; no DOM or asynchronous sources are needed.
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {createHash} from 'node:crypto';
import {appendFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pathToFileURL} from 'node:url';

const [archives, manifestPath] = process.argv.slice(2);
const manifest = JSON.parse(readFileSync(manifestPath));
const pins = new Map([...manifest.packages, ...manifest.referenceDependencies, ...manifest.runtimeDependencies]
    .map(pin => [pin.name, pin]));
const root = mkdtempSync(join(tmpdir(), 'completion-lifecycle-pins-'));
const installed = new Map();
function install(name) {
    if (installed.has(name)) return installed.get(name);
    const pin = pins.get(name);
    assert.ok(pin, `missing pin: ${name}`);
    const archive = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${pin.version}.tgz`);
    assert.equal('sha512-' + createHash('sha512').update(readFileSync(archive)).digest('base64'), pin.integrity, name);
    const dir = join(root, 'node_modules', name);
    mkdirSync(dir, {recursive: true});
    execFileSync('tar', ['-xf', archive, '--strip-components=1', '-C', dir]);
    const pkg = JSON.parse(readFileSync(join(dir, 'package.json')));
    assert.equal(pkg.name, name);
    assert.equal(pkg.version, pin.version);
    installed.set(name, dir);
    for (const dep of Object.keys(pkg.dependencies ?? {})) install(dep);
    return dir;
}

try {
    const autocomplete = '@codemirror/autocomplete', state = '@codemirror/state', view = '@codemirror/view';
    for (const [name, version] of [[autocomplete, '6.20.4'], [state, '6.7.6'], [view, '6.44.0']]) {
        assert.equal(pins.get(name).version, version);
        console.log(`# ${name} ${version} ${pins.get(name).integrity}`);
    }
    const entry = join(install(autocomplete), 'dist/index.js');
    // Expose the plugin factory and field only; do not inject completion results.
    appendFileSync(entry, '\nexport {completionPlugin, completionState};\n');
    await run(await import(pathToFileURL(entry)),
        await import(pathToFileURL(join(install(state), 'dist/index.js'))),
        await import(pathToFileURL(join(install(view), 'dist/index.js'))));
} finally {
    rmSync(root, {recursive: true, force: true});
}

async function run({autocompletion, completionPlugin, completionState, completionStatus,
    currentCompletions, startCompletion, closeCompletion, acceptCompletion},
    {Compartment, EditorState, Text}, {ViewUpdate}) {
    const cases = [
        ['typing', 'ab', false, true, [
            [0, 'type', 'f'], [50, 'type', 'o'], [166, 'poll'], [167, 'poll'],
            [168, 'type', 'o'], [284, 'poll'], [285, 'poll'], [286, 'type', 'x'], [403, 'poll'],
            [410, 'start'], [419, 'close'], [460, 'poll'], [470, 'type', 'y'], [519, 'poll'], [520, 'poll'],
        ]],
        ['handoff', 'a', false, true, [
            [0, 'type', 'f'], [31, 'sources', 'a'], [100, 'poll'], [101, 'sources', 'ab'],
            [200, 'poll'], [201, 'poll'], [203, 'sources', 'cb'], [302, 'poll'], [303, 'poll'],
            [310, 'sources', 'b'], [311, 'start'], [320, 'move', '2'], [361, 'poll'],
            [362, 'type', 'q'], [412, 'poll'], [413, 'sources', '-'], [414, 'type', 'r'], [600, 'poll'],
        ]],
        ['pending-replace', 'ab', false, true, [
            [0, 'start'], [25, 'sources', 'ac'], [50, 'poll'], [74, 'poll'], [75, 'poll'],
        ]],
        ['explicit-refresh', 'a', false, true, [
            [0, 'start'], [49, 'poll'], [50, 'poll'], [51, 'type', 'x'], [150, 'poll'], [151, 'poll'],
        ]],
        ['pick', 'a', false, false, [[0, 'type', 'f'], [100, 'poll'], [110, 'start'], [160, 'poll'], [161, 'accept']]],
        ['readOnly', 'a', true, true, [[0, 'start'], [50, 'poll'], [51, 'accept'], [52, 'close']]],
        ['filtered', 'a', false, true, [
            [0, 'type', 'f'], [40, 'event'], [99, 'poll'], [100, 'poll'], [101, 'event'],
        ]],
        ['backward', 'a', false, true, [
            [0, 'type', 'f'], [100, 'poll'], [101, 'back', '5'], [102, 'back', '2'], [202, 'poll'],
        ]],
        ['external-edit', 'a', false, true, [
            [0, 'start'], [50, 'poll'], [51, 'patch', '0'], [52, 'patch', '3'], [152, 'poll'],
        ]],
    ];
    const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i).toString(16)).join('.');
    const emit = (...args) => console.log(args.join('\t'));
    const base = '\ude00\ud800|\udc00';
    for (const [name, initial, readOnly, activateOnTyping, actions] of cases) {
        const typingDelay = name === 'typing' ? 117 : 100;
        emit('case', name, initial, Number(readOnly), Number(activateOnTyping), typingDelay);
        const calls = [], validity = [];
        const sources = Object.fromEntries([...'abc'].map(id => [id, cx => {
            const {state, pos, explicit} = cx;
            calls.push([id, now, pos, Number(explicit), units(state.sliceDoc())].join(':'));
            if (id === 'b' && pos > 7) return null;
            const from = id === 'a' ? 2 : id === 'b' ? pos - 1 : 1;
            const label = id === 'a' ? base + 'foo' : id;
            const result = {from, options: [{label, ...(id === 'a' ? {apply: 'I\ud801'} : {})}]};
            if (id !== 'a') {
                result.filter = false;
                if (id === 'b') result.to = pos + 1;
            } else {
                result.validFor = (text, from, to, state) => {
                    validity.push([from, to, state.selection.main.head, units(text)].join(':'));
                    return text.startsWith(base) && /^(f(o(o)?)?)?$/.test(text.slice(base.length));
                };
            }
            return result;
        }]));
        const compartment = new Compartment();
        const registrations = ids => EditorState.languageData.of(() =>
            [...ids].filter(id => id !== '-').map(id => ({autocomplete: sources[id]})));
        const view = {
            state: EditorState.create({doc: Text.of(['x\ud83d\ude00', '\udc00z']), selection: {anchor: 5},
                extensions: [autocompletion({activateOnTyping, activateOnTypingDelay: typingDelay,
                    interactionDelay: 0, filterStrict: true,
                    compareCompletions: () => 0}), compartment.of(registrations(initial)),
                    EditorState.lineSeparator.of('\ud800|'), EditorState.readOnly.of(readOnly),
                    ...(name === 'filtered' ? [EditorState.changeFilter.of(() => false)] : [])]}),
            dispatch(spec) {
                const tr = this.state.update(spec);
                const update = ViewUpdate.create(this, tr.state, [tr]);
                this.state = tr.state;
                plugin.update(update);
            },
        };
        let now = 0, timer, id = 0;
        const plugin = completionPlugin.create(view);
        const {setTimeout, clearTimeout} = globalThis;
        globalThis.setTimeout = (run, delay) => {
            assert.equal(timer, undefined);
            assert.ok(delay === 50 || delay === 100 || delay === typingDelay);
            timer = {id: ++id, due: now + delay, run};
            return id;
        };
        globalThis.clearTimeout = id => { if (timer?.id === id) timer = undefined; };
        try {
            for (const [at, action, argument = '-'] of actions) {
                while (timer && timer.due <= at) {
                    const next = timer;
                    timer = undefined;
                    now = next.due;
                    next.run();
                    await Promise.resolve();
                }
                now = at;
                const pos = view.state.selection.main.head;
                let handled = '-';
                if (action === 'type') {
                    view.dispatch({changes: {from: pos, insert: argument}, selection: {anchor: pos + 1},
                        userEvent: 'input.type.compose'});
                } else if (action === 'event') {
                    view.dispatch({userEvent: 'input.type'});
                } else if (action === 'move') {
                    view.dispatch({selection: {anchor: Number(argument)}});
                } else if (action === 'back') {
                    view.dispatch({changes: {from: Number(argument), to: pos}, selection: {anchor: Number(argument)},
                        userEvent: 'delete.backward'});
                } else if (action === 'patch') {
                    view.dispatch({changes: {from: Number(argument), insert: '!'}});
                } else if (action === 'sources') {
                    view.dispatch({effects: compartment.reconfigure(registrations(argument))});
                } else if (action === 'start') {
                    handled = Number(startCompletion(view));
                } else if (action === 'close') {
                    handled = Number(closeCompletion(view));
                } else if (action === 'accept') {
                    handled = Number(acceptCompletion(view));
                }
                const field = view.state.field(completionState);
                const rows = currentCompletions(view.state).map((item, i) => {
                    const row = field.open.options[i];
                    const {from, to} = field.active.find(a => a.source === row.source);
                    return [from, to, units(item.label), row.match.join('.') || '-'].join(':');
                });
                emit(at, action, argument, handled, timer?.due ?? '-', completionStatus(view.state) ?? 'inactive',
                    view.state.selection.main.head, units(view.state.sliceDoc()), rows.join(',') || '-',
                    calls.splice(0).join(',') || '-', validity.splice(0).join(',') || '-');
            }
        } finally {
            Object.assign(globalThis, {setTimeout, clearTimeout});
        }
    }
}
