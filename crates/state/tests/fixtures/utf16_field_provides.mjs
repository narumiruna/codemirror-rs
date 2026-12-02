// node crates/state/tests/fixtures/utf16_field_provides.mjs [archive-root]
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-unit-field-provides.'));
try {
  const {load} = pinnedModules(resolve(process.argv[2] ?? root), root);
  const {Compartment, EditorState, Facet, Prec, StateEffect, StateField} = await load('@codemirror/state');
  const order = Facet.define(), slot = new Compartment();
  const calls = [];
  const f = StateField.define({
    create: state => { calls.push(['create', state.doc.length]); return 1; },
    update: (value, tr) => { calls.push(['field update', value]); return value + +(tr.docChanged); },
    provide: reader => {
      calls.push(['provide']);
      return [order.from(reader, value => `field:${value}`), slot.of(EditorState.lineSeparator.of('::')),
        EditorState.changeFilter.of(tr => {calls.push(['filter', tr.startState.lineBreak]); return true;})];
    }
  });
  const audit = StateField.define({create: () => { calls.push(['audit create']); return 0; },
    update: n => { calls.push(['audit update']); return n; }});
  const defaultInit = f.init(state => { calls.push(['init', state.doc.length]); return 9; });
  const highInit = f.init(state => { calls.push(['high init', state.doc.length]); return 50; });
  const option = order.of('setting'), other = order.of('other');
  const start = [defaultInit, audit, option];
  const high = [Prec.low(defaultInit), audit, option, Prec.high(highInit), other];
  let state = EditorState.create({doc: 'a::\ud800', extensions: start});
  const frame = name => ({name, doc: JSON.stringify(state.doc.toJSON()), sep: state.lineBreak,
    activeSlot: !!slot.get(state), value: state.field(f, false) ?? null, order: state.facet(order), calls: calls.splice(0)});
  console.log(JSON.stringify(frame('create with provided separator')));
  for (const [name, edit, effects] of [
    ['move shared field and provider to high precedence', '::x', [StateEffect.reconfigure.of(high)]],
    ['change a compartment installed by the field', null, [slot.reconfigure(EditorState.lineSeparator.of('|'))]],
    ['remove custom initializer but keep live field and override', '|y', [StateEffect.reconfigure.of([audit, option, f, f])]],
    ['remove field and provided extensions', null, [StateEffect.reconfigure.of([audit, option])]],
    ['append field with default initialization', null, [StateEffect.appendConfig.of(f)]],
  ]) {
    state = state.update({changes: edit == null ? undefined : {from: 0, insert: edit}, effects}).state;
    console.log(JSON.stringify(frame(name)));
  }
} finally {
  rmSync(root, {recursive: true, force: true});
}
