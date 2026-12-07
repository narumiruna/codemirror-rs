import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {readFileSync} from 'node:fs';
import {setTimeout as delay} from 'node:timers/promises';

const [windowId] = process.argv.slice(2);
const address = process.env.AT_SPI_BUS_ADDRESS;
assert.ok(windowId && address?.startsWith(`unix:path=${process.env.XDG_RUNTIME_DIR}/at-spi/`), 'use a private accessibility bus and X11 window');
const registry = ['org.a11y.atspi.Registry','/org/a11y/atspi/accessible/root'];
const interfaceName = 'org.a11y.atspi.';
function dbus([bus, path], method, ...args) {
    return execFileSync('gdbus', ['call','--address',address,'--dest',bus,'--object-path',path,'--method',method,'--', ...args.map(String)], {
        encoding:'utf8', timeout:1500,
    }).trim();
}
function call(node, method, ...args) {
    return dbus(node, interfaceName + method, ...args);
}
function children(node) {
    return [...call(node,'Accessible.GetChildren').matchAll(/\('([^']+)', (?:objectpath )?'([^']+)'\)/g)].map(([,bus,path]) => [bus,path]);
}
function name(node) {
    return /<'([^']*)'>/.exec(dbus(node,'org.freedesktop.DBus.Properties.Get',interfaceName + 'Accessible','Name'))?.[1];
}
function fields() {
    const result = new Map();
    function walk(node) {
        const label = name(node);
        if (label === 'Editor' || label === 'Find') {
            result.set(label,node);
            return;
        }
        for (const child of children(node)) walk(child);
    }
    for (const app of children(registry)) walk(app);
    return result;
}
function keys(command) {
    execFileSync('./probe-window',[windowId,command],{timeout:command === 'focus' ? 12000 : 2500});
}
function report(phase, nodes = fields()) {
    for (const label of ['Editor','Find']) {
        const node = nodes.get(label);
        const key = label.toLowerCase();
        if (!node) {
            assert.equal(label,'Find');
            console.log(`ax=${phase}/${key} missing`);
            continue;
        }
        assert.equal(call(node,'Accessible.GetRole'), '(uint32 79,)'); // AT-SPI Entry.
        const state = Number(/uint32 (\d+)/.exec(call(node,'Accessible.GetState'))[1]);
        assert.ok(state & 1 << 7, 'editable');
        const focus = Boolean(state & 1 << 12);
        const multiline = Boolean(state & 1 << 17);
        const [, text] = /^\('(.*)',\)$/.exec(call(node,'Text.GetText',0,-1));
        const n = call(node,'Text.GetNSelections');
        const selection = n === '(0,)'
            ? Array(2).fill(/<(\d+)>/.exec(dbus(node,'org.freedesktop.DBus.Properties.Get',interfaceName + 'Text','CaretOffset'))[1])
            : /^\((\d+), (\d+)\)$/.exec(call(node,'Text.GetSelection',0)).slice(1);
        const placeholder = /'placeholder-text': '([^']*)'/.exec(call(node,'Accessible.GetAttributes'))?.[1] ?? '';
        console.log(`ax=${phase}/${key} name=${label} multiline=${multiline} focused=${focus} text=${JSON.stringify(text)} selection=${selection.join('..')} placeholder=${JSON.stringify(placeholder)}`);
    }
}
keys('focus');
let nodes;
for (let i = 0; i < 25; i++) {
    nodes = fields();
    if (nodes.has('Editor')) break;
    await delay(100);
}
assert.ok(nodes.has('Editor'),'expected text input on the private accessibility bus');
report('initial',nodes);
assert.equal(call(nodes.get('Editor'),'Text.SetSelection',0,5,6),'(true,)');
await delay(150);
report('selected');
keys('open-find');
report('open');
keys('clear-find');
report('empty');
keys('close-find');
report('closed');
// Use the editable node's controller relation, not a search for a popup by name.
for (const [command, phase] of [['completion-ime','completion'], ['next-option','moved'],
    ['preedit','preedit'], ['commit-e','commit'], ['commit-e','ordinary']]) {
    keys(command);
    const editor = fields().get('Editor');
    const text = /^\('(.*)',\)$/.exec(call(editor,'Text.GetText',0,-1))[1];
    const state = node => Number(/uint32 (\d+)/.exec(call(node,'Accessible.GetState'))[1]);
    const focused = node => Boolean(state(node) & 1 << 12);
    const relations = call(editor,'Accessible.GetRelationSet');
    const open = phase !== 'ordinary';
    const controls = /\(uint32 3, \[\('([^']+)', (?:objectpath )?'([^']+)'\)/.exec(relations);
    assert.equal(Boolean(controls), open, `${phase}: ${relations}`);
    let selected = '-';
    if (controls) {
        const list = controls.slice(1);
        assert.equal(name(list), 'Completions');
        assert.equal(call(list,'Accessible.GetRole'), '(uint32 98,)'); // ATSPI_ROLE_LIST_BOX
        const rows = children(list);
        assert.ok(rows.every(row => call(row,'Accessible.GetRole') === '(uint32 32,)')); // List item.
        assert.deepEqual(rows.map(name), ['alpha', 'alpine']);
        const selectedRows = rows.filter(row => state(row) & 1 << 23); // ATSPI_STATE_SELECTED
        assert.equal(selectedRows.length, 1);
        // AccessKit exposes the editor's active descendant as AT-SPI focus.
        assert.ok(focused(selectedRows[0]), 'active option must have accessibility focus');
        selected = name(selectedRows[0]);
    } else {
        assert.ok(focused(editor), 'focus must return to the accessible editor');
    }
    let composing = false;
    if (phase === 'preedit' || phase === 'commit') {
        const log = readFileSync('native-atspi.log', 'utf8');
        const event = log.split('\n').findLast(line => line.startsWith(`event=${phase} `));
        assert.ok(event?.includes(`text=${text} `), `${phase}: no matching platform text callback`);
        composing = !event.endsWith(' mark=-');
    }
    console.log(`ax=${phase} text=${JSON.stringify(text)} focused=true controls=${open ? 'listbox' : '-'} selected=${selected} composing=${composing}`);
}
keys('quit');
