// node view_plugin_host_events.mjs <archive-root> > view_plugin_host_events.jsonl
import {mkdtempSync, readFileSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'plugin-host-events-'));
try {
    const {install, load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState, Compartment, Prec} = await load('@codemirror/state');
    const {url} = install('@codemirror/view');
    const patched = new URL('./plugin-host-event-fixture.mjs', url);
    // Use the pinned plugin reconciler and event runners. Supply a view only
    // with the fields they read; no target routing or DOM is modeled here.
    writeFileSync(patched, readFileSync(url, 'utf8') + '\nexport {computeHandlers, InputState, handlers};\n');
    const {EditorView, ViewPlugin, computeHandlers, InputState, handlers} = await import(patched.href);
    const logs = [];
    let accepted;
    const create = name => ViewPlugin.define((_view, arg) => {
        logs.push([name, 'create', arg]);
        return {arg, count: 0, updates: 0,
            update() { this.updates++; },
            destroy() { logs.push([name, 'destroy', this.count]); },
        };
    }, {
        eventObservers: {fixture(event) {
            logs.push([name, 'observe', this.arg, ++this.count, this.updates, event.defaultPrevented]);
        }},
        eventHandlers: {fixture(event) {
            logs.push([name, 'handle', this.arg, this.count, this.updates, event.value]);
            if (name === 'a' && event.value === 2) throw Error('a callback');
            if (name === 'b' && event.value === 3) event.preventDefault();
            if (name === 'a' && event.value === 4) return accepted = true;
            return false;
        }},
    });
    const a = create('a'), b = create('b');
    const extensions = {
        a: a.of('first'), otherA: a.of('second'), b: b.of('kept'),
        obs: EditorView.domEventObservers({fixture: e => logs.push(['static', 'observe', e.defaultPrevented])}),
        handle: EditorView.domEventHandlers({fixture: e => {logs.push(['static', 'handle', e.value]); return false;}}),
        high: Prec.high(EditorView.domEventObservers({fixture: e => logs.push(['high', 'observe', e.defaultPrevented])})),
    };
    handlers.fixture = (_view, event) => {
        logs.push(['default', 'handle', event.value]);
        return accepted = true;
    };
    const slot = new Compartment();
    const view = {state: EditorState.create({extensions: [slot.of([]), EditorView.exceptionSink.of(err => logs.push(['error', err.message]))]}),
        plugins: [], pluginMap: new Map(), inputState: {ensureHandlers(plugins) {this.handlers = computeHandlers(plugins);}},
    };
    for (const action of [
        ['configure', ['obs', 'a', 'handle', 'b', 'high']],
        ['event', 0, false], ['event', 2, false], ['event', 1, true], ['event', 4, false],
        ['configure', ['b', 'handle', 'a', 'obs', 'high']], ['event', 3, false],
        ['configure', ['b', 'handle', 'obs']], ['event', 4, false],
        ['configure', ['b', 'otherA', 'obs']], ['event', 0, false],
        ['configure', ['b', 'a', 'obs']], ['event', 0, false],
        ['configure', ['handle', 'obs']], ['event', 0, false],
        ['configure', ['obs']], ['event', 0, false],
    ]) {
        logs.length = 0;
        let result = null;
        if (action[0] === 'configure') {
            const startState = view.state;
            view.state = startState.update({effects: slot.reconfigure(action[1].map(id => extensions[id]))}).state;
            EditorView.prototype.updatePlugins.call(view, {startState, state: view.state});
        } else {
            accepted = false;
            const event = {value: action[1], defaultPrevented: action[2], preventDefault() {this.defaultPrevented = true;}};
            InputState.prototype.runHandlers.call({view, handlers: view.inputState.handlers}, 'fixture', event);
            result = [accepted, event.defaultPrevented];
        }
        console.log(JSON.stringify({action, result, logs: [...logs]}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
