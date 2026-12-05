// node crates/state/tests/fixtures/utf16_transaction_result_state.mjs [archive-root]
// From the State 6.7.6 witness in job_mx74vilz_1d.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-utf16-result-state.'));
try {
  const {load} = pinnedModules(resolve(process.argv[2] ?? root), root);
  const {EditorState, StateEffect, StateField, Text} = await load('@codemirror/state');
  for (const mode of ['no-read', 'keep', 'effect-only', 'replace', 'empty-object',
    'empty-effects', 'empty-annotations', 'explicit-false']) {
    const contributions = {
      'empty-object': {},
      'empty-effects': {effects: []},
      'empty-annotations': {annotations: []},
      'explicit-false': {scrollIntoView: false}
    };
    const rebuild = mode === 'effect-only' || mode in contributions && mode !== 'empty-object';
    let creates = 0, updates = 0;
    const trace = [], reads = {};
    const extra = StateEffect.define();
    const field = StateField.define({
      create(s) { creates++; assert.equal(s.doc.toString(), '\ud800\udc00'); return {}; },
      update(_, tr) {
        updates++;
        assert.strictEqual(tr.state.doc, tr.newDoc);
        return {units: tr.newDoc.toString().split('').map(c => c.charCodeAt(0)),
                extra: tr.effects.some(e => e.is(extra))};
      }
    });
    const install = StateEffect.appendConfig.of(field);
    function see(label, tr) {
      if (mode === 'no-read') { void tr.newDoc; void tr.newSelection; }
      else {
        const state = tr.state, value = state.field(field);
        (reads[label] ??= []).push(state);
        assert.strictEqual(tr.state, state);
        assert.strictEqual(tr.state.field(field), value);
      }
      trace.push([label, creates, updates]);
    }
    const start = EditorState.create({doc: Text.of(['\ud800\udc00']), selection: {anchor: 1}, extensions: [
      EditorState.transactionFilter.of(tr => { see('next filter', tr); return tr; }),
      EditorState.transactionFilter.of(tr => {
        see('first filter', tr);
        return mode === 'replace' ? {changes: {from: 0, to: 1}, effects: install} : tr;
      }),
      EditorState.transactionExtender.of(tr => { see('next extender', tr); return null; }),
      EditorState.transactionExtender.of(tr => {
        see('first extender', tr);
        return mode === 'effect-only' ? {effects: extra.of(null)} : contributions[mode] ?? null;
      })
    ]});
    const tr = start.update({changes: mode === 'effect-only' ? undefined : {from: 1, to: 2}, effects: install});
    const before = [creates, updates];
    const result = tr.state;
    assert.strictEqual(tr.state, result);
    const first = reads['first filter']?.[0];
    const next = reads['next filter']?.[0];
    if (mode !== 'no-read') {
      for (const s of [...reads['first extender'], ...reads['next extender']]) assert.strictEqual(s, next);
      assert.equal(first === next, mode !== 'replace');
      assert.equal(next === result, !rebuild);
      assert.equal(next.field(field) === result.field(field), !rebuild);
    }
    assert.deepEqual(before, mode === 'no-read' ? [0, 0] : mode === 'replace' ? [2, 2] : [1, 1]);
    const total = rebuild || mode === 'replace' ? 2 : 1;
    assert.deepEqual([creates, updates], [total, total]);
    assert.deepEqual(result.field(field), {units: mode === 'replace' ? [0xdc00] : mode === 'effect-only' ? [0xd800, 0xdc00] : [0xd800], extra: mode === 'effect-only'});
    console.log(JSON.stringify({mode, trace, before, after: [creates, updates], sameFirstAsNext: first && first === next,
      sameNextAsFinal: next && next === result, probed: first?.field(field), result: result.field(field), docChanged: tr.docChanged}));
  }
} finally {
  rmSync(root, {recursive: true, force: true});
}
