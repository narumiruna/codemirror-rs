// node crates/state/tests/fixtures/config_prototype.mjs target/cm-reference/archives
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'config-prototype-'));
try {
    const name = '@codemirror/state';
    const {load, pins} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const state = await load(name), {version, integrity} = pins.get(name);
    assert.equal(version, '6.7.6');
    const names = Object.getOwnPropertyNames(Object.prototype);
    // The immutable snapshot adapter does not represent JS primitive wrappers.
    const boxed = state.combineConfig([{x: 7}, {x: 8}], {}, {x: Object}).x;
    console.log(JSON.stringify({pin: [name, version, integrity], exports: Object.keys(state), names,
        boxed: [Object.getPrototypeOf(boxed) === Number.prototype, boxed.valueOf()]}));
    const values = new Map([['undef', undefined], ['null', null], ['NaN', NaN], ['-0', -0],
        ['a', {}], ['b', {}], ['parent', {inherited: 7}], ['shadow', {['__proto__']: undefined}],
        ['Object.prototype', Object.prototype], ['string', '\ud800'], ['objectTag', '[object Object]'],
        ...names.filter(k => k !== '__proto__').map(k => ['method:' + k, Object.prototype[k]])]);
    const decode = token => typeof token === 'string' ? values.get(token) : token;
    const encode = v => [...values].find(([, value]) => Object.is(v, value))?.[0] ?? v;
    const key = k => k === '$high' ? '\ud800' : k;
    const label = k => k === '\ud800' ? '$high' : k;
    const own = (...entries) => ({own: entries});
    function run(name, inputs, defaults, rules, probes) {
        const calls = [];
        function make(spec, isRule = false) {
            if (spec === 'stock') return Object.prototype;
            const object = spec.parent ? Object.create(make(spec.parent, isRule)) : {};
            for (const [props, enumerable] of [[spec.own, true], [spec.hidden, false]]) {
                for (const [k, token] of props ?? []) {
                    const value = isRule && ['next', 'keep', 'reset', 'receiver'].includes(token) ? (function(a, b) {
                        calls.push([k, encode(a), encode(b)]);
                        if (token === 'receiver') return this.fallback;
                        return token === 'next' ? b : token === 'keep' ? a : decode(token === 'reset' ? 'undef' : token);
                    }) : decode(token);
                    Object.defineProperty(object, key(k), {value, enumerable, writable: true, configurable: true});
                }
            }
            return object;
        }
        let result;
        try {
            const obj = state.combineConfig(inputs.map(spec => make(spec)), make(defaults), make(rules, true));
            result = {entries: Object.entries(obj).map(([k, v]) => [label(k), encode(v)]),
                prototype: encode(Object.getPrototypeOf(obj)), reads: probes.map(k => encode(obj[key(k)])),
                own: probes.map(k => Object.hasOwn(obj, key(k)))};
        } catch (e) {
            const prefix = 'Config merge conflict for field ';
            if (e.message.startsWith(prefix)) result = {conflict: label(e.message.slice(prefix.length))};
            else { assert(e instanceof TypeError); result = {notCallable: probes[0]}; }
        }
        console.log(JSON.stringify({name, inputs, defaults, rules, probes, calls, result}));
    }
    for (const k of names) {
        const old = k === '__proto__' ? 'Object.prototype' : 'method:' + k;
        run(k + ' stock receiver', [own([k, 1])], {}, 'stock', [k]);
        run(k + ' conflict', [own([k, 1])], {}, {}, [k]);
        run(k + ' ignored', [own([k, 'undef']), own([k, old])], own([k, 1]), {}, [k]);
        run(k + ' own rule', [own([k, 'a']), own([k, 'a']), own([k, 'b'])], {}, own([k, 'next']), [k]);
        run(k + ' inherited rule', [own([k, 1])], {}, {parent: own([k, 'keep'])}, [k]);
        run(k + ' reset and default', [own([k, 1])], own([k, 2]), {hidden: [[k, 'reset']]}, [k]);
    }
    run('aliased stock rule', [own(['x', 1]), own(['x', 2])], {}, {hidden: [['x', 'method:toString']]}, ['x']);
    run('locale delegates to receiver', [own(['x', 1]), own(['x', 2])], {}, own(['x', 'method:toLocaleString'], ['toString', 'receiver'], ['fallback', 'string']), ['x']);
    for (const n of [-1.25, 'NaN', '-0', 1e-7, 0.000001, 1e20, 1e21, 1.0000000000000001e18, 'string', 'a']) {
        const k = label(String(decode(n)));
        for (const method of ['hasOwnProperty', 'propertyIsEnumerable']) {
            run('stock key conversion ' + method + ':' + n, [own(['x', n]), own(['x', 2])], {},
                {own: [['x', 'method:' + method]], hidden: [[k, 3]]}, ['x']);
        }
    }
    run('returning inherited method still defines own data', [own(['toString', 4])], {}, own(['toString', 'keep']), ['toString']);
    run('assign primitive to accessor', [own(['__proto__', 4])], {}, own(['__proto__', 'next']), ['__proto__']);
    run('set null prototype then define proto as data', [own(['__proto__', 'null']), own(['__proto__', 'a'], ['toString', 0])],
        own(['valueOf', 7]), own(['__proto__', 'next']), ['__proto__', 'constructor']);
    run('changed prototype affects later reads', [own(['__proto__', 'parent'], ['inherited', 8])], {},
        own(['__proto__', 'next'], ['inherited', 'keep']), ['__proto__', 'inherited']);
    run('shadowed accessor', [own(['__proto__', 'shadow']), own(['__proto__', 'a'])], {}, own(['__proto__', 'next']), ['__proto__']);
    run('own versus inherited enumeration', [{own: [['first', 'undef']], hidden: [['ignored', 3]], parent: own(['bad', 2])}],
        {own: [['2', 2], ['first', 'undef']], hidden: [['hidden', 7]], parent: own(['1', 1], ['first', 4], ['hidden', 5], ['$high', 'string'])}, {}, ['first', '$high', 'bad', 'hidden']);
    run('strict equality and identity', [own(['o', 'a'], ['n', 'NaN'], ['zero', '-0']), own(['o', 'a'], ['n', 'NaN'], ['zero', 0]), own(['o', 'b'])],
        {}, own(['o', 'next'], ['n', 'reset']), ['n', 'zero', 'o']);
    run('receiver can read inherited field', [own(['constructor', 3])], {},
        {own: [['constructor', 'receiver']], parent: own(['fallback', 'a'])}, ['constructor']);
    run('non-callable own rule', [own(['$high', 1]), own(['$high', 2])], {}, own(['$high', 'undef']), ['$high']);
} finally { rmSync(root, {recursive: true, force: true}); }
