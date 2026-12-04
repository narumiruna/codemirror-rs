// node crates/parity-tests/tests/fixtures/stream_parser_legacy_backreference_folding.mjs <archive-root>
// Recorded on Node 26.10.0.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

async function loadStreamParser() {
  const root = mkdtempSync(join(tmpdir(), 'stream-legacy-backreference.'));
  try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    return await load('@codemirror/streamparser');
  } finally {
    rmSync(root, {recursive: true, force: true});
  }
}

const { StringStream } = await loadStreamParser();
const R = String.raw;
const cases = [
  [R`^(s)\1$`, 'diy', '!sſ', [['setPos', 1], ['match']]],
  [R`^(I)\1$`, 'diy', 'Iı'],
  [R`^(\u017f)\1$`, 'diy', 'ſS'],
  [R`^(\u0131)\1$`, 'diy', 'ıI'],
  [R`^(\u017f)\1$`, 'diy', 'ſſ'],
  [R`^(\u0131)\1$`, 'diy', 'ıı'],
  [R`^(k)\1$`, 'diy', 'kK'],
  [R`^(k)\1$`, 'diy', 'kK'],
  [R`^(k)\1$`, 'diy', 'KK'],
  [R`(?<token>\x53)\k<token>+`, 'diy', '🦀sSS!', [
    ['setPos', 2], ['match', false], ['match'], ['match'],
  ]],
  [R`(?<token>s)\k<token>`, 'diy', 'sſ'],
  [R`(s)\1+`, 'dig', 'sſ#SSs#sS', [['setLast', 99], ['match', false], ['match']]],
  [R`(s)\1|\u017f`, 'diy', 'sſ', [
    ['match', false], ['setPos', 1], ['eat'], ['eat'], ['setPos', 1], ['eat'], ['eat'],
  ]],
  [R`^((a))(I)\3{2}$`, 'diy', 'aiIi'],
  [R`^((a))(I)\3{2}$`, 'diy', 'aiIı'],
  [R`^()()()()()()()()()()(s)\11$`, 'diy', 'sſ'],
  [R`^(s)\11$`, 'di', 'S\t'],
  [R`^(s)\\1$`, 'di', 'S\\1'],
  [R`^(s)?\1$`, 'di', ''],
  [R`^\1(s)$`, 'di', 'S'],
  [R`^s(?<=(s)\1)z$`, 'di', 'sz'],
  [R`^(s)(?-i:\1)$`, 'di', 'sS'],
  [R`^(s)\1$`, 'd', 'sS'], // No case folding without i.
  [R`^(s)\1$`, 'diu', 'sſ'],
  [R`^(s)\1$`, 'div', 'sſ'],
  [R`^(s)\1$`, 'diy', 'sS', [['match'], ['match']]],
  [R`^(.)\1$`, 'di', 'sſ'],
  [R`^(.)\1$`, 'di', 'ſS'],
  [R`^(.)\1$`, 'di', 'iı'],
  [R`^(.)\1$`, 'di', 'ıI'],
  [R`^(.)\1$`, 'di', 'kK'],
  [R`^(.)\1$`, 'di', 'Ss'],
  [R`^(.)\1$`, 'di', 'Ii'],
  [R`^(.)\1$`, 'di', 'kK'],
  [R`^(.)\1$`, 'di', 'ſſ'],
  [R`^(.)\1$`, 'di', 'µΜ'],
  [R`^(.)\1$`, 'di', 'ᾀᾈ'],
  [R`^(.)\1$`, 'di', 'ᾈᾀ'],
  [R`^(.)\1$`, 'di', 'ᾀᾀ'],
  [R`^(.)\1$`, 'di', 'ῃῌ'],
  [R`^(.)\1$`, 'diu', 'ᾀᾈ'],
  [R`^(.)\1$`, 'diu', 'sſ'],
  [R`^(.)\1$`, 'div', 'sſ'],
  [R`^(.)\1$`, 'd', 'sS'],
  [R`^(.)\1$`, 'di', '\n\n'],
  [R`^(.)\1$`, 'dis', '\n\n'],
  [R`^(.)\1$`, 'di', '\ud83e\ud83e'],
  [R`^(.)\1$`, 'di', '🦀'],
  [R`^(.)\1$`, 'diu', '🦀🦀'],
  [R`^(.)\1$`, 'di', '🦀🦀'],
  [R`^()(?<token>.)\k<token>+(.)$`, 'diy', '!sSsS', [
    ['setPos', 1], ['match', false], ['match'], ['match'],
  ]],
  [R`^(?<token>.)\k<token>$`, 'diy', 'sſ'],
  [R`^(.)\1+?$`, 'di', 'sSſ'],
  [R`^(.)\1?(\u017f)$`, 'di', 'sſ'],
  [R`^(.)\1{0}(\u017f)$`, 'di', 'sſ'],
  [R`^(.)\1{2}$`, 'di', 'sSs'],
  [R`^(.)\1{2}$`, 'di', 'sSſ'],
  [R`^(.)\1|^(s)(\u017f)`, 'di', 'sſ'],
  [R`^.*(.)\1.*$`, 'di', 'sS-sſ'],
  [R`(.)\1+`, 'dig', 'sſ#SSs#sS', [['setLast', 99], ['match', false], ['match']]],
  [R`^()()()()()()()()()()(.)\11$`, 'di', 'sſ'],
  [R`^()()()()()()()()()()(.)\11$`, 'di', 'sS'],
  [R`^(.)\11$`, 'di', 's\t'],
  [R`^(.)\\1$`, 'di', 's\\1'],
  [R`^(.)?\1$`, 'di', ''],
  [R`^\1(.)$`, 'di', 's'],
  [R`^(?:(.)\1)$`, 'di', 'sſ'],
  [R`^(?:(.)\1)$`, 'di', 'SS'],
  [R`^(?=((.)\2)$)..$`, 'di', 'sſ'],
  [R`^(?=((.)\2)$)..$`, 'di', 'sS'],
  [R`^(?i:(.)\1)$`, 'd', 'iı'],
  [R`^(?i:(.)\1)$`, 'd', 'Ii'],
  [R`^(?-i:(.)\1)$`, 'di', 'sS'],
  [R`^(?:()(?<letter>.)\k<letter>+)$`, 'di', 'ᾀᾀᾈ'],
  [R`^(?:()(?<letter>.)\k<letter>+)$`, 'di', 'ᾀᾀ'],
  [R`^(?:(.)\1){2}$`, 'di', 'sSiı'],
  [R`^(?:(.)\1){2}$`, 'di', 'sSiI'],
  [R`^(?:(s)\1|(?<fallback>..))$`, 'di', 'sſ'],
  [R`^s(?<=(.)\1)z$`, 'di', 'sz'],
  [R`^s(?<!(.)\1)z$`, 'di', 'sz'],
  [R`^([s])\1$`, 'di', 'sſ'],
  [R`^([s])\1$`, 'di', 'sS'],
  [R`^([ᾀᾈ])\1$`, 'di', 'ᾈᾀ'],
  [R`^([^])\1$`, 'di', 'iı'],
  [R`^([\]s])\1$`, 'di', ']]'],
  [R`^([\]s])\1$`, 'di', 'sſ'],
  [R`^(?<letter>[Ii])\k<letter>+?$`, 'di', 'Iiı'],
  [R`^(?i:([Ss])\1)(?-i:([Ii])\2)$`, 'd', 'sSiI'],
  [R`^(?i:([Ss])\1)(?-i:([Ii])\2)$`, 'd', 'sSii'],
  [R`^([ſ])\1|^([Ss])([ſ])`, 'di', 'Sſ'],
  [R`^ᾀ$`, 'di', 'ᾈ'],
  [R`^(ᾀ)\1$`, 'di', 'ᾀᾈ'],
  [R`^(ᾀ)\1$`, 'di', 'ᾈᾈ'],
  [R`^(ᾀ)\1$`, 'di', 'ᾀᾀ'],
  [R`^(ᾈ)\1$`, 'di', 'ᾀᾀ'],
  [R`^(ᾈ)\1$`, 'di', 'ᾈᾈ'],
  [R`^(\u1fa7)\1$`, 'di', 'ᾧᾯ'],
  [R`^(?i:(?<literal>\u1fcc)\k<literal>+)$`, 'd', 'ῌῌῃ'],
  [R`^(?i:(?<literal>\u1fcc)\k<literal>+)$`, 'd', 'ῌῌῌ'],
  [R`^ᾈ(?<=ᾀ)x$`, 'di', 'ᾈx'],
  [R`^(ᾀ)\1$`, 'diu', 'ᾈᾈ'],
  [R`^(.)\1{2,1}$`, 'di', '', null],
  [R`^(?<token>.)\k<other>$`, 'di', '', null],
];

const units = text => text.split('').map(unit => unit.charCodeAt(0));
for (const [source, flags, text, steps = [['match']]] of cases) {
  if (steps === null) {
    assert.throws(() => new RegExp(source, flags), SyntaxError);
    console.log(JSON.stringify({source, flags, text, steps}));
    continue;
  }
  const stream = new StringStream(text, 4, 2);
  const regex = new RegExp(source, flags);
  const trace = steps.map(([op, arg]) => {
    if (op === 'setLast') {
      regex.lastIndex = arg;
      return [op, arg];
    }
    if (op === 'setPos') {
      stream.pos = arg;
      return [op, arg];
    }
    if (op === 'eat') {
      const eaten = stream.eat(regex);
      return [op, null, eaten === undefined ? null : units(eaten), stream.pos, regex.lastIndex];
    }
    if (op !== 'match') throw new Error(`Unknown operation: ${op}`);
    const match = stream.match(regex, arg);
    const result = match === null ? null : regex.global ? match.map(units) : {
      captures: Array.from(match, cap => cap == null ? null : units(cap)),
      index: match.index,
      input: units(match.input),
      names: Object.entries(match.groups ?? {}).map(([name, cap]) => [name, cap == null ? null : units(cap)]),
      indices: match.indices ?? null,
      namedIndices: match.indices?.groups ? Object.entries(match.indices.groups) : null,
    };
    return [op, arg ?? null, result, stream.pos, regex.lastIndex];
  });
  console.log(JSON.stringify({source, flags, text: text.isWellFormed() ? text : units(text), steps: trace}));
}
