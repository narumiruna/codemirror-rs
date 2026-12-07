// From repository root: fnm exec --using=26.11.1 node crates/stream-parser/tests/fixtures/stream_pin.mjs
import assert from 'node:assert/strict';
import {mkdtempSync, readFileSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {createRequire} from 'node:module';
import {dirname, join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.versions.node, '26.11.1');
assert.equal(process.versions.v8, '14.6.202.34-node.37');
assert.equal(process.versions.icu, '78.3');
assert.equal(process.versions.unicode, '17.0');
const dir = mkdtempSync(join(tmpdir(), 'stream-pin-'));
const R = String.raw;
const units = s => s == null ? null : Array.from({length:s.length}, (_,i) => s.charCodeAt(i));
const save = (name, data) => writeFileSync(new URL(name,import.meta.url), JSON.stringify(data)+'\n');
try {
    const modules = pinnedModules(resolve('target/cm-reference/archives'),dir,{offline:true});
    const pin = modules.pins.get('@codemirror/streamparser');
    assert.equal(pin.version, '6.0.0');
    const exports = await modules.load(pin.name);
    assert.deepEqual(Object.keys(exports), ['StringStream']);
    const {StringStream} = exports;
    const pkgPath=modules.install(pin.name).path;
    const cjs=createRequire(pkgPath)(pin.name);
    assert.deepEqual(Object.keys(cjs),['StringStream']);
    assert.deepEqual(Object.getOwnPropertyNames(cjs.StringStream.prototype),Object.getOwnPropertyNames(StringStream.prototype));
    const types = readFileSync(join(dirname(pkgPath),'dist/index.d.ts'),'utf8');
    assert.match(types,/export type \{ StreamParser \};/);
    const mode=types.split('interface StreamParser<State> {')[1].split('\n}')[0];
    assert.deepEqual([...mode.matchAll(/^    (\w+)\??[(:]/gm)].map(m=>m[1]),['name','startState','token','blankLine','copyState','indent','languageData','mergeTokens']);
    assert.deepEqual(Object.getOwnPropertyNames(StringStream.prototype).sort(),
        'backUp column constructor current eat eatSpace eatWhile eol indentation match next peek skipTo skipToEnd sol'.split(' ').sort());
    const foldVariants = ['d','di','du','div'].flatMap(f=>[
        [R`(?<p>[^Ω:]+):(?i:\k<p>)(?=!)`,f],
        [R`[^Ω:]+:[^!]+(?<=Ω(?i:\1):(?<p>[^:]+))`,f],
        [R`(?<p>[^Ω:]+):(?-i:\1)(?=!)`,f],
    ]);
    const traces=[];
    const match = (m,global) => m == null ? null : global ? m.map(units) : {
        captures: [...m].map(units), index:m.index, input:units(m.input), names:Object.entries(m.groups??{}).map(([k,v])=>[k,units(v)]),
        indices:m.indices??null, namedIndices:m.indices?.groups ? Object.entries(m.indices.groups) : null,
    };
    function record(source, flags, text, pos, last) {
        const stream = new StringStream(text,4,2), steps = [['setPos',pos],['setLast',last]];
        let re;
        try { re = new RegExp(source,flags); } catch (e) {assert(e instanceof SyntaxError); traces.push({source:units(source),flags,text:units(text),steps:null}); return;}
        stream.pos=pos; re.lastIndex=last;
        for(const consume of [false,true]) steps.push(['match',consume,match(stream.match(re,consume),re.global),stream.pos,re.lastIndex]);
        steps.push(['eat',null,units(stream.eat(re)),stream.pos,re.lastIndex]);
        steps.push(['eatWhile',null,stream.eatWhile(re),stream.pos,re.lastIndex]);
        traces.push({source:units(source),flags,text:units(text),steps});
    }
    for (const [source, cases] of [
        [R`^(?<a>..)(?:\/(?<b>x)?)(?i:\k<a>+?)\k<b>$`,['sſ/xSſx','sK/SK','Iı/Iı','ᾀ!/xᾈ!x','\ud800ǅ/x\ud800Ǆx','ßS/ẞs','ﬀa/FFa']],
        [R`^..:..(?<=^(?i:\1):(?<a>..))$`,['SS:ss','Sſ:ss','KX:kx','Σ!:ς!','\udfffA:\udfffa']],
        [R`^(?:(?<p>[^:]+)|(?<p>)):(?=(?<q>.*)$)(?i:\k<p>)(?:\k<q>)?$`,['abß:ABẞ','sſ:Sſ',':','🦀S:🦀s']],
        [R`^(?=.(?<p>.+)!)(?<first>.)\k<p>!(?i:\2\k<p>)$`,['ΐs!ΐS','ſx!Sx','ıZ!Iz','\udc00Ω!\udc00ω']],
        [R`(?<x>(?:(?<a>..)|-)+):(?-i:\k<a>)(?i:\1)`,['sK!-:Sk','ab-:-AB','iı:iıIı','\ud800A:\ud800A\ud800a']],
    ]) for (const flags of ['d','di','du','dyu','div','dg','dgyv']) for (const s of cases) record(source,flags,'#'+s,1,0);
    for(const [set, cases] of [
        [R`[[\p{RGI_Emoji}--\p{RGI_Emoji_Modifier_Sequence}]&&[\p{RGI_Emoji_ZWJ_Sequence}\q{ab|🦀|👩‍💻|}]]`,['👩‍💻','🦀','👍🏻','','ab','👨‍👩‍👧']],
        [R`[[[\p{Letter}&&\p{scx=Latin}]\q{Abß|ẞ|K|}]--[\p{ASCII}\q{abSS|K}]]`,['ẞ','abß','K','K','ß','Å','\udc00','']],
        [R`[[\p{Basic_Emoji}\q{🇫🇷|kk|abc|bc|}]--[\p{Emoji_Presentation}&&\p{Extended_Pictographic}]]`,['☺️','🇫🇷','KK','abc','bc','']],
        [R`[\q{ßtz|tz|ﬀgz|gz|x|𐐀tz|\u{d800}tz}]`,['ßtz','tz','ﬀgz','gz','𐐨tz','\ud800tz']],
        [R`[^[\q{|x|ab|🦀}&&\p{Emoji}]]`,['x','🦀','A','\ud800']],
        [R`[[\q{\u{d83e}\u{dd80}|\u{d83e}x|k|kk|}]--[\q{🦀|K}]]`,['🦀','\ud83ex','K','k','kK','']],
    ]) for(const flags of ['dv','div','dyv','dgiv']) for(const s of cases) {
        record(`^(?<p>${set}):(?i:\\k<p>)$`,flags,'#'+s+':'+s,1,0);
        record(`^.*(?<=(?<p>${set}))!$`,flags,'#'+s+'!',1,0);
    }
    // Pattern length must not cause the matcher to silently select a different dialect.
    const long = 'x'.repeat(5000);
    record(`(?:${long}|(?<s>[[\\q{a|K|ss}]&&[\\p{Ll}\\q{sS}]])):(?i:\\1)`, 'div','ss:SS',0,0);
    for(const p of [R`(?<$$>\B)(?!.)`,R`(?![^b])`, R`(?<=\B)(?<a>(?=\B))\1`, R`\p{Script=Hrkt}`, R`[\p{Script_Extensions=Katakana_Or_Hiragana}]`]) for(const f of ['du','dgu','dyv']) record(p,f,'x🦀b',0,2);
    for (const [source, text] of [
        [R`^(?<p>.+):(?i:\k<p>)$`, 'ﬀi:fﬁ'],
        [R`^(?<p>.+):(?i:\1)$`, 'fﬁ:ﬀi'],
        [R`^(?<p>.+):(?-i:\k<p>)$`, 'ﬀi:fﬁ'],
        [R`^(?<p>.+):(?i:\1)$`, 'ß:ss'],
        [R`^(?<p>.+):(?i:\1)$`, 'ss:ß'],
        [R`^(?<p>.+):(?i:\1)$`, '𐐀ﬀi:𐐨fﬁ'],
        [R`^(?<p>.+):(?i:\1)$`, '\ud800ﬀ\0i:\ud800f\0ﬁ'],
        [R`^(?<p>.+):(?i:\1)$`, '\ud800ﬀi\0:\ud800fﬁ\0'],
        [R`^.*(?<=^(?i:\k<p>):(?<p>.+))$`, 'fﬁ:ﬀi'],
        [R`^.*(?<=^(?i:\1):(.+))$`, 'ﬀi:fﬁ'],
        [R`^.*(?<!^(?i:\1):(.+))$`, 'ﬀi:fﬁ'],
        [R`^.*(?<=^(?i:\1):(.+))$`, 'ss:ß'],
        [R`^(?:(?<p>ﬀi):(?i:\k<p>)!|(?<p>..):(?i:\k<p>)\?)$`, 'ﬀi:fﬁ?'],
        [R`^(?<p>.)?:(?i:\k<p>)$`, ':'],
        [R`^(?<p>.):(?i:\k<p>)`, '\ud83e:🦀'],
        [R`^(?<p>..):(?i:\1)`, 'ßs:sß'],
    ]) for(const flags of ['d','di','du','diuy','dv','dgi','dgiv']) record(source,flags,'#'+text,1,0);
    // Ordinary disjunctions use the same text optimizer as compiled v-sets.
    for(const [alts, text] of [
        ['zbc|bc|x','zbc'], ['zbc|bc','zbc'], ['zbc|[!]z|bc','zbc'],
        ['zbc|x|b[ac]','zbc'], ['zbc|x|b.','zbc'], ['zbc|x|b(?:c)','zbc'],
        ['za|x|a\\p{ASCII}','zaa'], ['axa|aa|ab|x','axa'],
        ['za|a|𐐀x','za'], ['z🦀a|a|x','z🦀a'], ['z\ud800a|a|x','z\ud800a'],
        ['ſa|sb|sc','sb'], ['ſa|sb|sc','ſb'], ['Ka|kb|kc','Kc'],
    ]) for(const f of ['d','di','du','diu','dv','div']) {
        record(`^.*(?<=(?<p>${alts}))!`,f,text+'!',0,0);
        record(`^(?<p>${alts}):(?i:\\k<p>)$`,f,text+':'+text,0,0);
    }
    // V8 copies short proper slices and can retain the original two-byte
    // backing on longer slices, even when every remaining unit is Latin-1.
    for(const n of [5,12,13,20]) for(const prefix of ['#','Ω'])
        record(R`^(?<p>..):(?i:\1)`, 'du', prefix+'ßs:sß'.padEnd(n,'!'),1,0);
    for(const p of ['a{999999999999}', 'a{2147483648,2147483647}', 'a{2147483647,2147483646}', 'a{0,999999999999}'])
        for(const flags of ['d','du','dv']) record(p,flags,'aaa',0,0);
    writeFileSync(new URL('interactions.jsonl',import.meta.url), traces.map(c=>JSON.stringify(c)).join('\n')+'\n');
    const widths=[];
    for(const wide of [false,true]) for(const pos of [0,1]) for(const pad of [7,8,12]) {
        const body='!'.repeat(pos)+'ßs:sß'+'x'.repeat(pad);
        const line=((wide?'Ω':'#')+body).slice(1);
        const s=new StringStream(line,4,2), re=/(?<p>..):(?i:\1)/duy;
        s.pos=pos;
        const result=s.match(re,true);
        re.lastIndex=pos;
        widths.push([units(line),wide && body.length>=13,pos,result?.indices??null,s.pos,re.exec(line)?.indices??null,re.lastIndex]);
    }
    save('backing_width.json',widths);

    // Enumerate every Unicode 17 full expansion. Rotate compressed/expanded
    // spellings to retain the original UTF-16 length. Save both the capture
    // used by replacement and its source offsets, not just a test() result.
    const expanded=[];
    for(const row of readFileSync(resolve('target/cm-reference/archives/unicode-17.0.0/CaseFolding.txt'),'utf8').split('\n')) {
        const [src,status,dst]=row.split('#')[0].trim().split(';').map(s=>s.trim());
        if(status!=='F') continue;
        const c=String.fromCodePoint(parseInt(src,16)), d=String.fromCodePoint(...dst.split(' ').map(x=>parseInt(x,16)));
        const text='Ω'+c+d+':'+d+c+'!';
        const outcomes=[];
        for(const [source, flags] of foldVariants) {
            const re=new RegExp(source,flags), m=re.exec(text);
            outcomes.push(m ? [m.indices[0],m.indices[1],units(text.replace(re,'<$<p>>'))] : null);
        }
        expanded.push([units(text),outcomes]);
    }
    save('full_references.json',{variants:foldVariants,expanded});

    // The pin uses ICU full-string comparison for some two-byte references.
    // ECMAScript Canonicalize instead compares code points (simple folding).
    const diffSource=R`^(?<pair>..!):\k<pair>$`, diffInput='ﬀi!:fﬁ!';
    const diffStream=new StringStream(diffInput,4,2), diffRe=new RegExp(diffSource,'diuy');
    const diffMatch=diffStream.match(diffRe,true);
    assert.deepEqual([...diffMatch.indices],[[0,7],[0,3]]);
    save('reference_disagreement.json',{source:diffSource,input:units(diffInput),flags:diffRe.flags,pin:match(diffMatch,false),pos:diffStream.pos,last:diffRe.lastIndex});

    const literals=[];
    for (const text of ['Σ','ΟΣ','Ο\u0345Σ','Α\u0301Σ\u0301Β','ΟΣ\ud800','İ','i\u0307','\ud800Σ','\u{16ea0}','\u{16ebb}','\ufeffß']) {
        for(const pattern of new Set([text,text.toLowerCase(),text.toUpperCase(),'ς','σ'])) for(const pos of [1,-text.length,2]) {
            const s=new StringStream('#'+text,4,2); s.start=s.pos=pos;
            const yes=!!s.match(pattern,true,true);
            literals.push([units(s.string),units(pattern),pos,yes,s.pos,units(s.current())]);
        }
    }
    save('literal.json',literals);
    const line='\t\u00a0\u2003Σ\ud800\ud83e\udd80\udc00\tX\ufeff', streams=[];
    for (const override of [undefined,0,7]) {
        const s=new StringStream(line,4,2,override), steps=[];
        for (const [op,arg] of [['indentation'],['eatWhile',' '],['eatSpace'],['column'],['start',s.string.indexOf('Σ')],['column'],['peek'],['next'],['eatIf'],['eatWhileIf'],['current'],['backUp',11],['column'],['next'],['eat',''],['match','X'],['skipTo','🦀'],['skipTo','🦀'],['skipTo','\udd80'],['next'],['start',2],['column'],['current'],['skipToEnd'],['eatWhile',''],['eatIf'],['eatWhileIf'],['skipTo',''],['start',17],['column'],['string','Z\t'],['start',18],['column'],['indentation'],['skipToEnd'],['backUp',2],['match','z'],['next']]) {
            let result=null, calls=[];
            const pred=c=>{calls.push(c.charCodeAt(0));return c.charCodeAt(0)>=0xd800 && c.charCodeAt(0)<=0xdfff;};
            if (op==='start' || op==='string') s[op]=arg;
            else if(op==='eatIf') result=units(s.eat(pred));
            else if(op==='eatWhileIf') result=s.eatWhile(pred);
            else if(op==='match') result=!!s.match(arg,true,true);
            else if(op==='skipTo') result=!!s.skipTo(arg);
            else { const r=s[op](arg); result=typeof r==='string'?units(r):r??null; }
            steps.push([op,typeof arg==='string'?units(arg):arg??null,result,calls,s.pos,s.start,units(s.current()),s.eol(),s.sol()]);
        }
        streams.push({line:units(line),override:override??null,steps});
    }
    save('cursor.json',streams);
    const callbacks = Class => {
        const output = [];
        for (const which of ['predicate', 'tester', 'repeat-throw', 'indexed', 'global', 'late', 'throw', 'peek']) {
            const s = new Class('a\ud800b', 4, 2), calls = [];
            let returned = null;
            try {
                if (which === 'predicate' || which === 'tester' || which === 'repeat-throw') {
                    const test = ch => {
                        calls.push(units(ch));
                        if (which === 'repeat-throw' && calls.length > 1) throw Error('stop');
                        s.pos = 1;
                        return true;
                    };
                    const re = /./; re.test = test;
                    returned = which === 'repeat-throw' ? s.eatWhile(re) : units(s.eat(which === 'tester' ? re : test));
                } else {
                    s.pos = 1;
                    const payload = Object.assign(['🐈', '\ud800'], which === 'global' ? {} : {index: which === 'late' ? 1 : 0});
                    const re = /./;
                    re[Symbol.match] = suffix => {
                        calls.push(units(suffix));
                        s.string = 'Z'; s.pos = 5;
                        if (which === 'throw') throw Error('stop');
                        return payload;
                    };
                    const m = s.match(re, which !== 'peek');
                    if (m) { assert.equal(m, payload); returned = m.map(units); }
                }
            } catch (e) { assert.equal(e.message, 'stop'); returned = 'error'; }
            output.push([which, calls, s.pos, units(s.string), returned]);
        }
        return output;
    };
    const delegated = callbacks(StringStream);
    assert.deepEqual(delegated, callbacks(cjs.StringStream));
    save('delegated.json', delegated);

    // countCol is private. Observe it through both public callers, including
    // the forward-only cache after a backward start and replacement line.
    const columns=[];
    const spaces=[];
    for(let n=0;n<65536;n++) {
        const s=new StringStream(String.fromCharCode(n),3,2);
        if(s.eatSpace()) {spaces.push(n);assert.equal(s.indentation(),n===9?3:1);}
        else assert.equal(s.indentation(),0);
    }
    for(const tab of [1,3,4,8]) for(const line of ['', '\t \t\t', '\ufeff\u1680\t🦀\t\ud800\tX', '\t\u0085\u180e\t']) {
        const run = Class => {
            const s=new Class(line,tab,3), values=[];
            for(const start of [0,1,4,-1,2,line.length,line.length+4,line.length+8]) {
                if(start===line.length+8) s.string='\t';
                s.start=start;
                s.pos=1-start;
                values.push([start,s.column(),s.indentation()]);
            }
            return values;
        };
        const values=run(StringStream);
        assert.deepEqual(values,run(cjs.StringStream));
        columns.push([tab,units(line),values]);
    }
    save('columns.json',{spaces,columns});

    // Cover all BMP code units, comparing each with itself and a distinct
    // unit, then all nonidentity one-unit upper/lower mappings in both orders.
    const pairs = new Set();
    for(let u=0;u<65536;u++) for(const s of [String.fromCharCode(u).toUpperCase(),String.fromCharCode(u).toLowerCase()]) {
        if(s.length===1 && s.charCodeAt(0)!==u) {const v=s.charCodeAt(0);pairs.add(u*65536+v);pairs.add(v*65536+u);}
    }
    const variants=[];
    for(const flags of ['dsy','dsuy','dsvy']) {
        const re=new RegExp(R`^(?<pair>.!):(?i:\k<pair>)$`,flags), xor=[], rejected=[], identity=[];
        function ok(a,b) {
            const stream=new StringStream(String.fromCharCode(a)+'!:'+String.fromCharCode(b)+'!',4,2);
            re.lastIndex=0;
            const m=stream.match(re,true);
            if (!m) {assert.equal(stream.pos,0);assert.equal(re.lastIndex,0);return false;}
            assert.equal(stream.pos,5);assert.equal(re.lastIndex,5);assert.deepEqual([...m.indices],[[0,5],[0,2]]); assert.equal(m.groups.pair,stream.string.slice(0,2));return true;
        }
        for(let u=0;u<65536;u++) {if(ok(u,u^32)) xor.push(u); if(!ok(u,u)) identity.push(u);}
        for(const id of pairs) if(!ok(Math.floor(id/65536), id%65536)) rejected.push(id);
        variants.push({flags,xor,rejected,identity});
    }
    save('reference_pairs.json',{pairs:[...pairs], variants});

    const expression=R`^(?<c>[[[\p{Alphabetic}--\p{ASCII}][\p{RGI_Emoji}&&[\p{Emoji_Presentation}\q{👩‍💻}]]\q{K|A|ss|}]--[\p{Script_Extensions=Greek}\q{k|}]]):(?i:\k<c>)$`;
    const re=new RegExp(expression,'divy'), bounds=[];
    let prev=false;
    for(let cp=0;cp<=0x10ffff;cp++) {
        const c=String.fromCodePoint(cp), s=new StringStream('#'+c+':'+c,4,2); s.start=s.pos=1; re.lastIndex=0;
        const m=s.match(re,true);
        if(!!m!==prev){bounds.push(cp); prev=!!m;}
        if(m) {assert.equal(m.groups.c,c);assert.equal(m.indices.groups.c[1],c.length);assert.equal(s.pos,s.string.length);assert.equal(re.lastIndex,s.pos-1);}
        else {assert.equal(s.pos,1);assert.equal(re.lastIndex,0);}
    }
    if(prev) bounds.push(0x110000);
    save('set_membership.json',{expression,flags:re.flags,bounds});
} finally { rmSync(dir,{recursive:true,force:true}); }
