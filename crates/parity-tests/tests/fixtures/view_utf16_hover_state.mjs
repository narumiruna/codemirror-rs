// node view_utf16_hover_state.mjs <offline archive root> > view_utf16_hover_state.jsonl
import assert from 'node:assert/strict';
import {appendFileSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const root = mkdtempSync(join(tmpdir(), 'view-utf16-hover-'));
const units = text => Array.from({length: text.length}, (_, at) => text.charCodeAt(at));
try {
    const {install, load, pins, installed} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const pin = pins.get('@codemirror/view');
    assert.equal(pin.version, '6.44.0');
    appendFileSync(install(pin.name).url, '\nexport {hoverPlugin, showHoverTooltip, HoverTooltipHost};\n');
    const {activateHover, closeHoverTooltip, closeHoverTooltips, hoverTooltip, hoverPlugin, showTooltip,
        showHoverTooltip, HoverTooltipHost, hasHoverTooltips} = await load(pin.name);
    const {EditorState, StateEffect, Text} = await load('@codemirror/state');
    const lines = ['x😀\ud800\r', 'm\n\udc00tail'];
    const staged = [[], []];
    const create = () => { throw Error('headless state capture must not create widgets'); };
    const shape = tip => [tip.pos, tip.end ?? null, !!tip.above, !!tip.arrow];
    const tip = ([name, pos, end, above, arrow]) => ({name, pos, end: end ?? undefined, above, arrow, create});
    const a = hoverTooltip(() => staged[0], {hideOn: (tr, tip) => tip.name === 'point' && tr.isUserEvent('discard')});
    const b = hoverTooltip(() => staged[1], {hideOnChange: 'touch'});
    const direct = showTooltip.of(tip(['direct', 0, null, false, false]));
    const sources = [a, b];
    const declarations = indices => [direct, ...indices.map(i => sources[i].extension)];
    const view = {
        state: EditorState.create({doc: Text.of(lines), extensions: declarations([0, 1])}),
        dom: {addEventListener() {}, removeEventListener() {}},
        dispatch(spec) { this.state = this.state.update(spec).state; },
        plugin(spec) {
            if (!plugins.has(spec)) plugins.set(spec, spec.create(this));
            return plugins.get(spec);
        },
    };
    const plugins = new Map();
    const named = tip => [tip.name, ...shape(tip)];
    const rows = [
        {name: 'initial'},
        {name: 'open two sections', open: [0, [['range', 2, 5, true, false], ['point', 1, null, false, false]]]},
        {name: 'second source shares host and adds arrow', open: [1, [['second', 6, 8, false, true]]]},
        {name: 'selection unchanged explicitly hides second source', selection: 0},
        {name: 'insert at both range endpoints', changes: [[2, 2, '\udc00'], [5, 5, '\r']]},
        {name: 'deletion covers range start but touches point', changes: [[1, 4, '']]},
        {name: 'custom range hide on accepted event', event: 'discard.preview'},
        {name: 'programmatic lock in result units', open: [0, [['locked', 3, 6, true, true]]], locked: true},
        {name: 'plain edit maps a locked range', changes: [[0, 0, '\ud800']]},
        {name: 'another source at an interior anchor', open: [1, [['second', 2, 6, false, false]]]},
        {name: 'hide-on-change and lock both close on selection', selection: 5},
        {name: 'open point at EOF', open: [0, [['end', 13, null, false, false]]]},
        {name: 'empty result does not replace existing sections', open: [0, []]},
        {name: 'close then open installs the new hover', directEffects: ['closeAll', 'result']},
        {name: 'open then close removes it', directEffects: ['result', 'closeSource']},
        {name: 'activate remaining sources', open: [1, [['second', 2, 6, false, false]]]},
        {name: 'source reorder and reconfigure keep active identities', order: [1, 0]},
        {name: 'first section follows new source order', open: [0, [['first', 1, null, true, true]]]},
        {name: 'scoped close keeps other source', close: 1},
        {name: 'remove active source but keep direct tooltip', order: [1]},
        {name: 'reinstall without reviving old sections', order: [0, 1]},
        {name: 'close all preserves direct input', all: true},
    ];
    const lock = tr => tr.newSelection.main.head >= 5;
    console.log(JSON.stringify({package: `${pin.name}@${pin.version}`, integrity: pin.integrity, lines: lines.map(units)}));
    for (const row of rows) {
        const {open, locked, changes, selection, event, order, close, all, directEffects} = row;
        if (open) {
            const [index, data] = open;
            staged[index] = data.map(tip);
            const pos = data[0]?.[1] ?? 0;
            const args = [view, pos, 1, {tooltip: sources[index], until: lock}];
            if (locked) activateHover(...args);
            else {
                const plugin = view.state.facet(hoverPlugin).map(spec => view.plugin(spec))
                    .find(plugin => plugin.field === sources[index].active);
                plugin.activateHover(view, pos, 1);
            }
        } else if (directEffects) {
            const plugin = view.state.facet(hoverPlugin).map(spec => view.plugin(spec)).find(p => p.field === a.active);
            const effects = {closeAll: closeHoverTooltips, closeSource: closeHoverTooltip(a),
                result: plugin.setHover.of([tip(['result', 1, null, true, true])])};
            view.dispatch({effects: directEffects.map(effect => effects[effect])});
        } else if (order) {
            view.dispatch({effects: StateEffect.reconfigure.of(declarations(order))});
        } else if (close != null || all) {
            view.dispatch({effects: all ? closeHoverTooltips : closeHoverTooltip(sources[close])});
        } else if (changes || selection != null || event) {
            view.dispatch({changes: changes?.map(([from, to, insert]) => ({from, to, insert})),
                selection: selection == null ? undefined : {anchor: selection}, userEvent: event});
        }
        const active = sources.map(source => {
            const field = view.state.field(source.active, false);
            if (!field) return null;
            const plugin = view.state.facet(hoverPlugin).map(spec => view.plugin(spec)).find(p => p.field === source.active);
            return {locked: plugin.locked.has(field), tips: field.map(named)};
        });
        const projected = view.state.facet(showTooltip).filter(Boolean);
        const host = projected.find(tip => tip.create === HoverTooltipHost.create);
        const post = {lines: view.state.doc.toJSON().map(units), active, hasHover: hasHoverTooltips(view.state),
            host: host ? shape(host) : null, sections: view.state.facet(showHoverTooltip).map(named),
            direct: projected.filter(tip => tip.create !== HoverTooltipHost.create).map(named)};
        console.log(JSON.stringify({step: {...row, changes: changes?.map(([from, to, insert]) => [from, to, units(insert)])}, post}));
    }
    for (const plugin of plugins.values()) plugin.destroy();
    console.error(`Verified ${installed.size} pinned offline archives.`);
} finally {
    rmSync(root, {recursive: true, force: true});
}
