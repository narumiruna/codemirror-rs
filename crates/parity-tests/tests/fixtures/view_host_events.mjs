// node view_host_events.mjs <archive-root> > view_host_events.jsonl
import {mkdtempSync, readFileSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'view-host-events-'));
try {
    const {install, load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState, Prec} = await load('@codemirror/state');
    const {url} = install('@codemirror/view');
    const seam = new URL('./host-event-fixture.mjs', url);
    // Reuse the pinned registry and already-routed event pass, not DOM target detection.
    writeFileSync(seam, readFileSync(url, 'utf8') + '\nexport {viewPlugin, computeHandlers, InputState, handlers};\n');
    const {viewPlugin, computeHandlers, InputState, handlers, EditorView} = await import(seam.href);
    const rank = {high: Prec.high, low: Prec.low};
    for (const [name, hooks, events] of [
        ['observations precede accepting handlers', [
            ['handle', 'first', 'accept', 'high'], ['observe', 'late', 'error', 'low'],
            ['observe', 'early', 'pass', 'high'], ['handle', 'never', 'accept'],
            ['observe', 'other', 'pass', 'high', 'different'],
        ], [[true, false, 7], [true, true, 9]]],
        ['exceptions allow later callbacks and preserve their registration', [
            ['handle', 'broken', 'error', 'high'], ['observe', 'obs', 'error'],
            ['handle', 'declines', 'pass'],
        ], [[true, false, 3], [false, false, 5]]],
        ['explicit cancellation is not acceptance', [
            ['handle', 'cancel', 'cancel'], ['handle', 'after', 'accept', 'low'],
        ], [[true, false, 2], [false, false, 4]]],
        ['cancel before reporting an exception', [
            ['handle', 'error', 'cancel-error'], ['handle', 'never', 'accept', 'low'],
        ], [[true, false, 2], [false, false, 4]]],
        ['an already canceled event with no extension handlers', [], [[true, true, 1], [true, false, 2]]],
    ]) {
        const log = [];
        let accepted = false;
        const run = (id, action, event) => {
            log.push([id, event.value, event.defaultPrevented]);
            if (action.startsWith('cancel')) event.preventDefault();
            if (action.endsWith('error')) throw Error(id);
            if (action === 'accept') return accepted = true;
            return false;
        };
        handlers.fixture = (_view, event) => run('default', 'accept', event);
        const state = EditorState.create({extensions: [EditorView.exceptionSink.of(e => log.push(['error', e.message])),
            ...hooks.map(([kind, id, action, precedence, event = 'fixture']) => {
                const install = kind === 'observe' ? EditorView.domEventObservers : EditorView.domEventHandlers;
                const ext = install({[event]: e => run(id, action, e)});
                return rank[precedence]?.(ext) ?? ext;
            }),
        ]});
        const view = {state};
        const registered = state.facet(viewPlugin).map(spec => ({spec, value: spec.plugin.create(view, spec.arg)}));
        const context = {view, handlers: computeHandlers(registered)};
        const results = [];
        for (const [cancelable, prevented, value] of events) {
            log.length = 0;
            accepted = false;
            const event = {value, defaultPrevented: prevented, preventDefault() { this.defaultPrevented ||= cancelable; }};
            InputState.prototype.runHandlers.call(context, 'fixture', event);
            results.push({accepted, prevented: event.defaultPrevented, log: [...log]});
        }
        console.log(JSON.stringify({name, hooks, events, results}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
