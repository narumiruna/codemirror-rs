// node crates/parity-tests/tests/fixtures/stream_parser_non_word_boundary.mjs <archive-root>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'stream-non-word-boundary.'));
try {
    const {StringStream} = await pinnedModules(resolve(process.argv[2]), root).load('@codemirror/streamparser');
    const probes = ['x🦀a', '🦀a', 'x🦀🦀a', 'x🦀 🦀a', 'ſ🦀K', 'ı🦀', '\ud800x\udc00', ''];
    const standalone = ['d', 'du', 'dgu', 'dyu', 'dgyu', 'dgiv', 'dyiv'];
    const grouped = ['du', 'dgu', 'dyu', 'dgyv', 'div'];
    const captures = ['(\\B)', '(?:(\\B))', '(?=(?<edge>\\B))'];
    const patterns = [
        ['\\B', probes, standalone],
        ['\\b', probes.slice(0, 2), standalone],
        ...captures.map(source => [source, [probes[0], probes[4], '!🦀!'], grouped]),
        ['(?<=(\\B))', [probes[0], 'x𐐀a'], ['du', 'dyv']],
        ['((?i:\\B))', [probes[4]], ['du', 'dyv', 'dgiv']],
        ['(?-i:(?<name>\\B))', [probes[4]], ['div', 'diyu']],
    ];
    for (const [source, cases, flagsList] of patterns) {
        for (const flags of flagsList) {
            for (const text of cases) {
                const stream = new StringStream(text, 4, 2);
                const regex = new RegExp(source, flags);
                const units = value => Array.from({length: value.length}, (_, i) => value.charCodeAt(i));
                const steps = [];
                function record(operation, value) {
                    let result;
                    if (operation === 'setLast') regex.lastIndex = value;
                    if (operation === 'setPos') stream.pos = value;
                    if (operation === 'test') result = regex.test(text);
                    if (operation === 'match') {
                        const match = stream.match(regex, value);
                        result = match === null ? null : regex.global ? match.map(units) : {
                            captures: match.map(units), index: match.index, input: units(match.input),
                            names: Object.entries(match.groups ?? {}).map(([name, capture]) =>
                                [name, capture === undefined ? null : units(capture)]),
                            indices: match.indices ?? null,
                            namedIndices: match.indices?.groups ? Object.entries(match.indices.groups) : null,
                        };
                    }
                    steps.push(result === undefined ? [operation, value] :
                        [operation, value, result, stream.pos, regex.lastIndex]);
                }
                record('match', false);
                for (let index = -1; index <= text.length + 1; index++) {
                    record('setLast', index);
                    record('test');
                    record('setLast', index);
                    record('match', true);
                }
                record('setPos', 2);
                record('setLast', 0);
                record('match', false);
                console.log(JSON.stringify({source, flags, text: units(text), steps}));
            }
        }
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
