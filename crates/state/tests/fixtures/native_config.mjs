// Capture: node native_config.mjs ARCHIVES
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const dir=mkdtempSync(join(tmpdir(),'state-native-'));
try {
    const {load}=pinnedModules(resolve(process.argv[2]),dir,{offline:true});
    const {combineConfig}=await load('@codemirror/state');
    const cases=[
        ['intl',1234.5,'de-DE',{minimumFractionDigits:2}],
        ['intl',-1000123.45,'en-IN',{style:'currency',currency:'INR'}],
        ['intl',0.12345,'fr',{style:'percent',maximumFractionDigits:1}],
        ['intl',-.1,'ar-EG-u-nu-arab',{useGrouping:false,maximumFractionDigits:0}],
        ['intl',1.05,{0:'de',length:1},{roundingMode:'halfExpand',maximumFractionDigits:1}],
        ['intl',12,'en',{observe:{style:'bad',currency:'USD',signDisplay:'never'}}],
        ['intl',12,'xx@',{observe:{style:'decimal'}}],
        ['intl',12,'en',{observe:{minimumIntegerDigits:0,maximumFractionDigits:2}}],
        ['intl',12,'en',{observe:{maximumFractionDigits:-1,roundingMode:'ceil',compactDisplay:'short'}}],
        ['intl',12,'en',{observe:{notation:'compact',useGrouping:'bad',signDisplay:'never'}}],
        ['intl',12,'xx@',{}],['intl',12,'en',{style:'unit'}],['intl',12,'en',{maximumFractionDigits:-1}],
        ['replaceAll','baa',{pattern:'[ab]',flags:'g'},{callback:true}],
        ['replaceAll','b😀ab',{pattern:'(?<letter>a)?(b)',flags:'gu'},{callback:true}],
        ['replaceAll','a😀b',{pattern:'(?:)',flags:'gu'},'!'],
        ['replaceAll','a😀b',{pattern:'(?:)',flags:'g'},'!'],
        ['replaceAll','abb',{pattern:'(?<A>a)?(b)',flags:'g'},"$$,$&,$`,$',$1,$02,$0,$20,$<A>,$<B>"],
        ['replaceAll','a😀b','','|'],['replaceAll','abc','b',"$$-$&-$`-$'-$1"],
        ['replaceAll','abb',{pattern:'b',flags:''},'!'],
        ['replaceAll','abb',{pattern:'b',flags:'g'},{callback:'throw'}],
        ['replace','a😀a','a','x'],
        ['replaceAll',{units:[0xd800,0xd800,0xdc01,0xdc00]},{pattern:'.',flags:'gu'},'[$&]'],
        ['replaceAll',{units:[0xd800,0xd800,0xdc01,0xdc00]},{units:[0xdc00]},'x'],
        ['replaceAll','😀a',{pattern:'[\\p{Emoji}]',flags:'gv'},'!'],
        ['replaceAll','ab_a',{pattern:'[ab]',flags:'gy'},'X'],
        ['Number',0,{boxedBigInt:'9007199254740993'},1],['Number',0,{symbol:'tag'},1],
        ['toFixed',1.125,{bigint:'2'},1],
        ['intl',{number:'-0'},'en',{signDisplay:'always'}],['intl',{number:'Infinity'},'de',{}],['intl',{number:'NaN'},'en',{}],
        ...[['at',-2,1],['charAt',2,1],['charCodeAt',2,1],['codePointAt',1,2],['at',100,1],
            ['concat',1,'Z'],['endsWith','b',4],['includes','😀',1],['indexOf','b',0],['lastIndexOf','',19],
            ['startsWith','a',0],['includes',{pattern:'a',flags:'g'},1],['repeat',-1,0],['repeat',2,1],
            ['padStart',8,'xy'],['padEnd',8,'xy'],['isWellFormed',0,1],['toWellFormed',0,1],
            ['fromCodePoint',128512,65],['fromCharCode',-1,65537]].map(([op,a,b])=>[op,'a😀b',a,b]),
        ...['trim','trimStart','trimEnd','trimLeft','trimRight'].map(op=>[op,'\ufeff a \u00a0',1,2]),
        ...['normalize','toUpperCase','toLowerCase'].map(op=>[op,'e\u0301ßΟΣ','NFC',0]),
        ...['anchor','big','blink','bold','fixed','fontcolor','fontsize','italics','link','small','strike','sub','sup'].map(op=>[op,'hi','x"y',1]),
        ['parseFloat',0,'\ufeff-1.25e2rest',10],['parseFloat',0,'-0.e+',10],['parseFloat',0,'+Infinityy',10],
        ['parseFloat',0,'.nan',10],['parseInt',0,'-0x100suffix',0],['parseInt',0,'1011rest',2],['parseInt',0,'zz',36],['parseInt',0,'111',4294967298],
    ];
    const units=s=>Array.from({length:s.length},(_,i)=>s.charCodeAt(i));
    for (const [op,box,a,b] of cases) {
        const decode=x=>x?.units?String.fromCharCode(...x.units):x?.number?Number(x.number):x?.boxedBigInt?Object(BigInt(x.boxedBigInt)):x?.bigint?BigInt(x.bigint):x?.symbol?Symbol(x.symbol):x;
        const receiver=Object(decode(box)), method=op==='intl'? Number.prototype.toLocaleString : op==='Number'?Number:Number[op] ?? String[op] ?? String.prototype[op];
        let events=[],result;
        const current=a?.pattern!==undefined? new RegExp(a.pattern,a.flags):decode(a);
        const next=b?.callback?function(...args) {
            events.push([this===undefined,...args]);
            if(b.callback==='throw')throw new RangeError('replacement');
            return String(args.at(typeof args.at(-1)==='object' ? -3 : -2));
        }:b?.observe ? Object.defineProperties({},Object.fromEntries(Object.entries(b.observe).map(([k,v])=>[k,{get(){events.push(k);return v;}}]))) : b;
        try {
            let x=combineConfig([{x:current},{x:next}],{},Object.assign(receiver,{x:method})).x;
            result=typeof x==='number'? (Object.is(x,-0)?'-0':String(x)):typeof x==='boolean'?x:x===undefined?null:units(x);
        }catch(e){result={error:e.name};}
        console.log(JSON.stringify({op,box,a,b,events,result}));
    }
} finally {rmSync(dir,{recursive:true,force:true});}
