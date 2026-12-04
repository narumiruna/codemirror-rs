// Capture with capture_browser_fixture.mjs and the package list `codemirror`.
import {basicSetup} from 'codemirror';
import {linter, setDiagnostics, setDiagnosticsEffect} from '@codemirror/lint';
import {Compartment, EditorSelection, EditorState} from '@codemirror/state';
import {EditorView, showTooltip} from '@codemirror/view';

const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const doc = '😀abcd\nz\ud800';
const specs = [[1, 5, 'span\ud800'], [2, 4, 'inner'], [5, 5, 'point'], [5, 6, 'right'],
    [8, 9, 'tail'], [1, 3, 'replacement']];
const initial = [0, 1, 2, 3, 4];
const selection = (anchor, head) => EditorSelection.range(anchor, head);
const cursor = at => ['select', [[at, at]], 0];
const key = (mode = '') => ['key', mode];
const scenarios = [
    ['lifetime', [key(), ['click', 0], ['click', 1], ['click', 1],
        ['select', [[0, 4], [7, 8]], 0], ['select', [[0, 0], [1, 1]], 1],
        ['select', [[0, 0], [1, 1]], 0], key(), ['edit', 9, 9, 'X'],
        cursor(0), key(), ['set', initial], cursor(0), key(), ['set', []], key()]],
    ['point-and-wrap', [['set', [2, 3, 4]], key(), key(), key(), key()]],
    ['config', [key(), ['lint', 'empty'], ['basic', false], key(), ['basic', true],
        key(), cursor(0), key(), ['lint', 'off'], ['lint', 'rows'], key()]],
    ['hide-override', [key(), ['lint', 'keep'], ['set', [4]], key('replace'),
        key(), ['edit', 9, 9, 'X'], cursor(0), key(), ['lint', 'hide']]],
    ['rewrite-selection', [key('move'), ['noop'], cursor(1), key('dropSelection'), ['noop']]],
    ['rewrite-markers', [key('replace'), cursor(0), ['set', initial], key('miss')]],
    ['remove-lint-in-navigation', [key('removeLint')]],
    ['shrink-in-navigation', [key('shrink')]],
    ['filter-activation', [key('dropActivation'), cursor(0), key()]],
];

const realNow = Date.now;
Date.now = () => 1000;
try {
    globalThis.nativeSupport = scenarios.map(([name, ops]) => {
        let mode = '', calls = [], txs = [];
        const setup = new Compartment(), lint = new Compartment();
        const diagnostics = specs.map(([from, to, message], id) => ({from, to, message,
            severity: 'warning', actions: [{name: 'Fix\ud800', apply(view, from, to) {
                calls.push([id, from, to]);
            }}],
        }));
        diagnostics.push({...diagnostics[0]});
        function config(kind) {
            if (kind === 'off') return [];
            return linter(null, {
                hideOn: kind === 'keep' ? () => false : kind === 'hide' ? () => true : undefined,
                tooltipFilter(rows, state) {
                    if (kind === 'empty') return [];
                    if (rows[0] !== diagnostics[0]) return rows;
                    return state.selection.main.head === 8
                        ? [diagnostics[1], diagnostics[0]] : [diagnostics[6], diagnostics[0]];
                },
            });
        }
        const filter = EditorState.transactionFilter.of(tr => {
            if (tr.selection && tr.scrollIntoView) {
                switch (mode) {
                    case 'move': return {selection: {anchor: 8}};
                    case 'dropSelection': return {};
                    case 'replace': return {effects: setDiagnosticsEffect.of([diagnostics[5]])};
                    case 'miss': return {effects: setDiagnosticsEffect.of([diagnostics[4]])};
                    case 'removeLint': return {effects: lint.reconfigure([])};
                    case 'shrink': return {changes: {from: 0, to: tr.startState.doc.length}};
                }
            }
            if (mode === 'dropActivation' && !tr.selection && tr.effects.length) return {};
            return tr;
        });
        const view = new EditorView({parent: document.body, state: EditorState.create({doc, extensions: [
            setup.of(basicSetup), lint.of(config('rows')), filter,
            EditorView.updateListener.of(update => {
                for (const tr of update.transactions) txs.push([
                    !!tr.selection, tr.scrollIntoView, tr.docChanged, tr.effects.length,
                ]);
            }),
        ]})});
        try {
            view.dispatch(setDiagnostics(view.state, initial.map(i => diagnostics[i])));
            let previousBody = null;
            const steps = ops.map(op => {
                calls = []; txs = [];
                let handled = null;
                switch (op[0]) {
                    case 'key': {
                        mode = op[1];
                        const event = new KeyboardEvent('keydown', {
                            key: 'F8', keyCode: 119, bubbles: true, cancelable: true,
                        });
                        view.contentDOM.dispatchEvent(event);
                        handled = event.defaultPrevented;
                        mode = '';
                        break;
                    }
                    case 'select':
                        view.dispatch({selection: EditorSelection.create(op[1].map(([a, h]) => selection(a, h)), op[2])});
                        break;
                    case 'click': {
                        const row = view.dom.querySelectorAll('.cm-tooltip-lint li')[op[1]];
                        if (!row) throw Error('missing action row');
                        const event = new MouseEvent('click', {cancelable: true});
                        row.querySelector('button').dispatchEvent(event);
                        if (!event.defaultPrevented) throw Error('action did not prevent default');
                        break;
                    }
                    case 'edit': view.dispatch({changes: {from: op[1], to: op[2], insert: op[3]}}); break;
                    case 'set': view.dispatch(setDiagnostics(view.state, op[1].map(i => diagnostics[i]))); break;
                    case 'lint': view.dispatch({effects: lint.reconfigure(config(op[1]))}); break;
                    case 'basic': view.dispatch({effects: setup.reconfigure(op[1] ? basicSetup : [])}); break;
                    case 'noop': view.dispatch({}); break;
                }
                view.measure();
                const tooltip = view.state.facet(showTooltip).find(Boolean);
                const body = view.dom.querySelector('.cm-tooltip-lint');
                if (!!tooltip !== !!body) throw Error(`missing DOM for ${name}/${op}`);
                const main = view.state.selection.main;
                const fresh = !!body && previousBody !== body;
                previousBody = body;
                return {op, handled, txs, calls, fresh, selection: [main.anchor, main.head],
                    hover: tooltip ? [tooltip.pos, tooltip.end, tooltip.above,
                        [...body.querySelectorAll('li')].map(row => [
                            units(row.querySelector('.cm-diagnosticText').textContent),
                            units(row.querySelector('button').textContent),
                        ])] : null};
            });
            return JSON.stringify({name, specs: specs.map(([a, h, message]) => [a, h, units(message)]),
                doc: units(doc), initial, steps});
        } finally {
            view.destroy();
        }
    });
} finally {
    Date.now = realNow;
}
