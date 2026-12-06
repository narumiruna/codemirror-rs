// node crates/state/tests/fixtures/utf16_state_field_names.mjs [archive-root]
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-utf16-field-names.'));
try {
  const {load} = pinnedModules(resolve(process.argv[2] ?? root), root);
  const {EditorSelection, EditorState, StateEffect, StateField} = await load('@codemirror/state');
  const units = s => s.split('').map(ch => ch.charCodeAt(0));
  const keys = ['\ud83d', '\ude00', '😀', '\ufffd', '\udfff'];
  const append = StateEffect.define();
  const fields = keys.map((_, index) => StateField.define({
    create: () => 'default',
    update(value, tr) {
      for (const effect of tr.effects) {
        if (effect.is(append) && effect.value[0] === index) value = (value ?? '') + effect.value[1];
      }
      return value;
    },
    toJSON: value => value,
    fromJSON: value => value,
  }));
  const mapping = Object.fromEntries(keys.map((key, index) => [key, fields[index]]));
  const extensions = fields.map((field, index) => field.init(() => `caller${index}`));
  const start = EditorState.create({doc: 'a😀', selection: EditorSelection.single(2), extensions});
  const wire = state => JSON.stringify(state.toJSON(mapping));
  // Repeat keys with equivalent escapes. Only the last own value is restored.
  const input = JSON.stringify({...start.toJSON(), '😀': 'old pair', '\ude00': null,
    '\ud83d': 'old high', '\ufffd': 'replacement', '\ud802': {'\ud803': '\udfff'}}).slice(0, -1)
    + String.raw`,"\uD83D\uDE00":"pair","\uD83D":"high\udc00"}`;
  const restored = EditorState.fromJSON(JSON.parse(input), {extensions}, mapping);
  const additions = [[0, '!'], [1, '\ud800'], [2, '?']];
  const edited = restored.update({effects: additions.map(value => append.of(value))}).state;
  console.log(JSON.stringify({
    keys: keys.map(units), input, before: wire(start), restored: wire(restored), edited: wire(edited),
    effects: additions.map(([index, suffix]) => [index, units(suffix)]),
  }));
} finally {
  rmSync(root, {recursive: true, force: true});
}
