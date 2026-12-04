// From the repository root:
// node crates/state/tests/fixtures/utf16_candidate_change_filter.mjs ARCHIVE_ROOT
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-candidate-change-filter.'));
try {
  const {pins, load} = pinnedModules(resolve(process.argv[2]), root);
  assert.equal(pins.get('@codemirror/state').version, '6.7.6');
  const {ChangeSet, EditorSelection, EditorState, StateEffect, StateField, Text} = await load('@codemirror/state');
  const source = Text.of(['A\ud83d\ude00B', 'C\udc00']);
  // The joined ranges block the shared-edge insertion and half-pair
  // replacement, but allow the line break deletion.
  const changes = ChangeSet.fromJSON([2, [0, 'Q'], [1, '\ud800X'], 1, [1], 2]);
  const event = 'input.change-filter';

  for (const mode of ['allow', 'protect-empty', 'protect-joined', 'reject', 'bypass']) {
    for (const read of [false, true]) {
      let creates = 0, updates = 0;
      const trace = [], mappings = [], snapshots = [], proposals = [];
      const field = StateField.define({
        create(state) { assert.strictEqual(state.doc, source); return ++creates; },
        update(_, tr) { assert.strictEqual(tr.state.doc, tr.newDoc); return ++updates; }
      });
      const position = StateEffect.define({map(pos, desc) {
        mappings.push([pos, desc.length, desc.newLength]);
        return desc.mapPos(pos, -1);
      }});
      const describe = tr => ({
        changes: JSON.stringify(tr.changes.toJSON()),
        doc: JSON.stringify(tr.newDoc.toJSON()),
        selection: [tr.newSelection.main.anchor, tr.newSelection.main.head],
        position: tr.effects.find(effect => effect.is(position)).value,
        userEvent: tr.isUserEvent(event),
        scroll: tr.scrollIntoView,
      });
      function snapshotId(state) {
        if (!snapshots.includes(state)) snapshots.push(state);
        return snapshots.indexOf(state);
      }
      function observe(label, tr, inspectState = read) {
        assert.strictEqual(tr.startState, start);
        const projection = describe(tr);
        let id = null;
        if (inspectState) {
          const state = tr.state;
          assert.strictEqual(tr.state, state);
          assert.strictEqual(state.doc, tr.newDoc);
          id = snapshotId(state);
        }
        trace.push([label, creates, updates, id, projection]);
        if (label.startsWith('change-')) proposals.push(tr);
      }
      let filtered, extended;
      const start = EditorState.create({doc: source, extensions: [
        EditorState.changeFilter.of(tr => {
          observe('change-first', tr);
          return mode === 'protect-empty' ? [] : mode === 'protect-joined' ? [2, 3] : true;
        }),
        EditorState.changeFilter.of(tr => {
          observe('change-draft', tr, false); // Native draft hook cannot read tr.state.
          return mode === 'protect-joined' ? [1, 2] : true;
        }),
        EditorState.changeFilter.of(tr => { observe('change-decide', tr); return mode !== 'reject'; }),
        EditorState.changeFilter.of(tr => { observe('change-tail', tr); return true; }),
        EditorState.transactionFilter.of(tr => { filtered = tr; observe('transaction', tr); return tr; }),
        EditorState.transactionExtender.of(tr => { extended = tr; observe('extend', tr); return null; }),
      ]});
      const tr = start.update({changes, selection: EditorSelection.single(7, 5),
        effects: [StateEffect.appendConfig.of(field), position.of(5)],
        userEvent: event, scrollIntoView: true, filter: mode !== 'bypass'});
      const before = [creates, updates];
      const rebuild = mode === 'protect-empty' || mode === 'protect-joined' || mode === 'reject';
      assert.equal(proposals.length, mode === 'bypass' ? 0 : mode === 'reject' ? 3 : 4);
      for (const proposal of proposals) {
        assert.strictEqual(proposal, proposals[0]);
        assert.equal(proposal === filtered, !rebuild);
      }
      if (mode === 'bypass') assert.equal(filtered, undefined);
      else assert.strictEqual(tr, filtered);
      assert.strictEqual(tr, extended);
      const count = rebuild && read ? 2 : 1;
      assert.deepEqual(before, read ? [count, count] : [0, 0]);
      const state = tr.state;
      assert.deepEqual([creates, updates], [count, count]);
      assert.equal(state.field(field), count);
      const result = {...describe(tr), docChanged: tr.docChanged, field: state.field(field), snapshot: snapshotId(state)};
      console.log(JSON.stringify({mode, read, trace, mappings, before, after: [creates, updates], result}));
    }
  }
} finally {
  rmSync(root, {recursive: true, force: true});
}
