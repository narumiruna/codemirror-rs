// node crates/state/tests/fixtures/utf16_state_fields.mjs [archive-root]
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-utf16-state-fields.'));
try {
  const {load} = pinnedModules(resolve(process.argv[2] ?? root), root);
  const {Annotation, EditorSelection, EditorState, StateEffect, StateField, Text, Transaction} = await load('@codemirror/state');
  const see = s => [JSON.stringify(s.doc.toJSON()), s.selection.main.head, s.selection.ranges.length];
  const selection = EditorSelection.create([EditorSelection.cursor(0), EditorSelection.cursor(2)], 1);
  for (const scenario of ['accepted', 'denied', 'unfiltered']) {
    let trace = [];
    const effect = StateEffect.define();
    const extended = Annotation.define();
    const missing = StateField.define({});
    const base = StateField.define({
      create() { throw new Error('unexpected default initializer'); },
      update(old, tr) {
        const next = see(tr.state);
        trace.push(['update-base', old, next, see(tr.startState), tr.docChanged,
          tr.selection ? tr.selection.ranges.length : null, tr.effects.map(e => e.value),
          tr.annotation(extended), tr.annotation(Transaction.time), tr.scrollIntoView]);
        return next;
      },
      compare(old, next) {
        trace.push(['compare-base', old, next]);
        return old.every((v, i) => v === next[i]);
      },
    });
    const derived = StateField.define({
      create(s) {
        trace.push(['create-derived']);
        return s.doc.length + s.field(base)[1];
      },
      update(old, tr) {
        trace.push(['update-derived', old]);
        return tr.state.doc.length + tr.state.field(base)[1];
      },
    });
    const shared = StateField.define({
      create(s) {
        trace.push(['create-shared', see(s), s.field(base), s.field(missing, false) ?? null]);
        return {};
      },
      update(old, tr) {
        trace.push(['update-shared', tr.state.field(base)]);
        return tr.docChanged ? {} : old;
      },
    });
    const start = EditorState.create({doc: Text.of(['a😀', '\ud800z']), selection, extensions: [
      derived, shared, base,
      base.init(s => { const value = see(s); trace.push(['init-base', value]); return value; }),
      base.init(() => { throw new Error('unexpected second initializer'); }),
      derived,
      EditorState.changeFilter.of(tr => {
        trace.push(['change-filter', tr.startState.field(base), tr.docChanged]);
        return scenario !== 'denied';
      }),
      EditorState.transactionFilter.of(tr => {
        trace.push(['transaction-filter', tr.startState.field(base), tr.docChanged]);
        return tr;
      }),
      EditorState.transactionExtender.of(tr => {
        trace.push(['extend', tr.startState.field(base), tr.docChanged]);
        return {effects: effect.of('extended'), annotations: extended.of('extra'), scrollIntoView: true};
      }),
    ]});
    const initial = trace.splice(0);
    const snapshot = s => [see(s), s.field(base), s.field(derived), s.field(missing, false) ?? null];
    const run = (state, spec) => {
      const tr = state.update(spec);
      const hooks = trace.splice(0);
      const next = tr.state;
      const fields = trace.splice(0);
      const result = [snapshot(next), next.field(base) === state.field(base), next.field(shared) === state.field(shared)];
      return [next, {hooks, fields, result}];
    };
    const [next, first] = run(start, {
      changes: {from: 2, to: 3, insert: '\udbff'}, selection,
      effects: effect.of('original'), annotations: Transaction.time.of(17), filter: scenario !== 'unfiltered',
    });
    const [, second] = run(next, {annotations: Transaction.time.of(21)});
    console.log(JSON.stringify({scenario, initial, first, second, start: snapshot(start), retained: snapshot(next)}));
  }
} finally {
  rmSync(root, {recursive: true, force: true});
}
