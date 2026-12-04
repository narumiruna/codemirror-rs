// node crates/parity-tests/tests/fixtures/json_viewport_quote_prefix.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3);
const scratch = mkdtempSync(join(tmpdir(), 'cm-json-viewport-quote.'));
try {
  const {load} = pinnedModules(process.argv[2], scratch);
  const {EditorState} = await load('@codemirror/state');
  const {Language, ParseContext, ensureSyntaxTree, syntaxTree, syntaxTreeAvailable} =
    await load('@codemirror/language');
  const {json} = await load('@codemirror/lang-json');
  const {closeBrackets, insertBracket} = await load('@codemirror/autocomplete');
  Date.now = () => 4_000_000;

  const doc = '[' + '0,'.repeat(1501) + '"' + 'a'.repeat(19) + '  ' + 'b'.repeat(23) + '"]';
  const opener = doc.indexOf('"');
  const cutoff = opener + 6;

  for (const head of [opener, doc.indexOf('  ') + 1]) {
    let state = EditorState.create({doc, selection: {anchor: head}, extensions: [json(), closeBrackets()]});
    const capture = () => {
      const tree = syntaxTree(state);
      const token = tree.resolve(opener + 1, 0);
      const tr = insertBracket(state, '"');
      const changes = [];
      tr?.changes.iterChanges((from, to, _a, _b, insert) => changes.push([from, to, insert.toString()]));
      return {
        treeEnd: tree.length,
        string: token.name === 'String' ? [token.from, token.to] : null,
        available: [cutoff, cutoff + 1, doc.length].map(to => syntaxTreeAvailable(state, to)),
        quote: tr ? [changes, tr.newSelection.main.head] : null,
      };
    };
    const before = capture();
    assert.equal(before.string, null);
    assert(ensureSyntaxTree(state, cutoff, 100));
    const staged = capture();
    assert.deepEqual(staged.quote, before.quote);
    assert.equal(staged.string, null);

    state = state.update({}).state;
    const partial = capture();
    assert.deepEqual(partial.available, [true, false, false]);
    assert(partial.string[1] > cutoff);
    assert(ensureSyntaxTree(state, doc.length, 100));
    state = state.update({}).state;
    const full = capture();
    assert.deepEqual(full.available, [true, true, true]);
    assert.deepEqual(partial.quote, full.quote);
    console.log(JSON.stringify({doc, opener, cutoff, head, before, staged, partial, full}));
  }

  const unitDoc = '[""]';
  const support = json();
  const initial = EditorState.create({doc: unitDoc, selection: {anchor: 1}, extensions: [support, closeBrackets()]});
  const context = ParseContext.create(support.language.parser, initial, {from: 0, to: 0});
  assert(context.work(100, 2));
  const LanguageState = initial.field(Language.state).constructor;
  const state = initial.update({effects: Language.setState.of(new LanguageState(context))}).state;
  const token = syntaxTree(state).resolve(2, 0);
  const tr = insertBracket(state, '"');
  assert.equal(token.name, 'String');
  assert(!syntaxTreeAvailable(state, 3));
  assert(tr);
  console.log(JSON.stringify({unit: true, doc: unitDoc, string: [token.from, token.to],
    changes: JSON.stringify(tr.changes.toJSON()), head: tr.newSelection.main.head}));
} finally {
  rmSync(scratch, {recursive: true, force: true});
}
