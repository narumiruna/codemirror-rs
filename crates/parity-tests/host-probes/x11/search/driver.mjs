import assert from 'node:assert/strict';
import {execFileSync, spawn} from 'node:child_process';
import {readFileSync} from 'node:fs';
import {setTimeout as delay} from 'node:timers/promises';
const address = process.env.AT_SPI_BUS_ADDRESS;
assert.ok(address?.startsWith(`unix:path=${process.env.XDG_RUNTIME_DIR}/at-spi/`));
const drive = (...args) => execFileSync('./search-input',[process.argv[2],...args],{encoding:'utf8'}).trim();
const root = ['org.a11y.atspi.Registry','/org/a11y/atspi/accessible/root'];
const ax = 'org.a11y.atspi.Accessible';
const standard = process.argv[3] === 'standard';
function call([dest,path],method,...args) {
    return execFileSync('gdbus',['call','--address',address,'-d',dest,'-o',path,'-m',method,...args],{encoding:'utf8',timeout:1500});
}
function fields(node=root, result={}) {
    const name=call(node,'org.freedesktop.DBus.Properties.Get',ax,'Name');
    const label=/<\x27(Editor|Find|First|Second|Focused panel|Sibling panel)\x27>/.exec(name)?.[1];
    if (label) result[label]=node;
    else if (standard && Number(/uint32 (\d+)/.exec(call(node,ax+'.GetState'))?.[1]) & 1<<17) result.Editor=node;
    for (const m of call(node,ax+'.GetChildren').matchAll(/\('([^']+)', (?:objectpath )?'([^']+)'\)/g)) fields(m.slice(1),result);
    return result;
}
async function until(test) {
    for (let i=0;i<50;i++) { if (await test()) return; await delay(50); }
    throw new Error('Private Search scene did not reach checkpoint');
}
const focus = node => !!(Number(/uint32 (\d+)/.exec(call(node,ax+'.GetState'))[1]) & 1<<12);
if (process.argv[3] === 'views') {
    await until(() => fields().First && fields().Second);
    const {First, Second} = fields();
    drive('F1'); await until(() => focus(First) && !focus(Second));
    function bounds(node) {
        const extents = call(node, 'org.a11y.atspi.Component.GetExtents', '0');
        const m = /\((-?\d+), (-?\d+), (\d+), (\d+)\)/.exec(extents);
        assert.ok(m && +m[3] > 0 && +m[4] > 0, extents);
        return {x: +m[1] + (+m[3] >> 1), y: +m[2] + (+m[4] >> 1), top: +m[2], bottom: +m[2] + +m[4]};
    }
    async function panels(topEditor, bottomEditor) {
        drive('F3');
        await until(() => {
            const nodes = fields();
            return nodes['Focused panel'] && nodes['Sibling panel'] &&
                bounds(nodes['Focused panel']).bottom <= bounds(nodes[topEditor]).top &&
                bounds(nodes['Sibling panel']).top >= bounds(nodes[bottomEditor]).bottom;
        });
        for (const name of ['Sibling panel', 'Focused panel']) {
            const {x, y} = bounds(fields()[name]);
            drive('click', String(x), String(y));
            await until(() => !fields()[name]);
        }
    }
    await panels('First', 'Second');
    drive('F4'); await until(() => focus(Second) && !focus(First) && !fields()['Focused panel']);
    await panels('Second', 'First');
    console.log('Search custom panels: measured sides and owner-bound clicks in both focus orders.');
    drive('F12');
    process.exit(0);
}
await until(()=>fields().Editor);
const editor=fields().Editor;
const monitor=spawn('gdbus',['monitor','--address',address,'--dest',editor[0]],{stdio:['ignore','pipe','inherit']});
let signals=''; monitor.stdout.setEncoding('utf8').on('data',s=>signals+=s);
const messages=()=>[...signals.matchAll(/org\.a11y\.atspi\.Event\.Object\.Announcement[^\n]*?<(?:'([^']*)'|"([^"]*)")>/g)].map(m=>m[1]??m[2]);
const oracle = readFileSync(new URL('./browser.txt',import.meta.url),'utf8').trim().split('\n').map(JSON.parse);
let index = 0;
const expectedMessages = [];
async function checkpoint(label, ...keys) {
    const [phase, owner, expected, notices] = oracle[index++];
    assert.equal(phase,label);
    drive(...keys);
    await until(()=>{
        const f=fields();
        return owner==='find' ? f.Find && focus(f.Find) && !focus(f.Editor) : !f.Find && focus(f.Editor);
    });
    if (expected.length) {
        let actual;
        try { await until(()=>{
            actual=drive(standard ? 'stock-pixels' : 'pixels').split('\n').map(row=>row.split(',').map(band=>{
                const [x,color]=band.split(':'); return [+x,color];
            }));
            return expected.every((row,r)=>row.length===actual[r].length && row.every(([x,color],i)=>
                color===actual[r][i][1] && actual[r][i][0]===x));
        }); } catch {throw new Error(label+' screenshot differs: '+JSON.stringify(actual));}
    }
    expectedMessages.push(...notices);
    if (notices.length) await until(()=>messages().length>=expectedMessages.length);
    assert.deepEqual(messages(),expectedMessages,label+' platform announcements');
}
try {
    await until(()=>signals.includes('Monitoring signals'));
    drive('F1'); await until(()=>focus(fields().Editor));
    await checkpoint('open','ctrl-f');
    await checkpoint('bidi-first','F3'); await checkpoint('bidi-second','F3');
    await checkpoint('selection-only','ctrl-a','q','F3');
    await checkpoint('wrapped','ctrl-a',...'cdefab','F3');
    await checkpoint('repeat','F3');
    await checkpoint('miss','ctrl-a','q','F3'); await checkpoint('closed','Escape');
    await delay(150); assert.deepEqual(messages(),expectedMessages,'no announcement on a miss');
    console.log(`Search ${standard ? 'NativeEditor' : 'byte host'}: AT-SPI editor → Find → editor; bidi, selection-only and wrapped pixels; four announcements, silent miss.`);
    drive('F12');
} finally { monitor.kill(); }
