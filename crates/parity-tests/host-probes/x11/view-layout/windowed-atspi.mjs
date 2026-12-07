import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {readFileSync} from 'node:fs';
import {setTimeout as wait} from 'node:timers/promises';
const address=process.env.AT_SPI_BUS_ADDRESS;
assert.ok(address?.startsWith(`unix:path=${process.env.XDG_RUNTIME_DIR}/at-spi/`));
const root=['org.a11y.atspi.Registry','/org/a11y/atspi/accessible/root'];
function call([bus,path],method,...args){return execFileSync('gdbus',['call','--address',address,'-d',bus,'-o',path,'-m',method,'--',...args],{encoding:'utf8',timeout:1500});}
const ax='org.a11y.atspi.Accessible';
function buttons(n=root){
    if(call(n,ax+'.GetRole').includes('uint32 43,')) return [/<'([^']*)'>/.exec(call(n,'org.freedesktop.DBus.Properties.Get',ax,'Name'))[1]];
    return [...call(n,ax+'.GetChildren').matchAll(/\('([^']+)', (?:objectpath )?'([^']+)'\)/g)].flatMap(m=>buttons(m.slice(1)));
}
const drive=(...args)=>execFileSync('./drive',[process.argv[2],...args],{timeout:2500});
const lines=prefix=>readFileSync('windowed.log','utf8').split('\n').filter(l=>l.startsWith(prefix));
let y0,scroll0;
for (const [phase,key] of [['initial'],['near','F1'],['clicked'],['mapped','F2'],['updated','F3'],['equal','F3'],['tall','F9'],['short','F10'],['far','F4'],['back','F1'],['removed','F5']]) {
    if(key) drive('key',key);
    if(phase==='clicked') drive('chip',...lines('point ').at(-1).split(' ').slice(1));
    await wait(150);
    const before=lines('frame ').length;drive('key','F6');
    for(let i=0;i<40&&lines('frame ').length===before;i++) await wait(30);
    const [,gap,row,mount,update,drop,clicks,head,scroll,y]=lines('frame ')[before].split(' ');
    const names=buttons(); assert.ok(names.length<=1);
    console.log(`${phase} gap=${gap} row=${row} chip=${names[0]??'-'} mount=${mount} update=${update} drop=${drop} clicks=${clicks} head=${head}`);
    if(phase==='near'){y0=+y;scroll0=+scroll;}
    if(['mapped','tall','short'].includes(phase)){console.log(`anchor dy=${y-y0} scroll=${scroll-scroll0}`);y0=+y;scroll0=+scroll;}
}
function editor(n=root){
    if(call(n,ax+'.GetRole').includes('uint32 79,')) return n;
    for(const m of call(n,ax+'.GetChildren').matchAll(/\('([^']+)', (?:objectpath )?'([^']+)'\)/g)){const found=editor(m.slice(1));if(found) return found;}
}
drive('key','F7'); await wait(200);
for(const phase of ['text','select']) {
    const field=editor(); assert.ok(field);
    if(phase==='select') {assert.equal(call(field,'org.a11y.atspi.Text.SetSelection','0','3','6').trim(),'(true,)');await wait(200);}
    const value=/^\('(.*)',\)$/.exec(call(field,'org.a11y.atspi.Text.GetText','0','-1').trim())[1];
    const [,from,to]=/^\((\d+), (\d+)\)$/.exec(call(field,'org.a11y.atspi.Text.GetSelection','0').trim());
    const flags=Number(/uint32 (\d+)/.exec(call(field,ax+'.GetState'))[1]);
    const count=lines('ax-units ').length;drive('key','F8');for(let i=0;i<40&&lines('ax-units ').length===count;i++) await wait(25);
    const [,units,raw]=lines('ax-units ')[count].split(' ');
    console.log(`ax ${phase} focus=${Boolean(flags&1<<12)} multiline=${Boolean(flags&1<<17)} editable=${Boolean(flags&1<<7)} value="${value}" selection=${from}..${to} units=${units} raw=${raw}`);
}
drive('key','F12');
