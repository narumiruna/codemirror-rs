// Regenerate utf16_move_by_char.tsv from the repository root with Node 22.15+:
// node crates/view/tests/fixtures/utf16_move_by_char.mjs <local-archives> > crates/view/tests/fixtures/utf16_move_by_char.tsv
import assert from 'node:assert/strict';
import {accessSync, mkdtempSync, rmSync} from 'node:fs';
import {registerHooks} from 'node:module';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const archives = resolve(process.argv[2]);
const root = mkdtempSync(join(tmpdir(), 'utf16-line-walk-'));
try {
    const {pins, install} = pinnedModules(archives, root);
    assert.equal(pins.get('@codemirror/view').version, '6.44.0');
    // Preflight all dependencies to keep the oracle offline.
    for (const name of ['@codemirror/view', '@codemirror/state', '@marijn/find-cluster-break',
        'style-mod', 'crelt', 'w3c-keyname']) {
        const {version} = pins.get(name);
        accessSync(join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`));
    }
    const entry = install('@codemirror/view').url.href;
    const hook = registerHooks({load(url, context, nextLoad) {
        const loaded = nextLoad(url, context);
        return url.split('?')[0] === entry ? {...loaded, source: loaded.source.toString() +
            '\nexport {computeOrder, moveByChar};\n'} : loaded;
    }});
    try {
        const {Text, EditorSelection} = await import(install('@codemirror/state').url.href);
        const [ltr, rtl] = [0, 1];
        const line = (text, dir = ltr, ends = []) => ({text, dir, isolates: ends.map(([from, to, direction]) =>
            ({from, to, direction, inner: []}))});
        const mixed = [line('aבג z'), line('', rtl), line('', ltr), line('aבג z', rtl), line('')];
        const reversed = [line('aבג z', rtl), line('', ltr), line('aבג z')];
        const raw = [line(''), line('a\u0301👩‍🔬🇺🇸\ud800x\udc00\r\nQ'), line('')];
        const split = [line('a😀אב z', ltr, [[1, 2, rtl]]), line('')];
        const clusterCuts = [line('a\u0301', ltr, [[1, 2, rtl]]), line('x👩‍🔬א', ltr, [[3, 4, rtl]])];
        const levelChange = [line('א😀ב', rtl, [[1, 2, ltr], [2, 3, rtl]])];
        const cycle = [line('a😀', rtl, [[1, 2, rtl]])];
        const cases = [
            // start: [head, assoc?, bidiLevel?, goalColumn?, anchor?]
            // answers: unset for one step; otherwise repeat the last answer.
            ['empty-document', [line('', rtl)], [0, 1, 2, 13], true, '1'],
            ['eof-preserves-range', [line('a')], [1, 1, 3, 9, 0], true, '1'],
            ['beginning-preserves-range', [line('a')], [0, -1, 3, 9, 1], false],
            ['mixed-forward', mixed, [0, -1], true, '1'],
            ['mixed-backward', mixed, [14, 1], false, '1'],
            ['rtl-group-forward', reversed, [0, -1], true, '1'],
            ['ltr-group-backward', reversed, [12, 1], false, '1'],
            ['single-to-empty', mixed, [5, 1, 1, 6], true],
            ['single-from-empty', mixed, [7, -1, 1, 6], false],
            ['single-within-run', mixed, [1, 0, 1, 6, 0], true],
            ['reject-break', mixed, [4, 0, 0, 7], true, '10'],
            ['reject-first-must-walk', mixed, [5, 1], true, '0'],
            ['reject-next-line-cluster', mixed, [7, 1], true, '10'],
            ['first-rejected-continue', mixed, [5, 1], true, '0110'],
            ['raw-forward', raw, [0, -1], true, '1'],
            ['raw-backward', raw, [19, 1], false, '1'],
            ['inside-zwj-surrogate', raw, [4, 0, 0, 11], true, '10'],
            ['isolated-halves-forward', split, [0, -1], true, '1'],
            ['isolated-halves-backward', split, [8, 1], false, '1'],
            ['inside-isolated-pair', split, [2, 0], false, '10'],
            ['isolate-cuts-combining-and-zwj', clusterCuts, [0, -1], true, '1'],
            ['same-head-level-change', levelChange, [3, -1, 1], false, '1'],
            ['cycle-single-step', cycle, [0, -1], true],
            ['cycle-rejected-repeat', cycle, [0, -1], true, '110'],
            ['cycle-accepted-repeat', cycle, [0, -1], true, '1', true],
        ];
        const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i).toString(16)).join(' ');
        const tuple = ({head, assoc, bidiLevel, goalColumn, anchor}) =>
            [head, assoc, bidiLevel ?? '-', goalColumn ?? '-', anchor].join(':');
        for (const [id, lines, [head, assoc = 0, level, goal, anchor = head], forward, answers, cyclic] of cases) {
            // The provider supplies an order for each line in its own direction.
            // Use fresh ordering scratch, as in the Rust one-line API.
            const orders = await Promise.all(lines.map(async ({text, dir, isolates}, i) =>
                (await import(`${entry}?case=${id}-${i}`)).computeOrder(text, dir, isolates)));
            const {moveByChar} = await import(`${entry}?walk=${id}`);
            const doc = Text.of(lines.map(({text}) => text));
            assert.ok(head <= doc.length, id);
            const start = EditorSelection.range(anchor, head, goal, level, assoc);
            const visits = [], crossed = [];
            const view = {
                state: {doc},
                textDirectionAt: pos => lines[doc.lineAt(pos).number - 1].dir,
                bidiSpans(line) {
                    visits.push(line.number);
                    return orders[line.number - 1];
                },
            };
            // For this single-line case, verify the caret repeats using the real
            // one-step walk. Bound the grouped call so the oracle cannot hang.
            let limit = 64;
            if (cyclic) {
                const step = cur => moveByChar(view, cur, forward);
                const first = step(start), second = step(first), third = step(second);
                assert.equal(tuple(first), '0:1:2:-:0');
                assert.equal(tuple(second), '1:1:2:-:1');
                assert.equal(tuple(third), tuple(first));
                visits.length = 0;
                limit = 3;
            }
            const overLimit = new Error('moveByChar exceeded the capture limit');
            const check = char => {
                if (crossed.length === limit) throw overLimit;
                const answer = answers[Math.min(crossed.length, answers.length - 1)];
                crossed.push(units(char));
                return answer === '1';
            };
            let result;
            try {
                result = tuple(moveByChar(view, start, forward, answers && (char => {
                    check(char); // View consumes the first cluster unconditionally.
                    return check;
                })));
                assert.ok(!cyclic, id);
            } catch (error) {
                if (!cyclic || error !== overLimit) throw error;
                result = 'cycle';
            }
            const spec = lines.map(({dir, text, isolates}) => [dir, units(text), isolates.map(({from, to, direction}) =>
                [from, to, direction].join(',')).join(' ')].join(':')).join(';');
            console.log([id, spec, tuple(start), Number(forward), answers ?? '-', result,
                visits.join(' '), crossed.length ? crossed.join('|') : '-'].join('\t'));
        }
    } finally {
        hook.deregister();
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
