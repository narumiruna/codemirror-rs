// node utf16_view_keymap.mjs <local archive directory> > utf16_view_keymap.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'usage: node utf16_view_keymap.mjs <local archive directory>');
const scratch = mkdtempSync(join(tmpdir(), 'utf16-view-keymap.'));
try {
    Object.defineProperty(globalThis, 'navigator', {
        value: {platform: 'Linux x86_64', userAgent: '', vendor: ''},
    });
    const archives = resolve(process.argv[2]);
    const {load, pins} = pinnedModules(archives, scratch);
    // Require the complete local dependency set before calling the pin verifier.
    for (const name of ['@codemirror/view', '@codemirror/state', '@marijn/find-cluster-break',
        'crelt', 'style-mod', 'w3c-keyname']) {
        const archive = join(archives, name.replace('/', '__'),
            `${name.split('/').at(-1)}-${pins.get(name).version}.tgz`);
        assert.ok(existsSync(archive), `missing local archive: ${archive}`);
    }
    const {Compartment, EditorState, Prec} = await load('@codemirror/state');
    const {keymap, runScopeHandlers} = await load('@codemirror/view');
    const commands = [];
    const bind = (key, id, options) => ({
        key,
        run() {
            commands.push(id);
            return id !== 'decline';
        },
        ...options,
    });
    const slot = new Compartment();
    const keys = phase => {
        const home = [bind('Home', 'decline'), bind('Home', phase)];
        return phase === 'gone' ? Prec.low(keymap.of(home)) : Prec.high(keymap.of([
            ...home,
            bind('Ctrl-k f', phase, {scope: 'editor popup', stopPropagation: true}),
            bind('Ctrl-k x f', 'deep'),
        ]));
    };
    const view = {state: EditorState.create({
        doc: '\ud800a😀',
        extensions: [keymap.of([
            bind('Home', 'fixed'),
            bind('f', 'editor'),
            bind('f', 'panel', {scope: 'panel'}),
            bind('Escape', 'alias', {stopPropagation: true}),
            bind('Ctrl-Shift-1', 'decline', {preventDefault: true, stopPropagation: true}),
            bind('Ctrl-!', 'shifted'),
            bind('Ctrl-Shift-2', 'decline', {preventDefault: true, stopPropagation: true}),
        ]), slot.of(keys('old'))],
    })};
    let now = 0, scheduled = [];
    globalThis.setTimeout = (run, delay) => scheduled.push([now + delay, run]);
    for (const [time, key, keyCode, modifiers = '', scope = 'editor', change] of [
        [0, 'Home', 36],
        [1, 'k', 75, 'c'],
        [2, 'CapsLock', 20, '', 'editor', 'new'],
        [3, 'AltGraph', 225, 'ca'],
        [4, 'f', 70, '', 'panel'],
        [5, 'f', 70],
        [6, 'Home', 36],
        [7, 'k', 75, 'c', 'popup'],
        [8, 'f', 70, '', 'popup', 'gone'],
        [9, 'Home', 36],
        [10, 'k', 75, 'c', 'editor', 'new'],
        [11, 'f', 70, '', 'editor', 'gone'],
        [12, 'f', 70],
        [20, 'k', 75, 'c', 'editor', 'new'],
        [4019, 'Shift', 16, 's'],
        [4020, 'f', 70],
        [4021, 'k', 75, 'c'],
        [8020, 'x', 88],
        [12019, 'f', 70],
        [12020, 'Esc', 27],
        [12021, '«', 49, 'cs'],
        [12022, '«', 50, 'cs'],
    ]) {
        now = time;
        const due = scheduled.filter(([at]) => at <= now);
        scheduled = scheduled.filter(([at]) => at > now);
        for (const [, run] of due) run();
        if (change) view.state = view.state.update({effects: slot.reconfigure(keys(change))}).state;
        commands.length = 0;
        let stopped = false;
        const handled = runScopeHandlers(view, {
            key, keyCode, ctrlKey: modifiers.includes('c'), altKey: modifiers.includes('a'),
            shiftKey: modifiers.includes('s'), stopPropagation() { stopped = true; },
        }, scope);
        console.log(JSON.stringify({
            time, key, keyCode, modifiers, scope, change, handled, stopped, commands,
        }));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
