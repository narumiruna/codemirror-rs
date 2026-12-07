// node crates/parity-tests/tests/fixtures/search_utf16_regexp_options.mjs [archive-root]
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-utf16-regexp-options.'));
try {
  const {load} = pinnedModules(resolve(process.argv[2] ?? root), root);
  const {EditorSelection, EditorState, Text, Transaction} = await load('@codemirror/state');
  const {EditorView} = await load('@codemirror/view');
  const {findNext, findPrevious, replaceNext, replaceAll, search, SearchQuery, selectMatches, setSearchQuery} = await load('@codemirror/search');
  const commands = {findNext, findPrevious, replaceNext, replaceAll, selectMatches};
  const reveal = EditorView.scrollIntoView(0).type;
  const units = str => Array.from({length: str.length}, (_, at) => str.charCodeAt(at));
  const range = ({anchor, head, assoc}) => [anchor, head, assoc];
  const show = selection => selection ? {main: selection.mainIndex, ranges: selection.ranges.map(range)} : null;
  for (const spec of [
    {name: 'exclude word interiors with a selected language rule', lines: ['xA A A😀 A. A-'], pattern: '(a)', action: 'selectMatches',
      caseInsensitive: true, wholeWord: true, extra: '\ud83d.', selection: [1, 1], reject: [3]},
    {name: 'find wraps after a test rejects the tail match', lines: ['a aX a'], pattern: 'a', action: 'findNext', selection: [5, 5],
      wholeWord: true, extra: '', reject: [5]},
    {name: 'reverse retries the window with the same positional rule', lines: ['X X'], pad: 9999, pattern: 'X', action: 'findPrevious', selection: [10002, 10002],
      wholeWord: true, extra: '', reject: []},
    {name: 'replace the precise hit and validate the following hit in the original state', lines: ['a xa a! a'], pattern: '(a)',
      action: 'replaceNext', selection: [1, 0], replacement: '$1\ud800X', wholeWord: true, extra: '', reject: [5]},
    {name: 'reject a non-overlapping match without retrying its interior', lines: ['banana'], pattern: 'ana', action: 'replaceAll', reject: [1], replacement: '$&!'},
    {name: 'multiline regex rejection advances and preserves capture units', lines: ['\ud800 ', 'match Y', 'match Z'], pattern: '(?<=\\n)(match)',
      action: 'replaceAll', wholeWord: true, reject: [3], replacement: '$1::$&', separator: '::'},
    {name: 'read-only regex checks neither word rule nor candidate test', lines: ['😀'], pattern: '.', action: 'replaceAll',
      readOnly: true, wholeWord: true, extra: '\ud83d', reject: []},
    {name: 'linewise query retains prefix and drops clipped suffix', lines: ['xAX'], pattern: 'A', action: 'cursor',
      from: 1, to: 2, wholeWord: true, reject: []},
    {name: 'linewise query treats the right cut as the end of its input', lines: [' AX'], pattern: 'A', action: 'cursor',
      from: 1, to: 2, wholeWord: true, reject: []},
    {name: 'empty matches bypass word checks but not custom tests', lines: ['aba', 'bab'], pattern: '(?=b)', action: 'selectMatches',
      wholeWord: true, reject: [1]},
    {name: 'empty line-ending matches advance after test rejection', lines: ['x', '', 'y'], pattern: '$', action: 'cursor',
      wholeWord: true, reject: [1]},
    {name: 'multiline empty matches advance after filtering around a pair', lines: ['😀', '\udc00a'], pattern: '()|(\\n)', action: 'cursor',
      wholeWord: true, reject: [2, 3]},
    {name: 'lone surrogate is passed to the candidate test unchanged', lines: ['😀', '\udc00z\ud800'], pattern: '\\p{Surrogate}', action: 'cursor',
      from: 0, to: 5, wholeWord: true, extra: '\udc00', reject: []},
    ...['cursor', 'selectMatches', 'findNext', 'findPrevious', 'replaceNext', 'replaceAll'].map(action => ({
      name: 'VM named copy with accepted and rejected whole words: ' + action, action,
      lines: ['Kk abAb xxxx xabcabc. abcabc \ud800\ud800'], selection: [3, 7], caseInsensitive: true,
      pattern: String.raw`(?<p>.+?)\k<p>`, replacement: '$<p>:$1:$&', wholeWord: true, reject: [22],
    })),
    {name: 'VM captures a stored LF for replacement', action: 'replaceAll', lines: ['a', 'a', 'b'],
      pattern: String.raw`(a\s+)\1`, replacement: '$1::$1', separator: '::'},
  ]) {
    const {action, lines, pattern, pad = 0, caseInsensitive = false, wholeWord = false, extra,
      selection = [0, 0], readOnly = false, replacement = '', separator = '', reject} = spec;
    const contents = lines.slice();
    contents[contents.length - 1] += 'x'.repeat(pad);
    const doc = Text.of(contents), {from = 0, to = doc.length} = spec;
    const calls = [];
    const extensions = [search(), EditorState.readOnly.of(readOnly), EditorState.allowMultipleSelections.of(true)];
    if (separator) extensions.push(EditorState.lineSeparator.of(separator));
    if (extra !== undefined) extensions.push(EditorState.languageData.of((_, at, side) => {
      calls.push(['word', at, side]);
      return at === selection[1] ? [{wordChars: extra}] : [];
    }));
    let state = EditorState.create({doc, selection: EditorSelection.single(...selection), extensions});
    const query = new SearchQuery({search: pattern, replace: replacement, regexp: true, caseSensitive: !caseInsensitive, wholeWord,
      test: reject && ((match, start, from, to) => {
        calls.push(['test', units(match), from, to, start.selection.main.head, start.doc.length]);
        return !reject.includes(from);
      })});
    assert.ok(query.valid, spec.name);
    state = state.update({effects: setSearchQuery.of(query)}).state;
    let result = null;
    if (action === 'cursor') {
      const cursor = query.getCursor(state, from, to);
      result = [];
      while (!cursor.next().done) {
        const {from, to, match} = cursor.value;
        result.push([from, to, units(match[0])]);
      }
    } else {
      let transaction;
      const handled = commands[action]({state, plugin() { return null; }, dispatch(spec) {
        transaction = state.update(spec);
      }});
      assert.equal(handled, !!transaction, spec.name);
      if (transaction) {
        const tr = transaction;
        const scroll = tr.effects.find(effect => effect.is(reveal));
        result = {
          changes: JSON.stringify(tr.changes.toJSON()), inverse: JSON.stringify(tr.changes.invert(doc).toJSON()),
          selection: show(tr.selection), doc: JSON.stringify(tr.newDoc.toJSON()),
          scroll: scroll ? range(scroll.value.range) : null, event: tr.annotation(Transaction.userEvent),
        };
      }
    }
    console.log(JSON.stringify({name: spec.name, action, lines: lines.map(units), pad, pattern: units(pattern), caseInsensitive,
      wholeWord, extra: extra === undefined ? undefined : units(extra), selection, readOnly,
      replacement: units(replacement), separator: units(separator), from, to, reject, result, calls}));
  }
} finally {
  rmSync(root, {recursive: true, force: true});
}
