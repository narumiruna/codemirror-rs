// node crates/autocomplete/tests/fixtures/composition_completion_utf16.mjs <local-archive-root>
// Drive the stock plugin's composition callbacks directly. No DOM or IME is involved.
import assert from 'node:assert/strict';
import {appendFileSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'completion-composition-'));
try {
    const {install, load, installed, pins} = pinnedModules(process.argv[2], scratch, {offline: true});
    const name = '@codemirror/autocomplete';
    assert.equal(pins.get(name).version, '6.20.4');
    appendFileSync(install(name).url, '\nexport {completionPlugin};\n');
    for (const name of installed.keys()) {
        const {version, integrity} = pins.get(name);
        console.log(`# ${name} ${version} ${integrity}`);
    }
    await capture(await load(name), await load('@codemirror/state'), await load('@codemirror/view'));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}

async function capture({autocompletion, completionPlugin, completionStatus, currentCompletions,
    startCompletion, closeCompletion}, {EditorState}, {ViewUpdate}) {
    const base = '0:start 0:type 1:move';
    const running = `${base} 3:explicit 53:tick 60:end 79:tick 80:tick`;
    const atLimit = (end, changes) => `${base} 3:explicit 53:tick ${end}:end ` +
        `${Array(changes).fill(`${end + 1}:type`).join(' ')} ` +
        `${end + 19}:tick ${end + 20}:tick ${end + 21}:reply0 ` +
        `${end + 69}:tick ${end + 70}:tick ${end + 71}:reply1`;
    const cases = [
        ['move-cancels-typing', 1, 0, '0:start 0:type 10:tick 12:move 13:end 32:tick 33:tick 82:tick 83:tick 84:reply0 84:reply1'],
        ['activation-off', 0, 0, `${base} 2:end 21:tick 22:tick 71:tick 72:tick 73:reply0`],
        ['typing-only', 1, 0, '0:start 0:type 1:end 10:tick 11:reply0 80:tick'],
        ['typing-after-move', 1, 0, `${base} 2:type 3:end 12:tick 13:reply0 80:tick`],
        ['move-only', 0, 0, '0:start 1:move 2:end 80:tick'],
        ['inert-typing', 0, 0, '0:start 0:inert 1:move 2:end 80:tick'],
        ['restart-tracking', 0, 0, `${base} 2:start 3:end 80:tick`],
        ['busy-result', 0, 0, `${running} 81:reply0 82:reply1`],
        ['busy-miss', 0, 0, `${running} 81:miss0 131:tick 132:type 181:tick 182:tick 183:reply1`],
        ['repeated-explicit-busy-result', 0, 0, '0:explicit 50:tick 51:explicit 52:reply0 53:reply1'],
        ['repeated-explicit-busy-miss', 0, 0, '0:explicit 50:tick 51:explicit 52:miss0 102:tick 103:type 152:tick 153:tick 154:reply1'],
        ['busy-abort-on-edit', 0, 1, `${running} 81:type 82:reply0 130:tick 131:tick 132:reply1`],
        ['busy-update-count-equals-limit', 0, 0, atLimit(1034, 49)],
        ['busy-age-equals-limit', 0, 0, atLimit(1033, 50)],
        ['busy-over-both-limits', 0, 0, atLimit(1034, 50)],
        ['type-over-both-limits', 0, 0, '0:explicit 50:tick ' +
            Array(50).fill('1000:type').join(' ') + ' 1051:type 1052:reply0 1060:tick 1061:tick 1062:reply1'],
        ['dismiss-before-restart', 0, 0, `${base} 2:end 3:explicit 4:close 22:tick 72:tick 73:reply0`],
        ['overlap', 0, 0, `${base} 2:end 3:start 4:type 5:move 6:end 22:tick 26:tick 72:tick 76:tick 77:reply0`],
        ['query-first-on-tie', 0, 0, `${base} 3:explicit 33:end 53:tick 54:reply0 55:reply1`],
        ['restart-first-on-tie', 1, 0, `${base} 2:end 12:type 22:tick 71:tick 72:tick 73:reply0`],
    ];
    const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i).toString(16)).join('.');
    console.log('# ms action deadline status caret document calls (ms:pos:explicit:document) aborts rows');
    for (const [name, activateOnTyping, onDocChange, steps] of cases) {
        console.log(['case', name, activateOnTyping, onDocChange].join('\t'));
        const timers = new Map(), calls = [], replies = [];
        let now = 0, id = 0, aborts = 0;
        const view = {
            state: EditorState.create({doc: 'x\ud83d\ude00\udc00z', selection: {anchor: 4},
                extensions: autocompletion({activateOnTyping: !!activateOnTyping, activateOnTypingDelay: 10,
                    override: [context => {
                        calls.push(`${now}:${context.pos}:${+context.explicit}:${units(context.state.sliceDoc())}`);
                        context.addEventListener('abort', () => aborts++, {onDocChange: !!onDocChange});
                        return new Promise(resolve => replies.push(resolve));
                    }]})}),
            dispatch(spec) {
                const tr = this.state.update(spec);
                const update = ViewUpdate.create(this, tr.state, [tr]);
                this.state = tr.state;
                plugin.update(update);
            },
        };
        // Populate the stock field's idle sources, as the Rust driver does on construction.
        view.state = view.state.update({}).state;
        const plugin = completionPlugin.create(view);
        const {setTimeout, clearTimeout} = globalThis, realNow = Date.now;
        Date.now = () => now;
        globalThis.setTimeout = (run, delay) => {
            timers.set(++id, {run, due: now + delay});
            return id;
        };
        globalThis.clearTimeout = key => timers.delete(key);
        const next = () => [...timers].sort((a, b) => a[1].due - b[1].due)[0];
        try {
            for (const step of steps.split(' ')) {
                const [ms, action] = step.split(':'), at = Number(ms);
                for (let entry; (entry = next()) && entry[1].due <= at;) {
                    const [key, {due, run}] = entry;
                    timers.delete(key);
                    now = due;
                    run();
                    await Promise.resolve();
                }
                now = at;
                const pos = view.state.selection.main.head;
                if (action === 'start' || action === 'end') {
                    completionPlugin.domEventHandlers[`composition${action}`].call(plugin);
                } else if (action === 'type') {
                    view.dispatch({changes: {from: pos, insert: '\ud801'}, selection: {anchor: pos + 1},
                        userEvent: 'input.type.compose'});
                } else if (action === 'inert') {
                    view.dispatch({userEvent: 'input.type.compose'});
                } else if (action === 'move') {
                    view.dispatch({selection: {anchor: 2}});
                } else if (action === 'explicit') {
                    assert(startCompletion(view));
                } else if (action === 'close') {
                    assert(closeCompletion(view));
                } else if (action !== 'tick') {
                    const [, kind, index] = /^(reply|miss)(\d+)$/.exec(action);
                    replies[index](kind === 'miss' ? null : {
                        from: 1, filter: false, options: [{label: `\udc01${index}`}],
                    });
                    await Promise.resolve();
                }
                console.log([at, action, next()?.[1].due ?? '-', completionStatus(view.state) ?? 'inactive',
                    view.state.selection.main.head, units(view.state.sliceDoc()), calls.join(',') || '-',
                    aborts, currentCompletions(view.state).map(item => units(item.label)).join(',') || '-'].join('\t'));
            }
        } finally {
            Date.now = realNow;
            Object.assign(globalThis, {setTimeout, clearTimeout});
        }
    }
}
