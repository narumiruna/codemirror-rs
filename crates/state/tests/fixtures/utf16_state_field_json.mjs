// node crates/state/tests/fixtures/utf16_state_field_json.mjs [archive-root]
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-utf16-field-json.'));
try {
  const {load} = pinnedModules(resolve(process.argv[2] ?? root), root);
  const {EditorSelection, EditorState, StateField, Text} = await load('@codemirror/state');
  const wire = value => JSON.stringify(value.toJSON());
  const label = 'text" field';
  for (const [name, keys, active, restoreFields, multiple] of [
    ['decode dependencies on demand before updates', ['tally', label], [label, 'tally'], {[label]: ['\ud800', '\udc00x'], tally: 6}, true],
    ['missing values fall back and unused fields are omitted', [label, 'tally'], ['tally'], {[label]: ['\ud800']}, false],
    ['first name for the same field wins on restore', ['alias', label, 'tally'], ['tally', label], {alias: ['early\ud800'], [label]: ['late'], tally: 3}, false],
    ['JSON without a field leaves the caller initializer active', [label, 'tally'], [label, 'tally'], {tally: 5}, true],
  ]) {
    const calls = [];
    const text = StateField.define({
      create(s) { calls.push(['create text', wire(s.doc), wire(s.selection)]); return Text.of(['\ud800default']); },
      update(v) { return v; },
      toJSON(v, s) { calls.push(['encode text', v.length, wire(s.selection)]); return v.toJSON(); },
      fromJSON(v, s) { calls.push(['decode text', JSON.stringify(v), wire(s.doc), wire(s.selection)]); return Text.of(v); },
    });
    const seenText = s => s.field(text, false)?.length ?? null;
    const tally = StateField.define({
      create(s) { calls.push(['create tally', seenText(s)]); return 17; },
      update(v, tr) { return v + (tr.docChanged ? 1 : 0); },
      toJSON(v, s) { calls.push(['encode tally', v, seenText(s)]); return v; },
      fromJSON(v, s) { calls.push(['decode tally', v, seenText(s)]); return v; },
    });
    const doc = Text.of(['a😀', '\udc00b']);
    const selection = EditorSelection.create([EditorSelection.cursor(1), EditorSelection.range(5, 2)], 1);
    const mapping = Object.fromEntries(keys.map(name => [name, name === 'tally' ? tally : text]));
    const extensions = [
      EditorState.lineSeparator.of('::'), EditorState.allowMultipleSelections.of(multiple),
      ...active.map(name => name === 'tally' ? tally : text.init(s => {
        calls.push(['custom text', wire(s.doc), wire(s.selection)]);
        return Text.of(['custom\udc00']);
      })),
    ];
    const start = EditorState.create({doc, selection, extensions});
    const before = JSON.stringify(start.toJSON(mapping));
    const input = {...start.toJSON(), ...restoreFields, '\ud800': {extra: '\udfff'}};
    const restored = EditorState.fromJSON(input, {extensions}, mapping);
    const after = JSON.stringify(restored.toJSON(mapping));
    const tr = restored.update({changes: {from: 2, insert: '\ud800'}});
    const edited = JSON.stringify(tr.state.toJSON(mapping));
    console.log(JSON.stringify({name, keys, active, multiple, doc: wire(doc), selection: wire(selection),
      input: JSON.stringify(input), before, after, edited, calls}));
  }
} finally {
  rmSync(root, {recursive: true, force: true});
}
