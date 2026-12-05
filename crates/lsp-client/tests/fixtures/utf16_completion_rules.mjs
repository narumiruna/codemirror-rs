// node utf16_completion_rules.mjs <offline-archive-root> [--windows]
import assert from 'node:assert/strict';
import {appendFileSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve as resolvePath} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const [archives, platform] = process.argv.slice(2);
assert(archives && (platform === undefined || platform === '--windows'));
const windows = platform === '--windows';
const scratch = mkdtempSync(join(tmpdir(), 'lsp-completion-rules-'));
try {
  const {pins, install, load} = pinnedModules(resolvePath(archives), scratch, {offline: true});
  const client = pins.get('@codemirror/lsp-client');
  const autocomplete = pins.get('@codemirror/autocomplete');
  const {url} = install(autocomplete.name);
  // Export the pin's internals only in the verified scratch copy, without changing them.
  appendFileSync(url, '\nexport { ActiveResult, checkValid, completionState };\n');
  const {EditorState, Text, Transaction} = await load('@codemirror/state');
  const {EditorView} = await load('@codemirror/view');
  Object.defineProperty(globalThis, 'navigator', {
    value: {platform: windows ? 'Win32' : 'Linux'}, configurable: true
  });
  let keydown;
  const original = EditorView.domEventHandlers;
  EditorView.domEventHandlers = function (handlers) {
    if (handlers.keydown?.toString().includes('let commitChars')) keydown = handlers.keydown;
    return original.call(this, handlers);
  };
  const { ActiveResult, CompletionContext, checkValid, completionState, pickedCompletion } = await load('@codemirror/autocomplete');
  const { serverCompletion, serverCompletionSource } = await load('@codemirror/lsp-client');
  EditorView.domEventHandlers = original;
  assert.equal(typeof keydown, 'function');
  const unit = str => Array.from({length: str.length}, (_, i) => str.charCodeAt(i));
  const report = (kind, value) => console.log(JSON.stringify({kind, ...value}, (key, val) => {
    if (key === 'commitCharacters') return val?.map(unit);
    if (['label', 'filterText', 'newText', 'insertText', 'textEditText'].includes(key)) return unit(val);
    return val;
  }));
  const requests = [];
  const uri = 'file:///parity';
  console.log(JSON.stringify({package: `${client.name}@${client.version}`, integrity: client.integrity,
    autocomplete: `${autocomplete.name}@${autocomplete.version}`, autocompleteIntegrity: autocomplete.integrity, uri}));
  function create(doc, point, extensions = []) {
    return EditorState.create({doc, selection: {anchor: point}, extensions});
  }
  async function resolve(reply, state = create('x', 1)) {
    const plugin = {uri, toPosition: character => ({line: 0, character}), client: {
      hasCapability: name => name === 'completionProvider', sync() {},
      request(method) { requests.push(method); assert.equal(method, 'textDocument/completion'); return Promise.resolve(reply); }
    }};
    const view = {plugin: () => plugin, state};
    const result = await serverCompletionSource(new CompletionContext(state, state.selection.main.head, true, view));
    return {result, state};
  }
  const defaults = ['.', '\ud800', '😀', '', 'ab', 'é', 'e\u0301'];
  const override = [';', '\udc00'];
  const sentCommand = {title: 'unused', command: 'probe.neverExecute'};
  const reply = {isIncomplete: true, itemDefaults: {commitCharacters: defaults}, items: [
    {label: 'inherit', command: sentCommand},
    {label: 'override', commitCharacters: override, command: sentCommand},
    {label: 'off', commitCharacters: [], command: sentCommand},
    {label: 'snippet', insertText: '${1:value}$0', insertTextFormat: 2, commitCharacters: ['('], command: sentCommand},
    {label: 'side', additionalTextEdits: [], command: sentCommand}
  ]};
  const beforeCommit = requests.length;
  const {result} = await resolve(reply);
  assert.equal(result.validFor, undefined);
  assert.deepEqual(result.commitCharacters, defaults);
  assert.deepEqual(result.options.map(o => o.commitCharacters ?? null), [null, override, [], ['('], null]);
  assert.equal(result.options.some(o => Object.hasOwn(o, 'command')), false);
  report('commitReply', {reply, defaults: defaults.map(unit), overrides: result.options.map(o => o.commitCharacters?.map(unit) ?? null)});
  function commit(index, event, {disabled = false, readOnly = false} = {}) {
    const base = create('x', 1, [EditorState.readOnly.of(readOnly)]);
    const source = serverCompletionSource, active = new ActiveResult(source, true, 1, result, result.from, result.to);
    const field = {open: {disabled, selected: index, options: result.options.map(completion => ({completion, source}))}, active: [active]};
    const fieldOf = base.field.bind(base);
    base.field = (id, require) => id === completionState ? field : fieldOf(id, require);
    let transaction;
    const consumed = keydown(event, {state: base, dispatch(...specs) {
      assert.equal(transaction, undefined);
      transaction = specs[0] instanceof Transaction ? specs[0] : base.update(...specs);
    }});
    assert.equal(consumed, false);
    const picked = transaction?.annotation(pickedCompletion);
    return {doc: transaction?.newDoc.toString() ?? null, pickedKeys: picked?.commitCharacters?.map(unit) ?? null, picked: !!picked};
  }
  const cases = [
    [0, '.', 'inherit'], [0, '\ud800', 'inherit'], [0, '\udc00', null],
    [0, '', null], [0, '😀', null], [0, 'ab', null], [0, 'é', 'inherit'], [0, 'e\u0301', null], [0, 'e', null],
    [1, '.', null], [1, ';', 'override'], [1, '\udc00', 'override'], [2, '.', null],
    [3, '(', 'value'], [4, '.', 'side'], [-1, '.', null],
    [0, '.', null, {}, {disabled: true}], [0, '.', 'inherit', {}, {readOnly: true}],
    [0, '.', null, {metaKey: true}], [0, '.', null, {ctrlKey: true}],
    [0, '.', windows ? 'inherit' : null, {ctrlKey: true, altKey: true}],
    [0, '.', 'inherit', {altKey: true}]
  ];
  for (const [index, key, expected, modifiers, flags] of cases) {
    const outcome = commit(index, {key, ...modifiers}, flags);
    assert.equal(outcome.doc, expected);
    if (expected !== null) {
      const keys = result.options[index].commitCharacters?.map(unit) ?? null;
      assert.equal(outcome.picked, index !== 4);
      assert.deepEqual(outcome.pickedKeys, keys);
    }
    report('commit', {index, key: unit(key), modifiers, flags, ...outcome});
  }
  assert.deepEqual(requests.slice(beforeCommit), ['textDocument/completion']);
  report('command', {requestsForReplyAndAllPicks: requests.slice(beforeCommit), commandCopied: false});

  const edit = {start: {line: 0, character: 0}, end: {line: 0, character: 1}};
  const items = Array.from({length: 51}, () => ({label: 'word'}));
  items[0] = {label: '!ignored', filterText: '/candidate', textEdit: {range: edit, newText: '${name}'}, textEditText: '?ignored', insertText: '~ignored'};
  items[1] = {label: '@unsampled'};
  items[2] = {label: 'ignore', textEdit: {range: edit, newText: ''}, textEditText: '::name', insertText: '~ignored'};
  items[4] = {label: 'ignore', textEditText: '', insertText: '\ud800name'};
  items[6] = {label: 'ignore', insertText: '😀name'};
  items[8] = {label: ''};
  items[10] = {label: 'éname'};
  items[12] = {label: 'a!word'};
  items[50] = {label: '\\[.*name'};
  const sampled = await resolve({items, isIncomplete: false});
  report('validityReply', {reply: items});
  const queries = [['', true], ['Ascii_019', true], ['${', true], ['${abc', true], ['$abc', false], ['${abc}', false], ['::abc', true], [':abc', false], ['@abc', false], ['!abc', false], ['/abc', false], ['?abc', false], ['~abc', false], ['a!word', false], ['\ud800abc', true], ['\udc00abc', false], ['😀abc', true], ['\ud83dabc', false], ['éabc', true], ['e\u0301abc', false], ['\\[.*abc', true], ['abc\n', false]];
  for (const [text, expected] of queries) {
    const state = create(Text.of([text]), 0);
    const valid = checkValid(sampled.result.validFor, state, 0, text.length);
    assert.equal(valid, expected, JSON.stringify(text));
    report('validFor', {text: unit(text), valid});
  }
  const empty = (await resolve([])).result;
  assert.deepEqual([empty.validFor.test(''), empty.validFor.test('x'), empty.validFor.test('.x')], [true, true, false]);
  const array = (await resolve([{label: 'x', commitCharacters: ['.']}])).result;
  assert.equal(array.commitCharacters, undefined);
  assert.deepEqual(array.options[0].commitCharacters, ['.']);

  const configured = create(Text.of(['|', 'a']), 3, [
    EditorState.lineSeparator.of('::'), serverCompletion({validFor: /\|::[a-z]+/}), serverCompletion({validFor: /./})
  ]);
  const {result: custom} = await resolve([{label: 'word'}], configured);
  const changedConfig = create(Text.of(['|', 'a']), 3, [EditorState.lineSeparator.of('--'), serverCompletion({validFor: /./})]);
  assert.equal(checkValid(custom.validFor, configured, 0, 3), true);
  assert.equal(checkValid(custom.validFor, changedConfig, 0, 3), false);
  assert.equal((await resolve({items: [{label: 'word'}], isIncomplete: true}, configured)).result.validFor, undefined);
  report('configured', {original: true, changedSeparator: false, incomplete: null});

  let current = create('::a', 3);
  const {result: replay} = await resolve({items: [{label: '::answer'}], isIncomplete: false, itemDefaults: {editRange: {start: edit.start, end: {line: 0, character: 3}}}}, current);
  let active = new ActiveResult(serverCompletionSource, true, 0, replay, replay.from, replay.to);
  for (const [insert, backspace, valid] of [['n', false, true], ['', true, true], ['!', false, false]]) {
    const pos = current.selection.main.head;
    const start = backspace ? pos - 1 : pos;
    const tr = current.update({changes: {from: start, to: pos, insert}, selection: {anchor: start + insert.length}, userEvent: backspace ? 'delete.backward' : 'input.type'});
    active = active.updateFor(tr, backspace ? 2 : 5);
    assert.equal(active.hasResult(), valid);
    current = tr.state;
    report('mappedValidity', {text: unit(current.doc.toString()), range: active.hasResult() ? [active.from, active.to] : null, valid});
  }
} finally {
  rmSync(scratch, {recursive: true, force: true});
}
