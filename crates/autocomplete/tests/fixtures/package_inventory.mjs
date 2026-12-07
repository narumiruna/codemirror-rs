// Run with the offline archive directory as the only argument.
import assert from 'node:assert/strict';
import {mkdtempSync,readFileSync,rmSync,appendFileSync} from 'node:fs';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {fileURLToPath} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const tmp=mkdtempSync(join(tmpdir(),'completion-inventory-'));
try {
  const name='@codemirror/autocomplete',pins=pinnedModules(process.argv[2],tmp,{offline:true});
  const manifest=JSON.parse(readFileSync(new URL('../../../../docs/codemirror-upstream-exports.json',import.meta.url)));
  const pkg=manifest.packages.find(p=>p.name===name);assert.equal(pkg.version,'6.20.4');
  const {url}=pins.install(name), ac=await pins.load(name),exports=Object.keys(ac);
  assert.deepEqual(exports,pkg.modules[0].exports);
  const types=readFileSync(new URL('index.d.ts',url),'utf8');
  const declarations=Object.fromEntries(['Completion','CompletionSection','CompletionResult','CompletionConfig','CloseBracketConfig'].map(type=>{
    const body=types.split(`interface ${type} {`)[1].split('\n}')[0];
    return [type,[...body.matchAll(/^    (\w+)\??[:(]/gm)].map(m=>m[1])];
  }));
  // Read the actual combined facet from a state with the public extension.
  appendFileSync(fileURLToPath(url),'\nexport {completionConfig as inventoryFacet};\n');
  const {inventoryFacet,autocompletion}=await import(`${url}?installed-config`),{EditorState}=await pins.load('@codemirror/state');
  const config=EditorState.create({extensions:[autocompletion()]}).facet(inventoryFacet);
  assert.deepEqual(Object.keys(config).sort(),declarations.CompletionConfig.slice().sort());
  console.log(JSON.stringify({name,version:pkg.version,integrity:pkg.verifiedIntegrity,exports,typeExports:types.match(/export type \{ (.*?) \};/)[1].split(', '),context:Object.getOwnPropertyNames(ac.CompletionContext.prototype).filter(n=>n!=='constructor'),declarations,defaults:Object.fromEntries(Object.entries(config).map(([k,v])=>[k,typeof v==='function'?'callback':v]))},null,2));
}finally{rmSync(tmp,{recursive:true,force:true});}
