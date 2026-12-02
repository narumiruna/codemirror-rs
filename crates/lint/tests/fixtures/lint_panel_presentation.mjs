// Capture with capture_browser_fixture.mjs and the verified @codemirror/lint archives.
import {closeLintPanel, linter, openLintPanel, setDiagnostics} from '@codemirror/lint';
import {Compartment, EditorState} from '@codemirror/state';
import {EditorView, panels, showPanel} from '@codemirror/view';

const rows = [];
const ids = new Map();
const id = key => {
    if (!key) return '-';
    if (!ids.has(key)) ids.set(key, ids.size + 1);
    return ids.get(key);
};
const translations = {Diagnostics: 'Problemas', close: 'Cerrar', 'No diagnostics': 'Sin problemas'};
const external = document.body.appendChild(document.createElement('aside'));
const phrases = new Compartment(), containers = new Compartment(), providers = new Compartment();
const sibling = showPanel.of(() => ({dom: document.createElement('div')}));
const source = '😀 abcdef tail';
const entries = Object.fromEntries(['a', 'b', 'c', 'tail', 'hidden'].map(message => [message, {
    message, from: message === 'tail' ? 10 : 3, to: message === 'tail' ? 14 : 7, severity: 'warning',
}]));
const auto = linter(null, {autoPanel: true, markerFilter: ds => ds.filter(d => d !== entries.hidden)});
let view, requested;
const measure = EditorView.prototype.requestMeasure;
EditorView.prototype.requestMeasure = function(request) {
    if (request?.key?.dom?.matches('.cm-panel-lint'))
        requested = request.key.list.getAttribute('aria-activedescendant');
    return measure.call(this, request);
};

function record(step) {
    const panel = view.dom.querySelector('.cm-panel-lint') ?? external.querySelector('.cm-panel-lint');
    const list = panel?.querySelector('ul');
    const options = [...(list?.children ?? [])];
    const output = options.map(option => {
        if (option.getAttribute('role') !== 'option') throw Error('missing option role');
        return `${id(option.id)}:${option.querySelector('.cm-diagnosticText').textContent}`;
    }).join(',');
    const active = list?.getAttribute('aria-activedescendant');
    const selected = options.filter(el => el.getAttribute('aria-selected') === 'true');
    let place = '-';
    if (panel) {
        const group = panel.parentNode;
        if (!group.classList.contains('cm-panels-bottom') || list.getAttribute('role') !== 'listbox' || list.tabIndex !== 0)
            throw Error('wrong panel placement or listbox semantics');
        place = `${group.parentNode === external ? 'external' : 'editor'}:${[...group.children].indexOf(panel)}`;
    }
    if (selected.length !== Number(!!active) || (active && selected[0].id !== active))
        throw Error('active descendant and selected option differ');
    rows.push([step, place, list?.getAttribute('aria-label') ?? '-',
        panel?.querySelector('[name=close]').getAttribute('aria-label') ?? '-',
        output || '-', id(active), id(requested)].join('\t'));
    requested = null;
}

const dispatch = spec => view.dispatch(spec);
const publish = (...keys) => dispatch(setDiagnostics(view.state, keys.map(key => entries[key])));
const step = (name, run) => { run?.(); record(name); };
try {
    view = new EditorView({doc: source, parent: document.body, extensions: [
        sibling, phrases.of([]), containers.of([]),
    ]});
    step('bare');
    step('open-empty', () => openLintPanel(view));
    step('clear-empty', publish);
    step('publish-abc', () => publish('a', 'b', 'c'));
    step('next-row', () => view.dom.querySelector('.cm-panel-lint ul').dispatchEvent(
        new KeyboardEvent('keydown', {keyCode: 40, bubbles: true, cancelable: true})));
    step('independent-caret', () => dispatch({selection: {anchor: 0}}));
    step('publish-same', () => publish('a', 'b', 'c'));
    step('reverse-rows', () => publish('c', 'b', 'a'));
    step('reparent', () => dispatch({effects: containers.reconfigure(panels({bottomContainer: external}))}));
    step('restore-parent', () => dispatch({effects: containers.reconfigure([])}));
    step('translate', () => dispatch({effects: phrases.reconfigure(EditorState.phrases.of(translations))}));
    step('same-map', () => dispatch({effects: phrases.reconfigure(EditorState.phrases.of(translations))}));
    step('equal-map', () => dispatch({effects: phrases.reconfigure(EditorState.phrases.of({...translations}))}));
    step('clear', publish);
    step('keep-localized-empty', publish);
    step('restore-language', () => dispatch({effects: phrases.reconfigure([])}));
    step('close', () => closeLintPanel(view));
    step('publish-closed', () => publish('a'));
    step('reopen', () => openLintPanel(view));
    step('replace-view-state', () => view.setState(view.state));
    step('append-row', () => publish('a', 'tail'));
    step('select-tail', () => view.dom.querySelector('.cm-panel-lint ul').dispatchEvent(
        new KeyboardEvent('keydown', {keyCode: 35, bubbles: true, cancelable: true})));
    step('remove-active', () => dispatch({changes: {from: 10, to: 14}}));
    step('restore-active', () => publish('a'));
    view.destroy();

    view = new EditorView({doc: source, parent: document.body, extensions: providers.of(auto)});
    step('auto-initial');
    step('auto-filtered', () => publish('hidden'));
    step('auto-show', () => publish('tail'));
    step('auto-remove-range', () => dispatch({changes: {from: 10, to: 14}}));
    step('auto-show-again', () => publish('a'));
    step('auto-uninstall', () => dispatch({effects: providers.reconfigure([])}));
    step('auto-reinstall', () => dispatch({effects: providers.reconfigure(auto)}));
    step('auto-show-reinstalled', () => publish('a'));
    step('auto-clear', publish);
} finally {
    view?.destroy();
    EditorView.prototype.requestMeasure = measure;
}
globalThis.nativeSupport = rows;
