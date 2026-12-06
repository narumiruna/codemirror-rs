// node lint_panel_selection_effect.mjs <offline npm archives>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the offline npm archives');
const root = mkdtempSync(join(tmpdir(), 'lint-panel-selection-effect-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const {openLintPanel, setDiagnostics, setDiagnosticsEffect} = await load('@codemirror/lint');
    const {EditorState, StateEffect} = await load('@codemirror/state');
    capture(openLintPanel, setDiagnostics, setDiagnosticsEffect, EditorState, StateEffect);
} finally {
    rmSync(root, {recursive: true, force: true});
}

function capture(openLintPanel, setDiagnostics, setDiagnosticsEffect, EditorState, StateEffect) {

    // The panel builds its first row(s), but does not need a browser or layout.
    function node() {
        const attrs = new Map(), children = [];
        return {
            nodeType: 1,
            get firstChild() { return children[0] ?? null; },
            setAttribute(name, value) { attrs.set(name, value); },
            hasAttribute(name) { return attrs.has(name); },
            removeAttribute(name) { attrs.delete(name); },
            appendChild(child) { this.insertBefore(child, null); },
            insertBefore(child, before) {
                children.splice(before == null ? children.length : children.indexOf(before), 0, child);
                child.parentNode = this;
            },
        };
    }
    globalThis.document = {createElement: node, createTextNode: node};

    const lead = {from: 0, to: 1, severity: 'warning', message: 'lead'};
    const target = {from: 4, to: 6, severity: 'error', message: 'target'};
    const diagnostics = [lead, target];
    const bare = EditorState.create({doc: 'a b c d e'});
    const setup = setDiagnostics(bare, diagnostics);
    const append = setup.effects.find(effect => effect.is(StateEffect.appendConfig));
    const [lintField] = append.value;
    const view = {
        state: bare.update(setup).state,
        dispatch(spec) { this.state = this.state.update(spec).state; },
        plugin() { return null; },
        requestMeasure() {},
    };
    openLintPanel(view);
    view.dispatch({changes: {from: 2, insert: 'xx'}});
    const start = view.state;
    const panel = start.field(lintField).panel(view);
    let move;
    view.dispatch = spec => { move = spec; };
    panel.list.onkeydown({keyCode: 40, preventDefault() {}});
    if (!(move?.effects instanceof StateEffect)) throw new Error('Expected ArrowDown to propose a panel selection effect');

    for (const [step, effects, changes] of [
        ['selection only', [move.effects]],
        ['publication then selection', [setDiagnosticsEffect.of(diagnostics), move.effects]],
        ['selection then publication', [move.effects, setDiagnosticsEffect.of(diagnostics)]],
        ['edit then publish and select', [setDiagnosticsEffect.of(diagnostics), move.effects], {from: 0, insert: 'z'}],
        ['remove then select', [setDiagnosticsEffect.of([lead]), move.effects]],
    ]) {
        const tr = start.update({...move, effects, changes});
        const {anchor, head} = tr.state.selection.main;
        const snapshot = tr.state.field(lintField);
        const {diagnostic, from, to} = snapshot.selected;
        const restored = snapshot.panel({...view, state: tr.state});
        console.log([step, `${anchor}..${head}`, Number(tr.scrollIntoView),
            diagnostic.message, `${from}..${to}`, restored.selectedIndex].join('\t'));
        if (restored.selectedIndex < 0) {
            function handled(keyCode) {
                let prevented = false;
                restored.list.onkeydown({keyCode, preventDefault() { prevented = true; }});
                return Number(prevented);
            }
            let selections = 0;
            restored.view.dispatch = () => { selections++; };
            restored.moveSelection(0);
            console.log(['stale selection input', handled(65), handled(40), selections].join('\t'));
        }
    }
}
