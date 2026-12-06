// node crates/parity-tests/tests/fixtures/stream_parser_composed_non_word_boundary.mjs <archive-root>
// Node 26.10.0; @codemirror/streamparser 6.0.0 verified by pinnedModules.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const r = String.raw;
const general = ['du', 'dgu', 'dyu', 'dgyv', 'dgv', 'dyv'];
const root = mkdtempSync(join(tmpdir(), 'stream-composed-boundary.'));
try {
    const {StringStream} = await pinnedModules(resolve(process.argv[2]), root).load('@codemirror/streamparser');
    const cases = [
        [r`(?<gap>\B)(?<right>.)?|(?<letter>a)`, ['x🦀a', 'a🦀!', 'x🦀a x𐐀a'], general],
        [r`(\B)(.?)`, ['x🦀a', '!🦀!', '🦀z', '\ud800!\udc00', '😀😃', ''], general],
        [r`\B(?!(?<right>.))(?<!(?<left>.))`, ['x🦀a', '!🦀!', 'x🦀\n'], general],
        [r`(?<=(?<left>\B)(.?))(?=(?<right>\B)(.?))`, ['x🦀a', '🦀!'], general],
        [r`\B(?:(.?)$|(.?))`, ['x🦀a', 'x🦀', '🦀!'], general],
        [r`(?:\B(?=.)|(?<gap>\B))(?![a-z])`, ['x🦀a', '!🦀!'], general],
        [r`(?:(?<gap>\B)|(?<word>[a-z]+))`, ['ax🦀bb', '!🦀!'], general],
        [r`\B\B(?:^|$|(?<middle>\B))`, ['x🦀a', '!🦀!', '🦀'], general],
        [r`(?:(?<gap>\B)){2}(?:(\b))?`, ['x🦀a', '!🦀!'], general],
        [r`(?<=(?<head>..))\B(?![x])`, ['x🦀!', 'x🦀a', 'xx🦀!'], general],
        [r`(?<!(?:[a-z]|\d))(?<gap>\B)(?!\w)`, ['x🦀a', '\ud800!\udc00'], ['dgu', 'dgyv', 'dyv']],
        [r`(?i:(?<gap>\B)(.?))(?!\b)`, ['ſ🦀K', 'ı🦀ſ'], ['dgu', 'dyu', 'div', 'dgiv', 'diyv']],
        [r`(?-i:(?<gap>\B)(.?))`, ['ſ🦀K', 'I𐐀ı'], ['dgiu', 'diyu', 'diyv']],
        [r`(?s:(?<gap>\B)(.?))|(?m:^(?<start>!))`, ['x🦀a\n!', '🦀\n\n'], ['dgu', 'dyu', 'dgv', 'dyv']],
        [r`(?<gap>\B)(?<rest>.*?)(?=a|$)`, ['!🦀a', 'x🦀a', 'x🦀\r\u2028'], ['du', 'dgu', 'dyu', 'dgsu', 'dysv']],
        [r`(?<gap>\B)|(?<dot>[\x2e])|\.`, ['x🦀.', 'x🦀a'], ['dgu', 'dyu', 'dgv', 'dyv']],
        [r`\B(?=.)`, ['x🦀a', '!🦀!'], ['dgu', 'dyu', 'dgv', 'dyv']],
        [r`\B[\uDC00-\uDFFF]`, ['x🦀a', '!\udd80!'], ['dgu', 'dyv']],
        [r`\B\p{Surrogate}`, ['x🦀a', '!\ud83e!'], ['dgu', 'dyv']],
        [r`\B(?<pair>🦀)`, ['x🦀a', '!🦀!'], ['dgu', 'dyv']],
        [r`(?<whole>.)`, ['x🦀a', 'x\ud800a'], ['dgu', 'dyu', 'dgyv']],
        [r`\b`, ['x🦀a'], ['dgu', 'dyv']],
        [r`\\B.?`, ['x🦀a', '\\B🦀'], ['dgu', 'dyv']],
        [r`(\B)(.?)`, ['x🦀a', '\ud800!\udc00'], ['d', 'dg', 'dy', 'dgy']],
    ];
    const units = value => value === undefined ? null :
        Array.from({length: value.length}, (_, i) => value.charCodeAt(i));
    for (const [source, texts, flagsList] of cases) {
        for (const flags of flagsList) {
            for (const text of texts) {
                const stream = new StringStream(text, 4, 2);
                const regex = new RegExp(source, flags);
                const steps = [];
                function check(operation, pos, last, consume) {
                    stream.pos = pos;
                    regex.lastIndex = last;
                    steps.push(['setPos', pos], ['setLast', last]);
                    const value = operation === 'test' ? regex.test(text) : stream.match(regex, consume);
                    const result = operation === 'test' || value === null ? value : regex.global ? value.map(units) : {
                        captures: value.map(units), index: value.index, input: units(value.input),
                        names: Object.entries(value.groups ?? {}).map(([name, capture]) => [name, units(capture)]),
                        indices: value.indices ?? null,
                        namedIndices: value.indices?.groups ? Object.entries(value.indices.groups) : null,
                    };
                    steps.push([operation, consume, result, stream.pos, regex.lastIndex]);
                }
                check('match', 0, -1, false);
                const interior = text.search(/[\ud800-\udbff][\udc00-\udfff]/) + 1;
                if (interior > 0) {
                    check('test', 0, interior - 1);
                    check('test', 0, interior);
                    check('test', 0, interior + 1);
                    check('match', 0, interior, true);
                    check('match', interior, 0, true);
                }
                check('match', 0, text.length + 1, true);
                console.log(JSON.stringify({source, flags, text: units(text), steps}));
            }
        }
    }
    // StringStream hides nonzero indices, but the regex still captures at the
    // interior. Pin the raw indices checked by the Rust unit test as well.
    for (const flags of ['dyu', 'dyv']) {
        const regex = new RegExp(r`(?<=(?<left>\B))(?<right>.)?(?=(?<end>\B))`, flags);
        regex.lastIndex = 2;
        const match = regex.exec('x🦀a');
        assert.deepEqual([...match.indices], [[2, 2], [2, 2], undefined, [2, 2]]);
        assert.deepEqual({...match.indices.groups}, {left: [2, 2], right: undefined, end: [2, 2]});
        assert.equal(regex.lastIndex, 2);
    }
    for (const flags of ['du', 'dv', 'diyu', 'diyv']) {
        for (const source of [r`\B+.`, r`\B.{3,2}`, r`\B\1.`]) {
            assert.throws(() => new RegExp(source, flags), SyntaxError);
            console.log(JSON.stringify({source, flags}));
        }
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
