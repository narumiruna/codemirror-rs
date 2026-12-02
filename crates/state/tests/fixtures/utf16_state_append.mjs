// node crates/state/tests/fixtures/utf16_state_append.mjs [archive-root]
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-utf16-state-append.'));
try {
  const {load} = pinnedModules(resolve(process.argv[2] ?? root), root);
  const {EditorSelection, EditorState, StateEffect, StateField, Text} = await load('@codemirror/state');
  const wire = value => JSON.stringify(value.toJSON());
  const calls = [];
  const field = label => StateField.define({
    create(s) { calls.push(['create', label, wire(s.doc), s.selection.ranges.length]); return {value: s.doc.length}; },
    update(old, tr) { calls.push(['update', label, old.value, wire(tr.newDoc), tr.state.selection.ranges.length]); return old; },
  });
  const first = field('first'), extra = field('extra');
  const common = EditorState.changeFilter.of(tr => { calls.push(['filter', 'common', wire(tr.changes)]); return true; });
  const more = EditorState.changeFilter.of(tr => { calls.push(['filter', 'more', wire(tr.changes)]); return true; });
  const base = [common, first, EditorState.tabSize.of(3), EditorState.readOnly.of(false)];
  const added = [common, more, extra, EditorState.tabSize.of(7), EditorState.readOnly.of(true)];
  const policy = [EditorState.lineSeparator.of('|'), EditorState.allowMultipleSelections.of(true)];
  const bad = StateField.define({create() { throw new Error('discarded append evaluated'); }});
  const doc = Text.of(['a😀', '\udc00Z']);
  const selection = EditorSelection.create([EditorSelection.cursor(0), EditorSelection.cursor(2)], 1);
  let state = EditorState.create({doc, extensions: base});
  calls.length = 0;
  const append = config => StateEffect.appendConfig.of(config);
  const effects = [append(added), append(policy), append(added)];
  for (const [name, edit, applied] of [
    ['append preserves first options, uses old separator and selection policy', '\r\n|', effects],
    ['repeating the same append does not duplicate fields or callbacks', '|q', effects],
    ['root replacement discards earlier appends, then later appends take effect', 'x', [append(bad), StateEffect.reconfigure.of([first]), ...effects]],
    ['read-only still permits direct state transactions', 'r', []],
  ]) {
    const tr = state.update({changes: edit == null ? undefined : {from: 0, insert: edit}, selection, effects: applied});
    const next = tr.state;
    console.log(JSON.stringify({name, doc: wire(next.doc), selection: wire(next.selection), tab: next.tabSize,
      separator: next.lineBreak, readOnly: next.readOnly, multiple: next.facet(EditorState.allowMultipleSelections),
      fields: [next.field(first).value, next.field(extra).value], kept: next.field(first) === state.field(first),
      calls: calls.splice(0)}));
    state = next;
  }
} finally {
  rmSync(root, {recursive: true, force: true});
}
