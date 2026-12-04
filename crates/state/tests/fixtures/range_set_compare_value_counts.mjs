// From the repository root, regenerate the JSONL with:
// node crates/state/tests/fixtures/range_set_compare_value_counts.mjs ARCHIVE_ROOT
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'range-set-compare-value-counts-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const {ChangeSet, RangeSet, RangeSetBuilder, RangeValue} = await load('@codemirror/state');
    const length = '😀x'.length;
    for (const [point, extra, min] of [
        [false, true, -1],
        [true, true, -1],
        [true, false, -1],
        [true, true, 1],
    ]) {
        const compare = [];
        class Marker extends RangeValue {
            constructor(name, kind, startSide, endSide, point = false) {
                super();
                Object.assign(this, {name, kind, startSide, endSide, point});
            }
            eq(other) {
                compare.push(['eq', this.name, other.name]);
                return this.kind === other.kind;
            }
        }
        const builder = new RangeSetBuilder();
        builder.add(0, 2, new Marker('original', 'mark', 0, 1));
        if (point) builder.add(1, 2, new Marker('point', 'point', -1, 0, true));
        const old = builder.finish();
        const add = [new Marker('replacement', 'mark', 0, 1).range(0, 2)];
        if (extra) add.push(new Marker('extra', 'extra', 0, 0).range(0, 3));
        const updated = old.update({add, filter: (_from, _to, v) => v.name !== 'original'});
        const names = values => values.map(v => v.name);
        const spans = [];
        const open = RangeSet.spans([updated], 0, length, {
            span(from, to, active, open) { spans.push(['span', from, to, names(active), open]); },
            point(from, to, v, active, open, rank) {
                spans.push(['point', from, to, v.name, names(active), open, rank]);
            },
        }, min);
        RangeSet.compare([old], [updated], ChangeSet.empty(length), {
            compareRange(from, to, a, b) { compare.push(['range', from, to, names(a), names(b)]); },
            comparePoint(from, to, a, b) { compare.push(['point', from, to, a?.name ?? null, b?.name ?? null]); },
            boundChange(pos) { compare.push(['bound', pos]); },
        }, min);
        console.log(JSON.stringify({point, extra, min, spans, open, compare}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
