// node stream_language_line_limit.mjs <archive-root> > stream_language_line_limit.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(realpathSync(tmpdir()), 'codemirror-stream-language-limit.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {StreamLanguage} = await load('@codemirror/language');
    const {EditorState} = await load('@codemirror/state');
    const cases = [
        ['below threshold', 'x', 9998, 'xy', '\n'],
        ['first token starting beyond 10000', 'x', 10001, 'yzxyz', '\n'],
        ['supplementary units and CRLF', '😀', 5010, 'y', '\r\n'],
        ['unstyled token still stops the line', 'x', 10001, '_yyyyy', '\r\n'],
        ['token that crosses the threshold is retained', 'x', 9998, '#'+ 'x'.repeat(20), '\n'],
        ['one long token from the start of the line', '#x', 6000, 'y', '\r\n'],
        ['resume after a blank line', 'x', 10001, 'yyyyy', '\n\n'],
    ];
    for (const [name, base, count, tail, ending] of cases) {
        const raw = base.repeat(count) + tail + ending + '!';
        const state = EditorState.create({doc: raw});
        let calls = 0;
        const language = StreamLanguage.define({
            startState: () => ({n: 0}),
            blankLine: state => { state.n++; },
            token(stream, state) {
                calls++;
                const [unit] = stream.match(/./u);
                if (unit === '!') return state.n % 2 ? 'string' : 'number';
                state.n++;
                if (unit === '#') {
                    stream.skipToEnd();
                    return 'comment';
                }
                if (unit === '_') return null;
                return unit === 'y' ? 'number' : 'keyword';
            },
        });
        const offsets = new Map([[0, 0]]);
        let units = 0, bytes = 0;
        for (const scalar of raw.match(/\r\n|[\s\S]/gu)) {
            units += scalar === '\r\n' ? 1 : scalar.length;
            offsets.set(units, bytes += Buffer.byteLength(scalar));
        }
        const ranges = [];
        language.parser.parse(state.doc.toString()).iterate({enter({name, from, to}) {
            if (['keyword', 'number', 'comment', 'string'].includes(name)) {
                assert(offsets.has(from) && offsets.has(to));
                ranges.push([name, offsets.get(from), offsets.get(to)]);
            }
        }});
        console.log(JSON.stringify({name, base, count, tail, ending, calls, ranges}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
