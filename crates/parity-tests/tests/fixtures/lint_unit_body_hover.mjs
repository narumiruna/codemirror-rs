// node lint_unit_body_hover.mjs <offline archive root> > lint_unit_body_hover.jsonl
import assert from 'node:assert/strict';
import {appendFileSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const root = mkdtempSync(join(tmpdir(), 'lint-body-hover-'));
const units = text => Array.from({length: text.length}, (_, at) => text.charCodeAt(at));
const lines = ['p😀x', 'A😀BC\r\nD\ud800E', 'tail\udc00', 'end'];
const specs = [[7, 10, 'span\ud800'], [8, 9, 'inner'], [25, 25, 'point'], [17, 24, 'cross']];
const initial = [0, 1, 2, 3];
let now = 1000;
const realNow = Date.now;
Date.now = () => now;
try {
    const {install, load, pins, installed} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const pin = name => pins.get(`@codemirror/${name}`);
    assert.equal(pin('lint').version, '6.9.8');
    assert.equal(pin('view').version, '6.44.0');
    appendFileSync(install(pin('lint').name).url, '\nexport {lintHover};\n');
    appendFileSync(install(pin('view').name).url, '\nexport {hoverPlugin, showHoverTooltip};\n');
    const {linter, setDiagnostics, lintHover} = await load(pin('lint').name);
    const {closeHoverTooltip, closeHoverTooltips, hoverPlugin, showHoverTooltip} = await load(pin('view').name);
    const {Compartment, EditorState, Text} = await load(pin('state').name);
    // crelt only needs element/text creation to expose the real lint button handlers.
    globalThis.document = {
        createElement(tag) {
            return {tag, nodeType: 1, children: [], setAttribute() {}, appendChild(node) { this.children.push(node); },
                get textContent() { return this.children.map(node => node.textContent).join(''); }};
        },
        createTextNode(textContent) { return {nodeType: 3, textContent}; },
    };
    const policy = new Compartment(), filter = new Compartment();
    const logs = [], actions = [];
    const policies = Object.fromEntries(Object.entries({keep: false, defer: null, hide: true}).map(([name, result]) =>
        [name, linter(null, {hideOn(tr, from, to) { logs.push([name, from, to]); return result; }})]));
    const diagnostics = specs.map(([from, to, message], id) => ({from, to, message, severity: 'warning',
        actions: ['Fix\udc00'].map(name => ({name, apply(view, from, to) {
            actions.push([id, from, to]);
            view.dispatch({selection: {anchor: from, head: to}});
        }})),
    }));
    diagnostics.push({...diagnostics[0]});
    const edit = ([from, to, insert]) => ({from, to, insert});
    const cases = {
        defaults: [
            ['open', 8, 1], ['set', initial], ['open', 25, -1], ['close'], ['open', 7, 1], ['open', 8, 1],
            ['select', 0], ['open', 0, 1],
            ['edit', 0, 0, '\udc01'], ['press', 0, 1000], ['edit', 16, 16, 'X'],
            ['open', 9, 1], ['set', initial], ['open', 17, 1], ['set', initial, [0, 0, 'Z']],
            ['open', 18, 1], ['edit', 23, 23, 'W'],
        ],
        retained: [
            ['set', initial], ['filter', 'captured'], ['open', 8, 1], ['policy', ['keep', 'keep'], [8, 8, '\udc00']],
            ['filter', 'empty'], ['press', 1, 1000], ['press', 2, 1000], ['press', 2, 1099],
            ['set', [4, 1, 2, 3]], ['press', 2, 1100], ['set', initial], ['press', 2, 1199],
            ['press', 2, 1200], ['press', 3, 1200], ['open', 8, 1], ['all'],
        ],
        policies: [
            ['set', initial], ['open', 8, 1], ['policy', ['keep', 'defer']], ['set', initial],
            ['open', 8, 1], ['policy', ['defer', 'keep']], ['set', initial], ['edit', 7, 10, ''],
            ['open', 22, -1], ['policy', ['defer', 'keep', 'hide', 'defer'], [0, 0, 'x']],
        ],
    };
    console.log(JSON.stringify({lint: pin('lint').integrity, view: pin('view').integrity, lines: lines.map(units),
        specs: specs.map(([from, to, message], i) => [from, to, units(message), units(diagnostics[i].actions[0].name)])}));
    for (const [name, ops] of Object.entries(cases)) {
        const view = {
            state: EditorState.create({doc: Text.of(lines), extensions: [EditorState.lineSeparator.of('||'), policy.of([]), filter.of([])]}),
            dom: {addEventListener() {}, removeEventListener() {}},
            dispatch(spec) { this.state = this.state.update(spec).state; },
        };
        let plugin;
        const rendered = new Map();
        for (const op of ops) {
            const [kind, a, b, c] = op;
            let changes;
            switch (kind) {
                case 'set':
                    changes = b;
                    view.dispatch({...setDiagnostics(view.state, a.map(i => diagnostics[i])), changes: b && edit(b)});
                    break;
                case 'open':
                    if (view.state.field(lintHover.active, false)) {
                        plugin ??= view.state.facet(hoverPlugin)[0].create(view);
                        plugin.activateHover(view, a, b);
                    }
                    break;
                case 'close': view.dispatch({effects: closeHoverTooltip(lintHover)}); break;
                case 'all': view.dispatch({effects: closeHoverTooltips}); break;
                case 'select': view.dispatch({selection: {anchor: a}}); break;
                case 'edit': changes = [a, b, c]; view.dispatch({changes: edit(changes)}); break;
                case 'policy':
                    changes = b;
                    view.dispatch({effects: policy.reconfigure(a.map(name => policies[name])), changes: b && edit(b)});
                    break;
                case 'filter':
                    view.dispatch({effects: filter.reconfigure(linter(null, {tooltipFilter: rows => a === 'empty' ? [] :
                        [rows[1], diagnostics[4], rows[0], diagnostics[3]]}))});
                    break;
                case 'press': {
                    const [tip] = view.state.field(lintHover.active);
                    const button = rendered.get(tip.create).dom.children[a].children[1];
                    let prevented = false;
                    now = b;
                    button.onmousedown({preventDefault() { prevented = true; }});
                    assert.ok(prevented);
                    break;
                }
                default: throw Error(kind);
            }
            const active = view.state.field(lintHover.active, false);
            assert.deepEqual(view.state.facet(showHoverTooltip), active ?? []);
            const tip = active?.[0];
            if (tip && !rendered.has(tip.create)) rendered.set(tip.create, {id: rendered.size, dom: tip.create().dom});
            const display = tip && rendered.get(tip.create);
            const {anchor, head} = view.state.selection.main;
            console.log(JSON.stringify({name, op: kind === 'edit' ? [kind] : changes ? [kind, a] : op,
                changes: changes && [changes[0], changes[1], units(changes[2])], installed: !!active,
                tip: tip ? [display.id, tip.pos, tip.end, tip.above, !!tip.arrow, display.dom.children.map(li =>
                    li.children.map(child => units(child.textContent)))] : null,
                selection: [anchor, head], hides: logs.splice(0), actions: actions.splice(0)}));
        }
        plugin?.destroy();
    }
    console.error(`Verified ${installed.size} pinned offline archives.`);
} finally {
    Date.now = realNow;
    rmSync(root, {recursive: true, force: true});
}
