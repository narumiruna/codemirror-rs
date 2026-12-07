// Inspect the registered editor, then follow its controller relation, not a
// private GPUI ID or model projection. Only use the replay's private bus.
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
const bus=process.env.AT_SPI_BUS_ADDRESS;assert.ok(bus?.startsWith(`unix:path=${process.env.XDG_RUNTIME_DIR}/at-spi/`));
const call=([dest,path],method,...args)=>execFileSync('gdbus',['call','--address',bus,'--dest',dest,'--object-path',path,'--method',method,'--',...args.map(String)],{encoding:'utf8',timeout:1600}).trim();
const api='org.a11y.atspi.', acc=(n,m,...args)=>call(n,api+'Accessible.'+m,...args);
const kids=n=>[...acc(n,'GetChildren').matchAll(/\('([^']+)', (?:objectpath )?'([^']+)'\)/g)].map(m=>m.slice(1));
const find=n=>{if(acc(n,'GetRole')==='(uint32 79,)')return n;for(const c of kids(n)){const entry=find(c);if(entry)return entry;}};
const edit=find(['org.a11y.atspi.Registry','/org/a11y/atspi/accessible/root']);assert.ok(edit,'mounted editor entry');
const rel=acc(edit,'GetRelationSet');const list=/\(uint32 3, \[\('([^']+)', (?:objectpath )?'([^']+)'\)/.exec(rel)?.slice(1);
const value=/^\('(.*)',\)$/.exec(call(edit,api+'Text.GetText',0,-1))[1];
const attr=(n,key)=>/<'([^']*)'>/.exec(call(n,'org.freedesktop.DBus.Properties.Get',api+'Accessible',key))?.[1]??'';
const name=n=>attr(n,'Name');
const rows=list?kids(list).filter(n=>acc(n,'GetRole')==='(uint32 32,)'):[];
const state=n=>Number(/uint32 (\d+)/.exec(acc(n,'GetState'))[1]);
const selected=rows.filter(n=>state(n)&(1<<23));if(list){assert.equal(acc(list,'GetRole'),'(uint32 98,)');assert.equal(selected.length,1);assert.ok(state(selected[0])&(1<<12),'active option has accessibility focus');}
console.log(`ax ${value} controls=${list?name(list):'-'} rows=${rows.map(name).join(',')} selected=${selected.map(name).join(',')||'-'} description=${selected[0]&&attr(selected[0],'Description')||'-'}`);
