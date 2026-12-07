// node crates/state/tests/fixtures/state_package.mjs target/cm-reference/archives
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const dir = mkdtempSync(join(tmpdir(), 'state-package-'));
try {
    const name = '@codemirror/state', {pins, load} = pinnedModules(resolve(process.argv[2]), dir, {offline: true});
    const mod = await load(name), {ChangeSet, EditorState, EditorSelection, StateField, RangeValue, RangeSet, combineConfig} = mod;
    const {version, integrity} = pins.get(name);
    assert.equal(version, '6.7.6');
    const out = {name, version, integrity, exports: Object.keys(mod)};
    const merge = (a, b, rules) => combineConfig([{x:a}, {x:b}], {}, rules).x;
    const units = s => Array.from({length:s.length}, (_, i) => s.charCodeAt(i));
    const attempt = f => { try { return f(); } catch (e) { return e.name === 'Error' ? e.message : e.name; } };
    const next = (a,b) => b;
    out.wrappers = [false, true, '', 'A😀\ud800'].map(v => {
        const box = merge(v, null, {x:Object}), proto = Object.getPrototypeOf(box);
        const keys = Reflect.ownKeys(box), ctor = proto.constructor;
        const withProto = (k) => combineConfig([{['__proto__']: box}, {[k]: 7}], {}, {['__proto__']:next, [k]:next});
        return {
            wire:JSON.stringify(box), keys, inherited:Object.getOwnPropertyNames(proto), constructor:Object.getOwnPropertyNames(ctor),
            entries:Object.entries(box).map(([k,s]) => [k,units(s)]), tag:merge(1, 2, Object.assign(box,{x:Object.prototype.toString})),
            fresh:box !== merge(v, null, {x:Object}), shared:proto === Object.getPrototypeOf(Object(v)),
            alias:proto.trimStart === proto.trimLeft, protoSlot:JSON.stringify(proto.valueOf()),
            value:JSON.stringify(merge(1, 2, Object.assign(box,{x:proto.valueOf}))),
            string:JSON.stringify(merge(1, 2, Object.assign(box,{x:proto.toString}))),
            badReceiver:attempt(() => merge(1, 2, {x:proto.valueOf})),
            writes:['0','length','valueOf'].map(k => attempt(() => Object.hasOwn(withProto(k), k))),
            inheritedSlot:attempt(() => proto.valueOf.call(Object.create(box)))
        };
    });
    out.inputs = [
        [[false, 0, true], 'a😀'], [['A😀\ud800', true, 7], null], ['😀😀', 'BBB'],
        ['\ud800\ud800', undefined], ['😀x', null], [[null], null], [[undefined], true],
        [['x','y'], {}, 'a'], [['x','y'], {}, false], [['x','y'], {}, null], [['x','x'], {}, null],
    ].map(([inputs,defaults,rules]) => attempt(() => JSON.stringify(combineConfig(inputs,defaults,rules))));
    out.getters = [];
    for (const mode of ['keep', 'write', 'inheritedRule']) {
        const events = [];
        const parent = {get mirror() { events.push('mirror:' + this.id); return this.id; }};
        const input = {get id() {events.push('id'); return 'result';}, get constructor(){events.push('constructor'); return 1;}};
        Object.setPrototypeOf(input, {get never() {throw new Error('input read inherited field');}});
        const defaults = Object.create({get last(){events.push('last:' + this.id); return this.id;}, get hidden(){throw new Error('shadowed');}});
        Object.defineProperties(defaults,{id:{value:'defaults'}, hidden:{value:0}, mirror:{enumerable:true,get(){throw new Error('default read without need');}}});
        const table = Object.create(null);
        Object.defineProperty(table, 'constructor', {get(){events.push('rule:' + this.id); return function(a,b){events.push('call:' + this.id); return b;};}});
        const rules = mode === 'inheritedRule' ? Object.create(table) : table;
        Object.assign(rules,{id:'rules', mirror:next});
        Object.defineProperty(rules,'__proto__',{value:next});
        const configs = [{['__proto__']:parent}, input];
        if (mode === 'write') configs.push({mirror:99});
        const result = attempt(() => JSON.stringify(combineConfig(configs, defaults, rules)));
        out.getters.push([events,result]);
    }
    const lookup = (rules,k,set=false) => merge(k, 7, Object.assign(rules,{x: set ? Object.prototype.__lookupSetter__ : Object.prototype.__lookupGetter__}));
    const base = {get own() {return this.label;}}, child = Object.create(base), getter = lookup(child,'own');
    const pg = lookup(child,'__proto__'), ps = lookup(child,'__proto__',true);
    out.accessors = [getter === lookup(base,'own'), lookup(child,'own',true) === undefined,
        merge(1, 2, {label: 'child', x:getter}), lookup(Object.defineProperty(child,'own',{value:undefined}),'own') === undefined,
        pg === lookup(base,'__proto__'), ps !== pg, merge(1,2,Object.assign(child,{x:pg})) === base,
        merge(1,2,{x:ps}) === undefined];
    out.wrapperJSON = [JSON.stringify(Object.assign(Object('abc'),{toString(){return '\ud800!';}})),
        JSON.stringify(Object.assign(Object(false),{valueOf(){return true;}}))];
    out.constructors = [merge(false, null, {x:String}), merge(-0, 7, {x:Boolean}),
        merge({valueOf(){throw new Error('Boolean must not convert an object');}}, null, {x:Boolean}),
        merge(Object.assign(Object('abc'),{toString(){return 'override';}}), null, {x:String})];
    out.fields = [];
    for (const multiple of [false,true]) {
        const read = s => { const h = s.selection.main.head, line = s.doc.lineAt(h); return [h,s.selection.ranges.length,s.doc.length,line.number,line.from,line.to,JSON.stringify(s.sliceDoc(0,h))]; };
        const events = [];
        const field = StateField.define({create(s){ events.push('create'); return [read(s)]; }, update(previous,tr){ events.push('update'); return [previous.length,read(tr.startState),read(tr.state),tr.newSelection.ranges.length,tr.newSelection.main.head,tr.docChanged]; }});
        const initial = EditorState.create({doc:'a😀|B\ud800',selection:EditorSelection.single(1.5),extensions:[field,field,EditorState.lineSeparator.of('|'),EditorState.allowMultipleSelections.of(multiple)]});
        let s = initial;
        const rows = [s.field(field)];
        for (const spec of [{changes: {from:.5,to:1,insert:'Q'}}, {selection:EditorSelection.create([EditorSelection.cursor(.25),EditorSelection.cursor(4.75)],1)}, {}]) {
            const tr = s.update(spec); s = tr.state; rows.push([JSON.stringify(tr.changes),s.field(field),s.field(field) === tr.state.field(field)]);
        }
        out.fields.push({rows, retained:initial.field(field), events, invalid:attempt(()=>s.update({selection:EditorSelection.single(99)}).state.field(field))});
    }
    // Keep witnesses that still prevent an unconditional package completion claim.
    const set = RangeSet.of(new RangeValue().range(.25,1.5)), cur = set.iter();
    const head = StateField.define({create:s=>s.selection.main.head,update:(_,tr)=>tr.newSelection.main.head});
    const dependent = mod.Facet.define({combine: vs => vs[0]});
    const s = EditorState.create({doc:'xx',selection:EditorSelection.single(.25), extensions:[head,dependent.from(head,v=>v+1),EditorState.languageData.of((s,p)=>[{at:p}])]});
    let saved;
    const inherited = {get observed(){saved = this; return 1;}};
    const result = combineConfig([{['__proto__']:inherited}, {observed:1, later:7}], {}, {['__proto__']:next});
    const liveReceiver = [saved === result,saved.later];
    out.cycle = attempt(() => combineConfig([{['__proto__']:inherited}, {observed:1, get __proto__(){return Object.create(saved);}}], {}, {['__proto__']:next}));
    out.boundaries = {liveReceiver, range:[cur.from,cur.to], dependent:s.facet(dependent), provider:s.languageDataAt('at',.25), numberFixed:merge(1,0,Object.assign(Object(3.5),{x:Number.prototype.toFixed})), stringSlice:merge(1,2,Object.assign(Object('abc'),{x:String.prototype.slice})),
        nonDecimal:merge(2,0,Object.assign(Object(.5),{x:Number.prototype.toString})),
        change:ChangeSet.of({from:.25,insert:'z'},2).toJSON()};
    console.log(JSON.stringify(out, null, 2));
} finally { rmSync(dir,{recursive:true,force:true}); }
