// node number_ranges.mjs <offline archive directory>
import {mkdtempSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const dir=mkdtempSync(join(tmpdir(),'state-number-ranges-'));
try {
    const {load}=pinnedModules(resolve(process.argv[2]),dir,{offline:true});
    const {RangeSet,RangeSetBuilder,RangeValue,ChangeSet,MapMode}=await load('@codemirror/state');
    class Marker extends RangeValue {
        constructor(id,a,b,mode,point) {super(); Object.assign(this,{id,startSide:a,endSide:b,mapMode:mode,point});}
    }
    const modes = [MapMode.Simple, MapMode.TrackDel, MapMode.TrackBefore, MapMode.TrackAfter];
    const rows = [
        [.25,1.5,0,0,0,false], [.5,2.5,-1,1,1,false], [1.5,1.5,-1,1,0,true],
        [1.5,1.5,0,0,1,true], [1.5,1.5,1,1,2,true], [1.5,1.5,1,1,3,true],
        [.25,.625,0,0,0,false], [.375,3,0,0,0,false], [2.625,2.625,0,0,2,true],
        [4.125,4.25,0,0,0,false], [6.25,6.25,-1,1,1,true]
    ];
    function capture(name, spec, size, edits, visits, seeks) {
        const ranges = spec.map(([from,to,a,b,m,p],id)=>new Marker(id,a,b,modes[m],p).range(from,to));
        const set = RangeSet.of(ranges,true), builder=new RangeSetBuilder();
        for(const r of ranges.slice().sort((a,b)=>a.from-b.from||a.value.startSide-b.value.startSide))
            builder.add(r.from,r.to,r.value);
        function read(set) {
            const list=[], cursor=set.iter();
            for(;cursor.value;cursor.next())list.push([cursor.value.id,cursor.from,cursor.to]);
            const sought=seeks.map(at=>{cursor.goto(at); return cursor.value?[cursor.value.id,cursor.from,cursor.to]:null;});
            const visited=visits.map(([a,b])=>{let result=[];set.between(a,b,(from,to,v)=>{result.push([v.id,from,to]);if(result.length===6)return false;});return result;});
            return {size:set.size,end:set.length,list,sought,visited};
        }
        const desc=ChangeSet.of(edits,size), initial=read(set), after=read(set.map(desc));
        if(JSON.stringify(read(builder.finish()))!==JSON.stringify(initial))throw new Error('ordered builder');
        const mid=spec.length>100?249.375:1.375, seen=[];
        const added = new Marker(-1,0,0,MapMode.Simple,true).range(mid,mid+.5);
        const updated=set.update({add:[added],filterFrom:mid-.25,filterTo:mid+1,
            filter(a,b,v){seen.push(v.id);return v.id%3!==1;}});
        const joined=RangeSet.join([updated,RangeSet.of(added)]);
        function spans(sets,min) {
            const events=[];
            const open=RangeSet.spans(sets,mid-.5,mid+1.25,{
                span(a,b,vs,k){events.push(['s',a,b,vs.map(v=>v.id).join(','),k].join(':'));},
                point(a,b,v,vs,k,i){events.push(['p',a,b,v.id,vs.map(v=>v.id).join(','),k,i].join(':'));}
            },min);
            return [open,events];
        }
        function compare(old, fresh, min) {
            const events=[];
            RangeSet.compare(old, fresh, desc, {
                compareRange(a,b,o,n){events.push(['r',a,b,o.map(v=>v.id),n.map(v=>v.id)].join(':'));},
                comparePoint(a,b,o,n){events.push(['p',a,b,o?.id,n?.id].join(':'));},
                boundChange(at){events.push('b:'+at);}
            }, min);
            return events;
        }
        const compared=[-1,0,.375,.625].map(m=>[compare([set],[set.map(desc)],m),
            compare([joined,set],[updated.map(desc),joined],m)]);
        console.log(JSON.stringify({name,spec,size,edits:desc.toJSON(),visits,seeks,initial,after,seen,compared,
            updated:read(updated),joined:read(joined),
            equal:[...visits,[mid,mid+1]].map(([a,b])=>[RangeSet.eq([set],[updated],a,b),
                RangeSet.eq([updated],[set],a,b), RangeSet.eq([set,updated],[set,joined],a)]),
            spans:[-1,0,.375,.625].map(m=>spans([updated,set],m))}));
    }
    capture('sides and deletion tracking',rows,8,[{from:.5,to:1.625,insert:'z'},{from:4.25,insert:'xy'}],
        [[.65,.7],[1.5,1.5],[3,6.3]],[.25,1.5,2.52,8,.125]);
    capture('insertion and collapsed markers',rows,8,[{from:1.5,insert:'hi'},{from:2.5,to:3}],
        [[.5,.5],[1.25,1.375],[4.25,6]],[0,1.5,2.625,4,80,1.3]);
    const many=Array.from({length:265},(_,i)=>[i+.25,i+.625,0,0,0,false]);
    capture('multiple storage chunks',many,270,[{from:.125,insert:'abc'},{from:248.5,to:252.375,insert:'q'}],
        [[1.375,1.375],[247.3,256],[257.7,258.1]],[.25,248,251.25,261.625,271,1.375]);
} finally {rmSync(dir,{recursive:true,force:true});}
