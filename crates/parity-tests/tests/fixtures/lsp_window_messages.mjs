// Capture with capture_browser_fixture.mjs and the SHA-512-pinned packages.
// This peer exchanges JSON only in memory. No server process or files are used.
import {StateEffect} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import {LSPClient} from '@codemirror/lsp-client';

const uri = ['file:///first.rs', 'file:///second.rs'];
const actions = [];
const logs = [];
const error = console.error, warn = console.warn;
const views = [];
let receive;
const client = new LSPClient();
const deliver = message => receive(JSON.stringify({jsonrpc: '2.0', ...message}));
await client.connect({subscribe(fn) { receive = fn; }, unsubscribe() {}, send(raw) {
    const message = JSON.parse(raw);
    if (message.method === 'initialize') queueMicrotask(() => deliver({id: message.id, result: {capabilities: {}}}));
}}).initializing;

function rows(view) {
    return [...view.dom.querySelectorAll('.cm-lsp-message')].map(panel => ({
        classes: [...panel.classList].filter(name => name.startsWith('cm-lsp-')),
        top: !!panel.closest('.cm-panels-top'),
        label: panel.querySelector('form').firstChild.textContent,
        submit: panel.querySelector('button[type=submit]').textContent,
        input: !!panel.querySelector('input'),
    }));
}
async function step(name, action) {
    if ('open' in action) {
        const index = action.open;
        views[index] = new EditorView({doc: `view ${index}`, parent: document.body,
            extensions: client.plugin(uri[index], 'rust')});
    } else if ('detach' in action) {
        views[action.detach].dispatch({effects: StateEffect.reconfigure.of([])});
    } else if ('focus' in action) {
        views[action.focus].focus();
    } else if ('close' in action) {
        const [view, row] = action.close;
        views[view].dom.querySelectorAll('.cm-lsp-message')[row].querySelector('.cm-dialog-close').click();
    } else {
        deliver(action.message);
    }
    await new Promise(resolve => setTimeout(resolve, 0));
    actions.push({name, ...action, logs: logs.splice(0), dialogs: views.map(rows),
        focused: views.findIndex(view => view.hasFocus)});
}
const message = (method, type, message) => ({message: {method: `window/${method}Message`, params: {type, message}}});
try {
    console.error = text => logs.push(['error', text]);
    console.warn = text => logs.push(['warning', text]);
    await step('show-without-view', message('show', 1, 'No editor'));
    await step('log-without-view', message('log', 1, 'Error without editor'));
    await step('attach-first', {open: 0});
    await step('show-error-as-literal-text', message('show', 1, '<strong>é🦊</strong> & error'));
    await step('attach-second', {open: 1});
    await step('focus-second', {focus: 1});
    await step('show-warning-stays-in-first', message('show', 2, 'Warning'));
    await step('show-info-stacks', message('show', 3, 'Info'));
    await step('show-log-is-ignored', message('show', 4, 'Not shown'));
    await step('show-debug-is-ignored', message('show', 5, 'Not shown'));
    await step('close-one', {close: [0, 1]});
    await step('log-warning-not-a-dialog', message('log', 2, 'Warning from peer'));
    await step('log-info-is-ignored', message('log', 3, 'Not logged'));
    await step('log-log-is-ignored', message('log', 4, 'Not logged'));
    await step('log-debug-is-ignored', message('log', 5, 'Not logged'));
    await step('request-is-not-a-notification', {message: {id: 42, ...message('show', 1, 'Not shown').message}});
    await step('unrelated-notification', {message: {method: 'example/notice', params: {type: 1, message: 'Not shown'}}});
    await step('detach-first', {detach: 0});
    await step('show-routes-to-next-view', message('show', 3, 'Next editor'));
    await step('close-in-next-view', {close: [1, 0]});
    await step('detach-second', {detach: 1});
    await step('show-with-no-attachments', message('show', 2, 'Not shown'));
} finally {
    console.error = error;
    console.warn = warn;
    for (const view of views) view.destroy();
    client.disconnect();
}
globalThis.nativeSupport = [{package: '@codemirror/lsp-client@6.3.1', uri,
    integrity: 'sha512-8uCLbozDGJKxEHKkPy3np4dNOvN1sLkRogsFkqm9QSK5nWwPktiqIeh+c9PWD1P3PUwnCgwfS1YWWNuuyts/dw=='},
    ...actions].map(value => JSON.stringify(value));
