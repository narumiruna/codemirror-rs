// Regenerate utf16_bidi.tsv from the repository root with Node 22.15+:
// node crates/view/tests/fixtures/utf16_bidi.mjs <local-archives> > crates/view/tests/fixtures/utf16_bidi.tsv
import assert from 'node:assert/strict';
import {accessSync, mkdtempSync, rmSync} from 'node:fs';
import {registerHooks} from 'node:module';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

// Pass --motion to regenerate utf16_bidi_motion.tsv instead.
const archives = resolve(process.argv[2]);
const captureMotion = process.argv[3] === '--motion';
const root = mkdtempSync(join(tmpdir(), 'utf16-bidi-'));
try {
    const {pins, install} = pinnedModules(archives, root);
    assert.equal(pins.get('@codemirror/view').version, '6.44.0');
    // Preflight the full dependency closure so pinnedModules cannot download anything.
    for (const name of ['@codemirror/view', '@codemirror/state', '@marijn/find-cluster-break',
        'style-mod', 'crelt', 'w3c-keyname']) {
        const {version} = pins.get(name);
        accessSync(join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`));
    }
    const view = install('@codemirror/view').url.href;
    const hook = registerHooks({
        load(url, context, nextLoad) {
            const loaded = nextLoad(url, context);
            if (url.split('?')[0] === view) {
                return {...loaded, source: loaded.source.toString() + '\nexport {computeOrder, resolveIsolates, moveVisually, movedOver};\n'};
            }
            return loaded;
        },
    });
    try {
        const {Direction: {LTR, RTL}} = await import(view);
        const {EditorSelection} = await import(install('@codemirror/state').url.href);
        const iso = (from, to, direction, inner = []) => ({from, to, direction, inner});
        const cases = [
            ['empty-ltr', '', LTR],
            ['empty-rtl', '', RTL],
            ['mixed-no-isolates', 'א😀ب 1,٢$', LTR],
            ['raw-rtl', '\ud800 א\udc00 ع٢ 😀!\r\n', RTL],
            ['supplementary-default-l', '𞤀𐤀', RTL],
            ['end-at-interior', 'a😀אב z', LTR, [iso(1, 2, RTL)]],
            ['start-at-interior', 'a😀אב z', LTR, [iso(2, 5, RTL)]],
            ['both-ends-at-interiors', 'a😀אב💩z', RTL, [iso(2, 6, RTL)]],
            ['adjacent-halves-ltr', 'א😀ב', LTR, [iso(1, 2, LTR), iso(2, 3, RTL)]],
            ['adjacent-halves-rtl', 'א😀ב', RTL, [iso(1, 2, LTR), iso(2, 3, RTL)]],
            ['nested-interior', '😀אב', RTL, [iso(0, 4, LTR, [iso(1, 2, RTL)])]],
            ['auto-low-is-l', 'a😀אב z', LTR, [iso(2, 5, null)]],
            ['auto-skip-high', 'a😀אב z', LTR, [iso(1, 5, null, [iso(1, 2, RTL)])]],
            ['auto-skip-whole-pair', 'a😀אב z', LTR, [iso(1, 5, null, [iso(1, 3, RTL)])]],
            ['auto-default-l', 'אב (12.) גד', RTL, [iso(3, 8, null)]],
            ['isolate-after-arabic-number', 'a ع1אבג2 x', LTR, [iso(4, 6, LTR)]],
            ['brackets-cross-isolate', 'x אב (😀 גד) ה v', LTR, [iso(6, 8, LTR)]],
            ['adjacent-isolates-across-neutrals', 'א.😀.ב', LTR, [iso(2, 3, LTR), iso(3, 4, LTR)]],
            ['neutral-backfill-surrogates', 'א.😀1', LTR, [iso(2, 3, LTR), iso(3, 4, LTR)]],
            ['visual-clusters', 'a\u0301👩‍🔬🇺🇸\ud800', LTR],
            ...[63, 64].map(n => [`bracket-budget-${n}`, 'א' + '['.repeat(n) + 'ב' + ']'.repeat(n) + 'x', LTR]),
        ];
        const tuple = ({from, to, level}) => `${from}:${to}:${level}`;
        const flatten = (isolates, depth = 0) => isolates.flatMap(({from, to, direction, inner}) =>
            [`${depth}:${from}:${to}:${direction ?? '-'}`, ...flatten(inner, depth + 1)]);
        for (const [id, text, dir, isolates = []] of cases) {
            // Use a fresh module per line. Upstream reuses a global types array.
            const mod = await import(`${view}?case=${id}`);
            if (captureMotion && text.length > 30) continue;
            const order = mod.computeOrder(text, dir, mod.resolveIsolates(text, structuredClone(isolates)));
            const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i).toString(16)).join(' ');
            if (!captureMotion) {
                console.log([id, dir, units(text), flatten(isolates).join(' '), order.map(tuple).join(' ')].join('\t'));
                continue;
            }
            const from = 13, line = {text, from, to: from + text.length, length: text.length};
            for (let pos = 0; pos <= text.length; pos++) for (const assoc of [-1, 0, 1]) {
                for (const level of [undefined, 1]) for (const forward of [false, true]) {
                    const result = mod.moveVisually(line, order, dir, EditorSelection.cursor(from + pos, assoc, level), forward);
                    console.log([id, pos, assoc, level ?? '-', Number(forward),
                        result ? `${result.head}:${result.assoc}:${result.bidiLevel ?? '-'}` : '-',
                        result && units(mod.movedOver) || '-'].join('\t'));
                }
            }
        }
        // Only EditorView applies the length limit; computeOrder does not.
        for (const [suffix, expected] of [['אב', ['0:4094:2', '4094:4096:1']], ['אבג', ['0:4097:0']]]) {
            const {EditorView} = await import(`${view}?cap=${suffix.length}`);
            const text = '😀'.repeat(2047) + suffix;
            const editor = {state: {facet: () => []}, textDirectionAt: () => RTL, bidiCache: []};
            const line = {text, from: 0, to: text.length, length: text.length};
            assert.deepEqual(EditorView.prototype.bidiSpans.call(editor, line).map(tuple), expected);
        }
    } finally {
        hook.deregister();
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
