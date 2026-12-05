// node view_utf16_hover_timing.mjs <offline archive root> > view_utf16_hover_timing.jsonl
import assert from 'node:assert/strict';
import {appendFileSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const root = mkdtempSync(join(tmpdir(), 'view-utf16-hover-timing-'));
try {
    const {install, load, pins, installed} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const pin = pins.get('@codemirror/view');
    assert.equal(pin.version, '6.44.0');
    // Expose the real plugins without changing their implementation.
    appendFileSync(install(pin.name).url, '\nexport {hoverPlugin, tooltipPlugin, HoverTooltipHost};\n');
    const {hoverTooltip, activateHover, hoverPlugin, tooltipPlugin, HoverTooltipHost} = await load(pin.name);
    const {EditorState, StateEffect, Text} = await load('@codemirror/state');
    const line = 'x😀\ud800yz';
    const units = line => Array.from({length: line.length}, (_, i) => line.charCodeAt(i));
    const tooltip = data => data && {pos: data[0], end: data[1] ?? undefined, create() { throw Error('no DOM'); }};
    const traces = [
        {name: 'dwell uses the last move and each source delay', times: [0, 100], steps: [
            {at: 0, move: [2, 2, null]},
            {at: 60, move: [2, 2, null]},
            {at: 100, hit: [2, -1]},
            {at: 159},
            {at: 160, replies: [['short', [2, 3]]]},
            {at: 300},
            {at: 360, hit: [2, 1], replies: [['stock', [2, null]]]},
            {at: 361, move: [2, 3, false]}, // inclusive range end
            {at: 362, move: [5, 5, true]}, // inside hover box margin
            {at: 363, leave: true},
            {at: 364, boxLeave: true},
            {at: 365, leave: true},
            {at: 366, boxLeave: false},
        ]},
        {name: 'same-deadline calls dispatch in order and refresh against current hits', times: [0, 0], steps: [
            {at: 0, move: [2, 2, null], hit: [2, -1]},
            {at: 300, replies: [['stale', 'defer'], ['sibling', [3, 4]]]},
            {at: 301, resolve: ['stale', [2, null]]},
            {at: 319},
            {at: 320, hit: [1, 1], replies: [['stale-again', 'defer']]},
            {at: 321, insert: '\ud800'},
            {at: 322, resolve: ['stale-again', [1, null]]},
            {at: 330, leave: false},
            {at: 340},
            {at: 341, hit: [3, -1], replies: [['refreshed', 'defer']]},
            {at: 342, resolve: ['refreshed', [3, null]]},
        ]},
        {name: 'moving off a pending point retries but leaving does not cancel the reply', times: [0], steps: [
            {at: 0, move: [2, 2, null], hit: [2, 1]},
            {at: 300, replies: [['old', 'defer']]},
            {at: 301, move: [3, 3, null], hit: [3, 1]},
            {at: 302, resolve: ['old', [2, null]]},
            {at: 310, leave: false},
            {at: 321, replies: [['retry', 'defer']]},
            {at: 322, leave: false},
            {at: 323, resolve: ['retry', [3, 4]]},
            {at: 324, move: [5, 5, null]}, // no mounted host box
            {at: 325, move: [5, 5, false]},
        ]},
        {name: 'activation and locks follow facet order after reconfigure', times: [0, 0], steps: [
            {at: 0, order: [1, 0]},
            {at: 1, activate: [2, -1], replies: [['second', [2, 3]], ['first', [2, null]]]},
            {at: 2, move: [5, 5, false]},
            {at: 3, leave: false},
            {at: 4, selection: 5},
            {at: 5, move: [2, 2, null], hit: [2, 1]},
            {at: 305, replies: [['first-listener', null], ['second-listener', null]]},
        ]},
        {name: 'one move dispatches a close before the next source checks pending', times: [0, 0], steps: [
            {at: 0, move: [2, 2, null], hit: [2, 1]},
            {at: 300, replies: [['unlocked', [2, null]], ['empty', null]]},
            {at: 301, activate: [2, 1, 1], replies: [['locked', [2, 3]]]},
            {at: 302, activate: [3, 1, 1], replies: [['pending', 'defer']]},
            {at: 303, move: [5, 5, false]}, // first source closes; second stays locked
            {at: 304, resolve: ['pending', [3, null]]},
            {at: 305, leave: false},
            {at: 323, hit: [5, 1], replies: [['restart-over-lock', null]]},
        ]},
        {name: 'a retry can fire before dwell without consuming its check', times: [0], steps: [
            {at: 0, move: [2, 2, null], hit: [2, 1]},
            {at: 1, activate: [2, -1], replies: [['pending', 'defer']]},
            {at: 270, selection: 0},
            {at: 290, replies: [['retry', null]]},
            {at: 300, replies: [['dwell', [2, null]]]},
        ]},
        {name: 'a synchronous empty reply does not replace a deferred call', times: [0], steps: [
            {at: 0, activate: [2, 1, 0], replies: [['deferred', 'defer']]},
            {at: 1, activate: [3, -1, 0], replies: [['empty', null]]},
            {at: 2, resolve: ['deferred', [2, null]]},
            {at: 3, selection: 5},
            {at: 4, activate: [2, 1], replies: [['unmoved', 'defer']]},
            {at: 5, selection: 0},
            {at: 25, hit: [2, 1]}, // no last mouse event yet, so no request
            {at: 26, resolve: ['unmoved', [2, null]]},
        ]},
    ];
    console.log(JSON.stringify({package: `${pin.name}@${pin.version}`, integrity: pin.integrity, line: units(line)}));
    for (const {name, times, steps} of traces) {
        let now = 0, id = 0, hit, pointer, inMove = false;
        const timers = new Map(), plugins = new Map(), pending = new Map();
        const calls = [], replies = [];
        const dom = eventTarget(), box = eventTarget();
        const tile = {};
        const handlers = view => view.state.facet(hoverPlugin);
        const sources = times.map((hoverTime, i) => hoverTooltip((_view, pos, side) => {
            const [label, value] = replies.shift() ?? assert.fail(`unexpected call from ${i}`);
            calls.push([label, i, pos, side]);
            if (value === 'defer') return new Promise(done => pending.set(label, done));
            return tooltip(value);
        }, {hoverTime}));
        const extensions = order => order.map(i => sources[i].extension);
        const view = {
            state: EditorState.create({doc: Text.of([line]), extensions: sources.map(s => s.extension)}),
            dom, defaultCharacterWidth: 8,
            scrollDOM: {getBoundingClientRect: () => rect(-10, 10)},
            documentTop: 0, documentPadding: {top: 0}, contentHeight: 10,
            docView: {tile: {nearest: target => target === tile ? {isWidget: () => false} : null}},
            posAtCoords(_, precise) { return inMove ? pointer[precise === false ? 1 : 0] : hit?.[0] ?? null; },
            coordsAtPos() { return rect(hit?.[1] === -1 ? 1 : 0, 2); },
            coordsForChar() { return rect(0, 1); },
            bidiSpans() { return []; },
            plugin(spec) {
                if (spec === tooltipPlugin) return pointer?.[2] == null ? null : {manager: {
                    tooltips: [{create: HoverTooltipHost.create}], tooltipViews: [{dom: box}],
                }};
                return plugins.get(spec);
            },
            dispatch(spec) {
                this.state = this.state.update(spec).state;
                sync();
                for (const plugin of handlers(this)) this.plugin(plugin).update();
            },
        };
        box.getBoundingClientRect = () => rect(pointer[2] ? -1 : 10, 20);
        box.querySelector = () => null;
        function sync() {
            const specs = handlers(view);
            for (const [spec, plugin] of plugins) if (!specs.includes(spec)) {
                plugin.destroy();
                plugins.delete(spec);
            }
            for (const spec of specs) if (!plugins.has(spec)) plugins.set(spec, spec.create(view));
        }
        const tick = async at => {
            while (timers.size) {
                const next = [...timers].sort((a, b) => a[1][0] - b[1][0])[0];
                if (next[1][0] > at) break;
                timers.delete(next[0]);
                now = next[1][0];
                next[1][1]();
                await Promise.resolve();
            }
            now = at;
        };
        const old = [Date.now, globalThis.setTimeout, globalThis.clearTimeout];
        Date.now = () => now;
        globalThis.setTimeout = (fn, delay) => { timers.set(++id, [now + delay, fn]); return id; };
        globalThis.clearTimeout = token => timers.delete(token);
        try {
            sync();
            console.log(JSON.stringify({trace: name, times}));
            for (const step of steps) {
                replies.push(...(step.replies ?? []));
                if ('hit' in step) hit = step.hit;
                await tick(step.at);
                if (step.move) {
                    pointer = step.move;
                    inMove = true;
                    dom.emit('mousemove', {clientX: 0, clientY: 5, target: tile});
                    inMove = false;
                } else if ('leave' in step) {
                    dom.emit('mouseleave', {relatedTarget: step.leave ? box : null});
                } else if ('boxLeave' in step) {
                    box.emit('mouseleave', {relatedTarget: step.boxLeave ? dom : null});
                } else if (step.activate) {
                    const [pos, side, source] = step.activate;
                    activateHover(view, pos, side, {tooltip: sources[source], until: tr => tr.newSelection.main.head >= 5});
                } else if (step.resolve) {
                    const [label, data] = step.resolve;
                    pending.get(label)(tooltip(data));
                    await Promise.resolve();
                    pending.delete(label);
                } else if (step.order) {
                    view.dispatch({effects: StateEffect.reconfigure.of(extensions(step.order))});
                } else if ('selection' in step) {
                    view.dispatch({selection: {anchor: step.selection}});
                } else if ('insert' in step) {
                    view.dispatch({changes: {from: 0, insert: step.insert}});
                }
                assert.equal(replies.length, 0, `unused reply at ${name}:${now}`);
                const active = sources.map(source => {
                    const tips = view.state.field(source.active);
                    const plugin = [...plugins.values()].find(p => p.field === source.active);
                    return {locked: plugin.locked.has(tips), tips: tips.map(t => [t.pos, t.end ?? null])};
                });
                const deadline = timers.size ? Math.min(...[...timers.values()].map(timer => timer[0])) : null;
                console.log(JSON.stringify({step: {...step, insert: step.insert && units(step.insert)},
                    post: {calls: calls.splice(0), active, deadline}}));
            }
        } finally {
            for (const plugin of plugins.values()) plugin.destroy();
            [Date.now, globalThis.setTimeout, globalThis.clearTimeout] = old;
        }
    }
    console.error(`Verified ${installed.size} pinned offline archives.`);
} finally {
    rmSync(root, {recursive: true, force: true});
}

function rect(left, right) { return {left, right, top: 0, bottom: 10}; }
function eventTarget() {
    const listeners = new Map();
    return {
        addEventListener(type, fn) {
            if (!listeners.has(type)) listeners.set(type, new Set());
            listeners.get(type).add(fn);
        },
        removeEventListener(type, fn) { listeners.get(type)?.delete(fn); },
        contains(target) { return this === target; },
        emit(type, event) { for (const fn of [...listeners.get(type) ?? []]) fn(event); },
    };
}
