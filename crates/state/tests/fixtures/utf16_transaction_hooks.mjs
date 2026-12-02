// node crates/state/tests/fixtures/utf16_transaction_hooks.mjs [archive-root]
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-utf16-transaction-hooks.'));
try {
  const {load} = pinnedModules(resolve(process.argv[2] ?? root), root);
  const {Annotation, ChangeSet, EditorSelection, EditorState, MapMode, StateEffect, Text, Transaction} = await load('@codemirror/state');
  for (const scenario of ['allow', 'protect', 'reject', 'empty protection', 'fresh specs', 'concrete', 'unfiltered']) {
    const trace = [];
    const kind = Annotation.define();
    const effect = StateEffect.define({map(value, desc) {
      const [label, at, mode] = value;
      const target = desc.mapPos(at, -1, mode);
      trace.push(['map', label, at, desc.length, desc.newLength, target]);
      return target == null ? undefined : [label, target, mode];
    }});
    const marker = StateEffect.define();
    const describe = tr => ({
      changes: JSON.stringify(tr.changes.toJSON()),
      doc: JSON.stringify(tr.newDoc.toJSON()),
      selection: JSON.stringify(tr.newSelection.toJSON()),
      effects: tr.effects.map(e => e.value),
      custom: tr.annotation(kind),
      time: tr.annotation(Transaction.time),
      event: tr.annotation(Transaction.userEvent) ?? null,
      scroll: tr.scrollIntoView,
    });
    const replacement = () => [{
      changes: {from: 2, to: 3, insert: '\udc00'},
      effects: [effect.of(['replacement', 2, MapMode.Simple])],
      annotations: [kind.of('replacement'), Transaction.time.of(21)],
    }, {
      changes: {from: 0, insert: 'Q'},
      selection: EditorSelection.cursor(1),
      effects: [effect.of(['replacement-sequential', 2, MapMode.Simple])],
      sequential: true,
    }];
    const state = EditorState.create({doc: Text.of(['a😀b', '\ud800z']), extensions: [
      EditorState.changeFilter.of(tr => {
        trace.push(['change', describe(tr)]);
        return scenario === 'reject' ? false : scenario === 'protect' ? [1, 4]
          : scenario === 'empty protection' ? [] : true;
      }),
      EditorState.transactionFilter.of(tr => {
        trace.push(['filter-first', describe(tr)]);
        return tr;
      }),
      EditorState.transactionFilter.of(tr => {
        trace.push(['filter-last', describe(tr)]);
        if (scenario === 'fresh specs') return replacement();
        if (scenario === 'concrete') {
          const draft = replacement()[0];
          return Transaction.create(tr.startState, ChangeSet.of(draft.changes, tr.startState.doc.length),
            undefined, draft.effects, draft.annotations, false);
        }
        return tr;
      }),
      EditorState.transactionExtender.of(tr => {
        trace.push(['extend-first', describe(tr)]);
        return {effects: effect.of(['extra-first', 1, MapMode.Simple]), annotations: kind.of('extender')};
      }),
      EditorState.transactionExtender.of(tr => {
        trace.push(['extend-last', describe(tr)]);
        return {effects: marker.of('extra-last'), scrollIntoView: true};
      }),
    ]});
    const tr = state.update({
      changes: {from: 0, insert: 'X'},
      effects: [effect.of(['early', 4, MapMode.TrackDel]), marker.of('early-marker')],
      annotations: [kind.of('first'), Transaction.time.of(14)],
      userEvent: 'input.type',
    }, {
      changes: {from: 2, to: 4, insert: '\udfff'},
      effects: effect.of(['original', 2, MapMode.Simple]),
      annotations: [kind.of('second'), Transaction.time.of(99)],
      userEvent: 'replace',
    }, {
      changes: {from: 0, insert: 'YZ'},
      selection: EditorSelection.cursor(2),
      effects: effect.of(['sequential', 5, MapMode.Simple]),
      sequential: true,
      filter: scenario !== 'unfiltered',
    });
    console.log(JSON.stringify({scenario, trace, result: describe(tr)}));
  }
} finally {
  rmSync(root, {recursive: true, force: true});
}
