// node crates/state/tests/fixtures/config_observations.mjs target/cm-reference/archives
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'config-observations-'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const name = '@codemirror/state', {combineConfig} = await load(name);
    assert.equal(pins.get(name).version, '6.7.6');
    function run(fail, mode) {
        const events = [], fault = new Error('host exception');
        function see(event) { events.push(event); if (events.length === fail) throw fault; }
        function observe(label, target) {
            let proxy = new Proxy(target, {
                ownKeys(t) { see(label + '.keys'); return Reflect.ownKeys(t); },
                getOwnPropertyDescriptor(t, k) { see(label + '.desc:' + k); return Reflect.getOwnPropertyDescriptor(t, k); },
                getPrototypeOf(t) { see(label + '.proto'); return Reflect.getPrototypeOf(t); },
                get(t, k, r) { assert.equal(proxy, r); see(label + '.get:' + k); return Reflect.get(t, k, r); }
            });
            return proxy;
        }
        let stored = 10;
        const parent = Object.create(null, {x: {
            get() { assert.equal(Object.getPrototypeOf(this), parent); see('get:x'); return stored; },
            set(v) { assert.equal(Object.getPrototypeOf(this), parent); see('set:x:' + v); stored = v; }
        }});
        const seed = {['__proto__']: parent};
        const input = observe('input', {
            get first() { assert.equal(this, input); see('getter:first'); delete this.late; return 1; },
            late: 77, x: 2, [Symbol()]: 9
        });
        Object.defineProperty(input, 'hidden', {get() { throw new Error('unreachable'); }});
        const defaults = observe('default', Object.assign(Object.create(null), {first: 99, late: 4, last: 8}));
        const table = {['__proto__']: (a, b) => b};
        if (mode !== 'missing') Object.defineProperty(table, 'x', {get() {
            assert.equal(this, rules); see('getter:rule');
            return mode === 'notCallable' ? 1 : function(a, b) {
                assert.equal(this, rules); see('call:' + a + ':' + b); return a + b;
            };
        }});
        const rules = observe('rules', table);
        let result;
        try {
            const obj = combineConfig([seed, input], defaults, rules);
            assert.equal(Object.getPrototypeOf(obj), parent);
            result = Object.entries(obj);
        } catch (e) {
            if (e === fault) result = 'host exception';
            else if (mode === 'notCallable' && e instanceof TypeError) result = 'not callable';
            else if (mode === 'missing' && e.message === 'Config merge conflict for field x') result = 'conflict';
            else throw e;
        }
        console.log(JSON.stringify({mode, fail, events, stored, result}));
        return events.length;
    }
    const count = run(0, 'ok');
    for (let i = 1; i <= count; i++) run(i, 'ok');
    run(0, 'notCallable'); run(0, 'missing');
} finally { rmSync(root, {recursive: true, force: true}); }
