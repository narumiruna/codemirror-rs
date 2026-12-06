// node --stack-size=4096 crates/syntax/tests/fixtures/cold_json.mjs <local-archive-root> [--rows|--staged|--ranged]
// The default emits cold fixture digests. --rows emits exact comparable rows.
// --staged emits the exact prefix, tape, layout, and compatible named rows at cutoffs.
// --ranged emits named row digests for parses with excluded input gaps.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert(process.argv[2], 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'cold-json-oracle-'));
try {
  const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
  const {Tree, TreeBuffer, NodeProp} = await load('@lezer/common');
  const {parser} = await load('@lezer/json');
  let tape;
  const build = Tree.build;
  Tree.build = function (options) {
    const cursor = options.buffer.fork();
    tape = [];
    for (; cursor.pos > 0; cursor.next()) tape.push([cursor.id, cursor.start, cursor.end, cursor.size]);
    tape.reverse();
    return build.call(this, options);
  };

  function hash(rows) {
    let hash = 2166136261;
    for (const row of rows) for (const n of row) hash = Math.imul(hash ^ n, 16777619);
    return (hash >>> 0).toString(16).padStart(8, '0');
  }
  function wrap(n, inside) { return '['.repeat(n) + inside + ']'.repeat(n); }
  function token(width) {
    return '"' + 'é😀'.repeat(Math.floor((width - 2) / 3)) + 'x'.repeat((width - 2) % 3) + '"';
  }
  let cases = [
    ['shallow', '\r \t{"name":"😀","x":[0,"é😀",null,true,false,{},[]]}  \r'],
    ['lone-surrogate', '["\ud800"]'],
    ['wide-shallow', '{"x":[' + '0,"é😀",'.repeat(15498) + 'null]}    '],
    ['balanced', '{"x":[' + ('[0,true,"x"],'.repeat(250) + ' '.repeat(1040)).repeat(11) + 'null]}'],
    ['nested-mixed', '['.repeat(2499) + '{"x":[1,2,{"y":[' + token(1025) + ',true,[],4]}],"z":null}' + ']'.repeat(2499)],
    ['long-gap-before', wrap(2503, ' '.repeat(1100) + '0')],
    ['long-gap-after', wrap(2503, '0' + ' '.repeat(1100))],
    ['long-gap-outside', wrap(2503, token(1037)) + ' '.repeat(1100)],
    ['rebound-live-eof', wrap(2503, token(1021)) + '   '],
    ['rebound-checkpoint-eof', '[0,' + wrap(2503, token(1021)) + ']   '],
    ['invalid-layout', wrap(2502, '[[0' + ' '.repeat(1100) + ']' + ' '.repeat(1100) + ']')],
    ['missing', '[0,]'],
    ['astral-error', '[0,😀1,2]'],
    ['unterminated', wrap(2503, '"not closed')],
    ['over-depth', wrap(2801, '0')],
  ];
  for (const depth of [2501, 2502, 2503, 2504]) {
    for (const width of [542, 1020, 1021, 1022, 1023, 1037]) cases.push([`array-${depth}-${width}`, wrap(depth, token(width))]);
  }
  for (const width of [65535, 65536, 65537]) cases.push([`wrap-word-${width}`, wrap(2503, token(width))]);

  function physical(tree) {
    let rows = [], stack = [[tree, 0, 0]];
    while (stack.length) {
      const [item, at, depth] = stack.pop();
      if (item instanceof TreeBuffer) {
        rows.push([1, depth, at, item.length, item.buffer.length, ...item.buffer]);
      } else {
        rows.push([0, depth, at, item.length, item.type.id, item.children.length, item.prop(NodeProp.lookAhead) ?? 0]);
        for (let i = item.children.length - 1; i >= 0; i--) stack.push([item.children[i], at + item.positions[i], depth + 1]);
      }
    }
    return rows;
  }
  function named(tree) {
    let rows = [], stack = [[tree.topNode, 0]];
    while (stack.length) {
      const [node, depth] = stack.pop();
      const kids = [];
      for (let ch = node.firstChild; ch; ch = ch.nextSibling) kids.push([ch, depth + 1]);
      rows.push([depth, node.type.id, node.from, node.to, kids.length]);
      for (let i = kids.length - 1; i >= 0; i--) stack.push(kids[i]);
    }
    return rows;
  }
  cases.push(['shifted-gap', ' '.repeat(65536 - 3605) + cases.find(([name]) => name === 'invalid-layout')[1]]);

  // These packed layouts do not preserve native geometry. Retain the pinned
  // tape and physical rows, but compare their named output to native instead.
  const fallback = new Set(['invalid-layout', 'long-gap-after', 'shifted-gap', 'wrap-word-65536', 'wrap-word-65537']);
  function stagedRows(name, prefix) {
    const source = prefix + '  ';
    const cutoff = prefix.length - 1;
    const units = Array.from({length: prefix.length}, (_, i) => prefix.charCodeAt(i).toString(16).padStart(4, '0')).join('');
    for (const strict of [false, true]) {
      const id = `${name}-${+strict}`;
      const job = parser.configure({strict}).startParse(source);
      job.stopAt(cutoff);
      let tree;
      while (!(tree = job.advance())) {}
      console.log(`prefix\t${id}\t${cutoff}\t${tree.length}\t${source.length}`);
      console.log(`input\t${id}\t${units}`);
      const rows = [['tape', tape], ['layout', physical(tree)]];
      if (!fallback.has(name)) rows.push(['named', named(tree)]);
      for (const [kind, data] of rows) {
        for (const row of data) console.log(`row\t${id}\t${kind}\t${row.join(',')}`);
      }
    }
  }

  if (process.argv.includes('--ranged')) {
    const text = wrap(2503, token(1021));
    for (const [seam, gap] of [[2, 3], [2503, 3], [2506, 5], [text.length - 3, 17]]) {
      const input = '!!!' + text.slice(0, seam) + '#'.repeat(gap) + text.slice(seam) + '???';
      const ranges = [{from: 3, to: 3 + seam}, {from: 3 + seam + gap, to: input.length - 3}];
      for (const strict of [true, false]) {
        const configured = parser.configure({strict});
        const tree = configured.parse(input, undefined, ranges);
        const rows = named(tree);
        const job = configured.startParse(input, undefined, ranges);
        job.stopAt(ranges[0].from + tree.length - 1);
        let staged;
        while (!(staged = job.advance())) {}
        assert.equal(staged.length, tree.length);
        assert.deepEqual(named(staged), rows);
        console.log([seam, gap, +strict, tree.length, rows.length, hash(rows)].join('\t'));
      }
    }
  }
  const staged = process.argv.includes('--staged');
  const selected = staged
    ? ['array-2503-1021', 'wrap-word-65536', 'long-gap-after'].map(name => cases.find(([key]) => key === name))
    : process.argv.includes('--ranged') ? [] : cases;
  for (const [name, text] of selected) {
    if (staged) {
      stagedRows(name, text);
      continue;
    }
    try {
      const tree = parser.configure({strict:true}).parse(text);
      const layout = physical(tree);
      const malformed = layout.some(row => {
        if (row[0] !== 1) return false;
        for (let i = 5; i < row.length; i += 4) {
          if (row[i] >= parser.nodeSet.types.length) return true;
        }
        return false;
      });
      const rows = malformed ? [] : named(tree);
      if (process.argv.includes('--rows')) {
        for (const [kind, data] of [['tape', tape], ['layout', layout], ['named', rows]]) {
          if (kind === 'named' && fallback.has(name)) continue;
          for (const row of data) console.log(`row\t${name}\t${kind}\t${row.join(',')}`);
        }
      } else {
        console.log([name, text.length, malformed ? 'invalid-layout' : rows.length, hash(rows), layout.length, hash(layout), tape.length, hash(tape)].join('\t'));
      }
    } catch (e) {
      const m = /^No parse at (\d+)$/.exec(e.message);
      if (!m) throw e;
      if (!process.argv.includes('--rows')) console.log([name, text.length, 'error', m[1]].join('\t'));
    }
  }
} finally {
  rmSync(scratch, {recursive: true, force: true});
}
