// node crates/state/tests/fixtures/state_public_api.mjs target/cm-reference/archives
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'state-public-api-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const {ChangeDesc, ChangeSet, Compartment, EditorSelection, EditorState, Facet, RangeSet, RangeValue, StateEffect, StateField} = await load('@codemirror/state');
    const out = {};
    class Mark extends RangeValue { constructor(id) { super(); this.id = id; } }
    const entries = [[], [[0, 4], [0, 4], [0, 4], [1, 2], [3, 3], [5, 7]], [[1, 1], [2, 6]]];
    const sets = entries.map((ranges, set) => RangeSet.of(ranges.map(([a, b], i) => new Mark(set * 10 + i).range(a, b))));
    const steps = [null, null, 0, null, 4, 2, null, 7, null, null, 3, 20, 0];
    function trace(c) {
        const result = [], record = () => result.push(c.value ? [c.rank, c.from, c.to, c.value.id] : null);
        record();
        for (const pos of steps) { if (pos == null) c.next(); else c.goto(pos); record(); }
        return result;
    }
    out.cursor = {entries, steps, multi: trace(RangeSet.iter(sets)), single: trace(sets[1].iter()), empty: trace(sets[0].iter())};

    const field = StateField.define({create: () => ({}), update: prev => prev});
    const facet = Facet.define(), slot = new Compartment();
    const base = [field, facet.from(field), slot.of([])], added = facet.of('added');
    let state = EditorState.create({extensions: base});
    const effects = [StateEffect.appendConfig.of(added), StateEffect.reconfigure.of(base), slot.reconfigure([]), StateEffect.appendConfig.of(added)];
    const tr = state.update({effects});
    const observe = s => s.facet(facet).map(v => v === s.field(field) ? 'field' : v);
    out.config = {start: observe(state), end: observe(tr.state), reconfigured: tr.reconfigured,
        kinds: tr.effects.map(e => [e.is(StateEffect.appendConfig) && e.value === added, e.is(StateEffect.reconfigure) && e.value === base])};

    const map = StateEffect.define({map(v, d) { return v === 0 ? v : v === 1 ? v + d.newLength : undefined; }});
    const changes = ChangeSet.of({from: 1, insert: 'X'}, 2);
    const fx = [0, 1, 2].map(v => map.of(v));
    out.effects = {raw: fx.map(e => map.map(e.value, changes)), mapped: StateEffect.mapEffects(fx, changes).map((e, i) => [e.value, e === fx[i]])};

    const names = ['tail', '4294967294', '01', '10', '0', '4294967295', '__proto__', '\ud800', '2'];
    const codecs = Object.create(null), order = [];
    for (const [i, key] of names.entries()) codecs[key] = StateField.define({create: () => i, update: v => v,
        toJSON(v) { order.push('encode' + i); return v; }, fromJSON(v) { order.push('decode' + i); return v; }});
    const source = '{"doc":"\\ud800X","selection":{"ranges":[{"anchor":1,"head":1}],"main":0},' +
        names.map((k, i) => JSON.stringify(k) + ':' + i).join(',') + '}';
    const restored = EditorState.fromJSON(JSON.parse(source), {}, codecs);
    out.json = {source, wire: JSON.stringify(restored.toJSON(codecs)), order};

    state = EditorState.create({doc: 'a|\ud800b', extensions: EditorState.lineSeparator.of('|')});
    const prepared = ChangeSet.fromJSON([1, [1, 'z'], 2]), wrong = ChangeSet.empty(7);
    const mixed = state.changes([[prepared], [{from: 3, insert: '|!'}]]);
    let rejected = false;
    try { state.changes([wrong]); } catch (e) { if (!(e instanceof RangeError)) throw e; rejected = true; }
    out.changes = {prepared: prepared.toJSON(), mixed: mixed.toJSON(), lines: JSON.stringify(mixed.apply(state.doc).toJSON()), direct: state.changes(wrong).length, rejected};
    const numericCases = [
        ['selection', '{"main":-0e1,"ranges":[{"anchor":1.00,"head":20e-1}]}', EditorSelection],
        ['state', '{"doc":"a\\ud800","selection":{"main":0.0,"ranges":[{"anchor":2e0,"head":-0.0}]}}', EditorState],
        ['changes', '[1e2,[-0.0,"x"],[2.0]]', ChangeSet],
        ['desc', '[10e-1,-1.0,1.00,20e-1,3,-10e-1]', ChangeDesc],
    ];
    out.numbers = numericCases.map(([type, input, Class]) => [type, input, JSON.stringify(Class.fromJSON(JSON.parse(input)).toJSON())]);
    console.log(JSON.stringify(out, null, 2));
} finally { rmSync(root, {recursive: true, force: true}); }
