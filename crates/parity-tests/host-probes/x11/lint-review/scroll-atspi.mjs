// Run only inside the replay's private X11 display and accessibility bus.
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {readFileSync} from 'node:fs';
import {setTimeout as delay} from 'node:timers/promises';

const address = process.env.AT_SPI_BUS_ADDRESS;
assert.ok(address?.startsWith(`unix:path=${process.env.XDG_RUNTIME_DIR}/at-spi/`));
const oracle = readFileSync(new URL('scroll.jsonl', import.meta.url),'utf8').trim().split('\n').map(JSON.parse);
const input = cmd => execFileSync('./lint-review-input',[process.argv[2], `scroll-${cmd}`], {encoding:'utf8', timeout:3000}).trim();
const root = ['org.a11y.atspi.Registry', '/org/a11y/atspi/accessible/root'];
const ax = 'org.a11y.atspi.Accessible';
function call([dest,path], method, ...args) {
    return execFileSync('gdbus', ['call','--address',address,'-d',dest,'-o',path,'-m',method,...args], {encoding:'utf8',timeout:1500});
}
const children = node => [...call(node, ax+'.GetChildren').matchAll(/\('([^']+)', (?:objectpath )?'([^']+)'\)/g)].map(m => m.slice(1));
const role = node => Number(/uint32 (\d+)/.exec(call(node, ax+'.GetRole'))[1]);
const state = node => Number(/uint32 (\d+)/.exec(call(node, ax+'.GetState'))[1]);
const name = node => /<'([^']*)'>/.exec(call(node, 'org.freedesktop.DBus.Properties.Get', ax, 'Name'))?.[1];
function controls(node=root, found={}) {
    switch (role(node)) {
    case 98: found.list=node; break; // ATSPI_ROLE_LIST_BOX
    case 43: found.close=node; break; // PUSH_BUTTON
    case 79: found.editor=node; break; // ENTRY
    default: for (const child of children(node)) controls(child,found);
    }
    return found;
}
async function until(f, label) {
    for (let i=0; i<40; i++) { const v=f(); if (v) return v; await delay(40); }
    throw new Error(`timeout: ${label}`);
}
await until(() => controls().list, 'mounted listbox');
const keys = {publish:'F7', end:'End', 'tall-top':'Up', above:'Up', 'tall-bottom':'Down', mapped:'F2',
    editor:'Return', removed:'BackSpace', refocus:'refocus', home:'Home', language:'F6', last:'refocus End', 'no-successor':'Return BackSpace', 'no-active':'refocus Next', clear:'F5'};
const snapshots = () => readFileSync('lint-panel.log','utf8').split('\n').filter(l => l.startsWith('snapshot '));
for (const [i, expected] of oracle.entries()) {
    const {phase} = expected;
    if (i) for (const cmd of keys[phase].split(' ')) input(cmd);
    // Read every scanline at the unoccluded right edge of the list. No selected
    // color is permitted above or below the expected clipped band.
    const wanted = expected.band.length ? expected.band.join(' ') : '-1 -1';
    await until(() => input('band') === wanted, `${phase} selected pixels ${wanted}`);
    input('F4');
    const [,offset,anchor,head,owner] = (await until(() => snapshots()[i],phase)).split(' ');
    const {list, close, editor} = controls();
    assert.ok(list && close && editor, `${phase}: missing platform control`);
    const rows = children(list);
    assert.ok(rows.every(row => role(row) === 32)); // LIST_ITEM
    const states = rows.map(state);
    const selected = rows.filter((_,i) => states[i] & 1<<23);
    assert.equal(selected.length, expected.selected === null ? 0 : 1, phase);
    // AccessKit exposes the focused list's active descendant as platform focus.
    const focused = states.flatMap((s,i) => s & 1<<12 ? [rows[i]] : []);
    assert.deepEqual(focused, owner === 'list' ? selected : [], phase+' active descendant');
    assert.equal(Boolean(state(list) & 1<<12), owner === 'list' && !selected.length, phase+' list focus');
    assert.equal(Boolean(state(editor) & 1<<12), owner === 'editor', phase+' editor focus');
    const band = input('band').split(' ').map(Number);
    const actual = {phase, scroll:Number(offset) || 0, band:band[0]<0 ? [] : band, selection:[+anchor,+head], owner,
        list:name(list), close:name(close), count:rows.length, first:name(rows[0]), selected:selected.length ? name(selected[0]) : null};
    assert.deepEqual(actual, expected);
    console.log(JSON.stringify(actual));
}
input('F12');
