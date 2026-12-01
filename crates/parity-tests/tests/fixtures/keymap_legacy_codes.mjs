// node keymap_legacy_codes.mjs <archive-root> > keymap_legacy_codes.jsonl
import {execFileSync} from 'node:child_process';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {fileURLToPath} from 'node:url';
import {pinnedModules} from './pinned_modules.mjs';

const archives = resolve(process.argv[2]);
const platform = process.argv[3];
if (!platform) {
    for (const system of ['MacIntel', 'Win32', 'Linux x86_64', 'Other']) {
        process.stdout.write(execFileSync(process.execPath, [fileURLToPath(import.meta.url), archives, system]));
    }
} else {
    const scratch = mkdtempSync(join(tmpdir(), 'keymap-legacy-codes-'));
    try {
        Object.defineProperty(globalThis, 'navigator', {value: {platform, userAgent: '', vendor: ''}});
        const {load} = pinnedModules(archives, scratch);
        const {base, shift, keyName} = await load('w3c-keyname');
        const {EditorState} = await load('@codemirror/state');
        const {keymap, runScopeHandlers} = await load('@codemirror/view');
        if (platform === 'Other') {
            const names = Array.from({length: 256}, (_, keyCode) => [
                base[keyCode] ?? null, shift[keyCode] ?? null,
                keyName({keyCode}), keyName({keyCode, shiftKey: true}),
            ]);
            console.log(JSON.stringify({names}));
        }
        const sequences = [
            ['aliases', [['Escape', 'esc'], ['Delete', 'del'], ['ArrowLeft', 'left'], ['ArrowRight', 'right'], ['ArrowUp', 'up'], ['ArrowDown', 'down']],
                [['Esc', 27, ''], ['Del', 46, ''], ['Left', 37, ''], ['Right', 39, ''], ['Up', 38, ''], ['Down', 40, '']]],
            ['identified and unknown', [['F24', 'f24'], ['Space', 'space'], ['Unidentified', 'unknown'], ['é', 'accent']],
                [[null, 135, ''], ['', 32, ''], ['Unidentified', 222, ''], [null, 255, ''], ['é', 65, '']]],
            ['shift and command', [['Mod-Z', 'upper'], ['Mod-z', 'base'], ['Ctrl-Meta-z', 'command-control'], ['Alt-Meta-z', 'command-alt']],
                [['z', 90, 'ms'], ['z', 90, 'cms'], ['z', 90, 'ams']]],
            ['fallback for changed layout', [['Ctrl-Shift-1', 'base-shift', false, true, true], ['Ctrl-!', 'shift', true], ['Ctrl-Alt-q', 'altgr'], ['Alt-a', 'alt']],
                [['«', 49, 'cs'], ['@', 81, 'ca'], ['å', 65, 'a'], ['🦀', 81, 'ca']]],
            ['shifted character without changed base', [['Shift-A', 'shift-a'], ['Ctrl-Shift-A', 'shift-ctrl-a'], ['Shift-?', 'punctuation']],
                [['A', 65, 's'], ['A', 65, 'cs'], ['?', 191, 's']]],
            ['prefix sees physical modifier codes', [['Ctrl-k f', 'finish']],
                [['k', 75, 'c'], ['CapsLock', 20, ''], ['AltGraph', 225, 'a'], ['f', 70, ''],
                 ['k', 75, 'c'], ['Control', 163, 'c'], ['f', 70, ''],
                 ['k', 75, 'c', 100], ['k', 75, 'c', 4100], ['f', 70, '', 4101]]],
            ['other scope does not consume a prefix', [['Ctrl-k f', 'finish', true, false, false, 'editor'], ['f', 'other', true, false, false, 'panel']],
                [['k', 75, 'c'], ['f', 70, '', 1, 'panel'], ['f', 70, '', 2, 'editor']]],
        ];
        let now = 0, scheduled = [];
        globalThis.setTimeout = (run, delay) => scheduled.push([now + delay, run]);
        for (const [name, bindings, events] of sequences) {
            const commands = [];
            const view = {state: EditorState.create({extensions: keymap.of(bindings.map(
                ([key, id, accept = true, preventDefault = false, stopPropagation = false, scope]) =>
                    ({key, scope, preventDefault, stopPropagation, run() {commands.push(id); return accept;}}),
            ))})};
            now = 0;
            scheduled = [];
            const results = [];
            for (const [key, keyCode, modifiers, time = now + 1, scope = 'editor'] of events) {
                now = time;
                for (const [due, callback] of scheduled.filter(([due]) => due <= now)) callback();
                scheduled = scheduled.filter(([due]) => due > now);
                commands.length = 0;
                let stopped = false;
                const event = {key, keyCode, altKey: modifiers.includes('a'), ctrlKey: modifiers.includes('c'),
                    metaKey: modifiers.includes('m'), shiftKey: modifiers.includes('s'), stopPropagation: () => stopped = true};
                const handled = runScopeHandlers(view, event, scope);
                results.push({key: keyName(event), time, handled, stopped, commands: [...commands]});
            }
            console.log(JSON.stringify({name, platform, bindings, events, results}));
        }
    } finally {
        rmSync(scratch, {recursive: true, force: true});
    }
}
