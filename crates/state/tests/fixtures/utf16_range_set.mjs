// node crates/state/tests/fixtures/utf16_range_set.mjs [archive-root]
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-utf16-range-set.'));
try {
  const {load} = pinnedModules(resolve(process.argv[2] ?? root), root);
  const {ChangeSet, MapMode, RangeSet, RangeSetBuilder, RangeValue, Text} = await load('@codemirror/state');
  const doc = Text.of(['x😀\ud800', '\ude00y']);
  class Marker extends RangeValue {
    constructor([id, startSide, endSide, point, mapMode]) {
      super();
      Object.assign(this, {id, startSide, endSide, point, mapMode});
    }
    eq(other) { return this.id === other.id; }
  }
  const descriptions = [
    [0, 3, ['left', -1, 1, false, MapMode.Simple]],
    [1, 2, ['lead-only', 0, 0, false, MapMode.Simple]],
    [2, 2, ['between-units', 0, 0, true, MapMode.TrackDel]],
    [2, 4, ['replacement', 1, -1, true, MapMode.TrackAfter]],
    [4, 6, ['across-break', -1, 1, false, MapMode.Simple]],
    [6, 6, ['after-lone-trail', 1, 1, true, MapMode.TrackBefore]],
    [6, 7, ['last', 2, 3, false, MapMode.Simple]],
  ];
  const builder = new RangeSetBuilder();
  descriptions.forEach(([from, to, value]) => builder.add(from, to, new Marker(value)));
  const initial = builder.finish();
  const collect = iter => {
    const result = [];
    while (iter.value) {
      result.push([iter.from, iter.to, iter.value.id]);
      iter.next();
    }
    return result;
  };
  for (const wire of [[7], [2, [1], 4], [1, [0, '\udc00', ''], 3, [2, '\ud800'], 1], [1, [5, 'a'], 1]]) {
    const changes = ChangeSet.fromJSON(wire);
    const mapped = initial.map(changes);
    const updated = mapped.update({filter: (_from, _to, m) => m.id !== 'last', add: [
      new Marker(['new-point', -1, -1, true, MapMode.TrackDel]).range(1, 1),
    ]});
    const spanned = [];
    const span = (a, b, values, open) => spanned.push(['span', a, b, values.map(m => m.id), open]);
    const point = (a, b, m, values, open, index) => spanned.push(['point', a, b, m.id, values.map(v => v.id), open, index]);
    const open = RangeSet.spans([updated], 1, changes.newLength, {span, point});
    const compared = [];
    RangeSet.compare([initial], [updated], changes, {
      compareRange(a, b, old, next) { compared.push(['range', a, b, old.map(m => m.id), next.map(m => m.id)]); },
      comparePoint(a, b, old, next) { compared.push(['point', a, b, old?.id ?? null, next?.id ?? null]); },
      boundChange(at) { compared.push(['bound', at]); },
    });
    const between = [];
    updated.between(2, 5, (from, to, m) => { between.push([from, to, m.id]); });
    console.log(JSON.stringify({doc: JSON.stringify(doc.toJSON()), wire: JSON.stringify(changes.toJSON()),
      descriptions, mapped: collect(mapped.iter()), updated: collect(updated.iter()),
      joined: collect(RangeSet.join([mapped, updated]).iter(2)), both: collect(RangeSet.iter([mapped, updated], 2)),
      spanned, open, compared, between,
      equality: [RangeSet.eq([mapped], [mapped]), RangeSet.eq([mapped], [updated], 1, 6)],
    }));
  }
} finally {
  rmSync(root, {recursive: true, force: true});
}
