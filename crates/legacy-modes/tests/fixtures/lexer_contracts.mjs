// node lexer_contracts.mjs <archive directory>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {dirname, join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'legacy-lexer.'));
try {
    const {install, load} = pinnedModules(resolve(process.argv[2]), scratch, {offline:true});
    const dir = join(dirname(install('@codemirror/legacy-modes').path), 'mode');
    const mode = name => import(pathToFileURL(join(dir, name+'.js')));
    const {mkPython} = await mode('python'), {clike} = await mode('clike');
    const {simpleMode} = await mode('simple-mode');
    const {StringStream} = await load('@codemirror/streamparser');
    const units = s => Array.from({length:s.length}, (_,i)=>s.charCodeAt(i));
    for (const [factory, name, patterns, slots, lines] of [
        ['python','precedence', [/^(?=aa)(a)\1/, /^b(?=b)/, /^c{2}/, /^d{2}/, /^e/i, /^:/, /^;/, /^(?<x>[f-z])\k<x>*/i],
            {singleOperators:0,doubleOperators:1,doubleDelimiters:2,tripleDelimiters:3,operators:4,delimiters:5,singleDelimiters:6,identifiers:7}, ['aa bb cc dd E : ; + kkk Xa', '@fff']],
        ['python','halves', [/^\p{Surrogate}/u, /^\uDC00/, /^@|^\./, /^(?:[a-z]+|\uD83E\uDDEA)/u],
            {singleOperators:0, operators:1,singleDelimiters:2,identifiers:3}, ['@hello.abc 🧪 \ud800 x\udc00']],
        ['python','shared-sticky', [/^\w/y, /:/g], {singleOperators:0,identifiers:0,delimiters:1}, ['@xyx_ kxz : i:x','@hi']],
        ['python','global-offset', [/z+/g, /\uDC00/], {operators:0,identifiers:1}, ['abczz \udc00x']],
        ['python','empty', [/(?=x)/], {identifiers:0}, ['x']],
        ['clike','character-tests', [/^[#\ud800]/u,/^(?:#(\w)\1|\ud800)/u,/^\p{Surrogate}$/u,/^[@:]/gy,/^\w$/gy,/^\p{Surrogate}$/u],
            {numberStart:0,number:1,isPunctuationChar:2,isOperatorChar:3,isIdentifierChar:4,dontIndentStatements:5}, ['\udc00','  x::abc #kk #ab @@//q','🧪 \ud800']],
        ['clike','aliases', [/[\w=]/gy,/z+/g,/(?<=^)\uDDEA/u], {numberStart:0,isOperatorChar:0,number:1,isPunctuationChar:2,isIdentifierChar:0,dontIndentStatements:0}, ['Azz=za A=A🙂xx','K']],
        ['clike','empty', [/x/,/(?=x)/], {numberStart:0,number:1}, ['x']],
    ]) {
        const config = Object.fromEntries(Object.entries(slots).map(([k,i])=>[k,patterns[i]]));
        const parser = factory==='python' ? mkPython(config) : clike(config);
        const state = parser.startState(2), trace=[];
        for (const line of lines) {
            const stream = new StringStream(line,4,2);
            const indices = ()=>patterns.map(p=>p.lastIndex);
            trace.push(['indent',parser.indent(state,line.trimStart(),{unit:2}),indices()]);
            let stalls=0;
            while (!stream.eol() && stalls<10) {
                stream.start=stream.pos;
                const style=parser.token(stream,state)??null;
                trace.push([stream.start,stream.pos,style,indices()]);
                stalls = stream.start===stream.pos ? stalls+1 : 0;
            }
        }
        console.log(JSON.stringify({factory,name,patterns:patterns.map(p=>[p.source,p.flags]), slots,lines:lines.map(units),trace}));
    }
    const parser = simpleMode({start:[{regex:/(a)(b)(cc)/,token:['keyword','number','atom'],push:'body',indent:true}],
        body:[{regex:/!/,token:'operator',pop:true,dedent:true}]});
    const stream = new StringStream('abcc!',4,2), state=parser.startState(), trace=[];
    const step = (s,st) => {s.start=s.pos; try {const style=parser.token(s,st); trace.push([s.start,s.pos,style,parser.indent(st,'')]);}
        catch(e) {assert.ok(e instanceof TypeError); trace.push(['error',s.pos]);}};
    step(stream,state);
    const other = new StringStream(stream.string,4,2), copy=parser.copyState(state); other.pos=stream.pos;
    step(other,copy); step(stream,state); step(other,copy); step(stream,state);
    console.log(JSON.stringify({name:'pending',trace}));
    const empty=simpleMode({start:[{regex:/(?=x)/,indent:true,token:'atom'},{regex:/x/,token:'keyword'}]});
    const s=new StringStream('x',4,2), st=empty.startState();
    console.log(JSON.stringify({name:'empty-rule',attempts:Array.from({length:10},()=>[empty.token(s,st),s.pos,empty.indent(st,'')])}));
} finally {rmSync(scratch,{recursive:true,force:true});}
