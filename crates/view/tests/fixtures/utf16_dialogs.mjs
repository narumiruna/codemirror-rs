// node crates/view/tests/fixtures/utf16_dialogs.mjs <archive-root>
// Headless contract: exercise the pinned state, showPanel facet and lookup.
// No panel constructor, DOM, form promise or browser focus is tested here.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-unit-dialogs.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const {EditorState, StateEffect} = await load('@codemirror/state');
    const {getDialog, showDialog, showPanel} = await load('@codemirror/view');
    const ordinary = () => { throw new Error('no rendering'); };
    const mounted = new Map();
    const view = {
        state: EditorState.create({extensions: [
            showPanel.of(ordinary),
            EditorState.transactionFilter.of(tr => tr.isUserEvent('strip') ? {} : tr),
        ]}),
        dispatch(spec) { this.state = this.state.update(spec).state; },
        plugin() {
            const specs = this.state.facet(showPanel).filter(spec => mounted.has(spec));
            return {specs, panels: specs.map(spec => mounted.get(spec))};
        },
    };
    const className = '\udfffA';
    function open(config) {
        const result = showDialog(view, config);
        const spec = view.state.facet(showPanel)[1];
        assert.ok(!mounted.has(spec));
        const tokens = new Set(['cm-dialog', 'cm-panel', config.class]);
        const panel = {dom: {classList: {contains: token => tokens.has(token)}}};
        mounted.set(spec, panel);
        return {spec, panel, close: result.close};
    }
    assert.equal(getDialog(view, className), null);
    const older = open({class: className});
    const newer = open({class: className, top: true});
    const latest = open({class: 'other'});
    assert.deepEqual(view.state.facet(showPanel), [ordinary, latest.spec, newer.spec, older.spec]);
    assert.equal(getDialog(view, className), newer.panel);
    assert.equal(getDialog(view, 'cm-dialog'), latest.panel);
    assert.equal(getDialog(view, 'cm-panel'), latest.panel);

    view.dispatch({effects: newer.close, userEvent: 'strip'});
    assert.equal(getDialog(view, className), newer.panel);
    view.dispatch({effects: [newer.close, newer.close], changes: {from: 0, insert: '\ud800'}});
    assert.equal(view.state.doc.toString().charCodeAt(0), 0xd800);
    assert.deepEqual(view.state.facet(showPanel), [ordinary, latest.spec, older.spec]);
    assert.equal(getDialog(view, className), older.panel);
    view.dispatch({effects: StateEffect.reconfigure.of([])});
    assert.deepEqual(view.state.facet(showPanel), []);
    assert.equal(getDialog(view, className), null);
} finally {
    rmSync(root, {recursive: true, force: true});
}
