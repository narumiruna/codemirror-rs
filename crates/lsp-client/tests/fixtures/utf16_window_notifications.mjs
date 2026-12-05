// Capture with capture_browser_fixture.mjs and local SHA-512-pinned packages.
import {StateEffect} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import {LSPClient} from '@codemirror/lsp-client';

const uri = ['file:///memory/first', 'file:///memory/second'];
const client = new LSPClient();
const views = [];
let receive;
const deliver = message => receive(JSON.stringify({jsonrpc: '2.0', ...message}));
await client.connect({subscribe(fn) { receive = fn; }, unsubscribe() {}, send(raw) {
    const message = JSON.parse(raw);
    if (message.method === 'initialize') {
        queueMicrotask(() => deliver({id: message.id, result: {capabilities: {}}}));
    }
}}).initializing;

const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
const actions = [{package: '@codemirror/lsp-client@6.3.1', uri,
    integrity: 'sha512-8uCLbozDGJKxEHKkPy3np4dNOvN1sLkRogsFkqm9QSK5nWwPktiqIeh+c9PWD1P3PUwnCgwfS1YWWNuuyts/dw=='}];
const logs = [];
const error = console.error, warn = console.warn;
const step = async (name, action) => {
    const before = views.map(view => view.dom.querySelectorAll('.cm-lsp-message').length);
    const oldFocus = views.findIndex(view => view.hasFocus);
    if ('open' in action) {
        const i = action.open;
        views[i] = new EditorView({doc: `view ${i}`, parent: document.body,
            extensions: client.plugin(uri[i], 'plaintext')});
    } else if ('focus' in action) {
        views[action.focus].focus();
    } else if ('detach' in action) {
        views[action.detach].dispatch({effects: StateEffect.reconfigure.of([])});
    } else {
        deliver({method: action.method, params: JSON.parse(action.paramsJSON)});
    }
    await new Promise(resolve => setTimeout(resolve, 0));
    const shown = [];
    for (const [i, view] of views.entries()) {
        if (!view) continue;
        const panels = [...view.dom.querySelectorAll('.cm-lsp-message')];
        if (panels.length <= (before[i] ?? 0)) continue;
        const panel = panels[0]; // Newest dialog first.
        shown.push({uri: uri[i], top: !!panel.closest('.cm-panels-top'),
            classes: [...panel.classList].filter(name => name.startsWith('cm-lsp-')),
            label: units(panel.querySelector('form').firstChild.textContent),
            button: panel.querySelector('button[type=submit]').textContent,
            input: !!panel.querySelector('input'),
            focusUnchanged: oldFocus === views.findIndex(view => view.hasFocus)});
    }
    actions.push({name, ...action, shown, logs: logs.splice(0)});
};
const message = (method, type, message) => ({method: `window/${method}Message`,
    paramsJSON: JSON.stringify({type, message})});

try {
    console.error = text => logs.push(['error', units(text)]);
    console.warn = text => logs.push(['warning', units(text)]);
    await step('show without view', message('show', 1, '\ud800'));
    await step('log without view', message('log', 1, '\udc00\u0000\r\n'));
    await step('open first', {open: 0});
    await step('open second', {open: 1});
    await step('focus second', {focus: 1});
    await step('error is literal in first view', message('show', 1, '\ud800<strong>&😀</strong>\u0000'));
    await step('warning', message('show', 2, '\udc00warning'));
    await step('info', message('show', 3, 'info\ud800'));
    await step('ignore show debug', message('show', 5, '\ud800'));
    await step('ignore log info', message('log', 3, '\udc00'));
    await step('warning log', message('log', 2, 'second\udc00'));
    await step('detach first', {detach: 0});
    await step('show in remaining view', message('show', 3, '\ud800\r\n'));
    await step('detach second', {detach: 1});
    await step('show after all detach', message('show', 2, '\udc00'));
} finally {
    console.error = error;
    console.warn = warn;
    for (const view of views) view?.destroy();
    client.disconnect();
}
globalThis.nativeSupport = actions.map(row => JSON.stringify(row));
