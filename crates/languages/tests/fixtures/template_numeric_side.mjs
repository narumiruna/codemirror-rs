// node template_numeric_side.mjs <offline npm archives>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the offline npm archives');
const root = mkdtempSync(join(tmpdir(), 'template-numeric-side-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const {vue} = await load('@codemirror/lang-vue');
    const {angular} = await load('@codemirror/lang-angular');
    const {cssLanguage} = await load('@codemirror/lang-css');
    const {javascriptLanguage} = await load('@codemirror/lang-javascript');
    const {EditorState} = await load('@codemirror/state');
    const {syntaxTree} = await load('@codemirror/language');
    const {IterMode, NodeProp} = await load('@lezer/common');
    const common=[
      ['root-no-mounts','<p/>'],
      ['plain-template', '<p>hello</p>'],
      ['template-at-zero', '{{x}}'],
      ['directives-and-two-interpolations','<p [title]="one" :title="one" (click)="go(); act()" @click="go()">{{ x }}{{ y }}</p>'],
      ['plain-and-nested-interpolations','hi<p>{{x+1}}<b>hello</b>{{y+2}}</p>bye'],
      ['phase-prefix', '<script [a]="b" :a="b">f()</script>'],
      ['base-before-template-opener', '<script onclick="go()" [a]="b" :a="b">f()</script>'],
      ['template-before-base-opener', '<script [a]="b" :a="b" onclick="go()">f()</script>'],
      ['empty-bracketed-body','<script [a]="b" :a="b"></script>'],
      ['entity-and-text','{{x}}<script>f()</script>&lt;{{y}}x'],
      ['quoted-vs-unquoted-overlays','<div onclick=f() style="color:red" :x="q" onblur="go()">{{ x }}</div>'],
      ['different-base-facets','<script lang="ts">a()</script><div :t="z">{{q}}</div><style :use="test">div{color:red}</style>'],
      ['lf-and-astral','<p :x="a">\n{{ a }}😀\n{{b}}</p>'],
      ['unpaired-in-js-comment','<script>/*\ud800*/x</script><p>{{ x }}</p>'],
      ['surrogates-with-recovery','<p :x="a\ud800b">\n{{ a }}\udfff😀\n{{b}}</p>',true],
      ['open-and-malformed','<script :x=\'f\'>go()</script><p>{{x',true],
      ['template-ignored-base','<script type="alt">x</script><b>{{y}}</b>'],
      ['zero-width-expression','<div :x="">{{}}</div>'],
      ['late-base-after-long-prefix','<section>{{ x }}'+'a'.repeat(1023)+'<script>f()</script></section>'],
      ['long-template','<p>'+'a'.repeat(1020)+'{{ x }}'+ 'b'.repeat(1025)+'{{ y }}</p>'],
      ['standalone-directive','<section :a="x" data-long="'+ 'x'.repeat(1025)+'"><script>f()</script>{{ y }}</section>'],
      ['late-directive-in-prefix','<script outer="'+ 'x'.repeat(1002)+'" :a="x">f()</script>'],
      ['interleaved-topology','<div :one="a">{{ a }}<script style="color:red" :two="b">run()</script>{{ b }}<style :three="c">div { color: red }</style>{{ c }}</div>'],
    ];
    for(const [language,make] of [['vue',vue],['angular',angular]]) {
      const support=make();
      const rootTrace=support.language.data.of({trace:'H'}), cssTrace=cssLanguage.data.of({trace:'C'}), jsTrace=javascriptLanguage.data.of({trace:'J'});
      for(const [name,doc,unsupportedOnly] of common) {
        const sides=language==='vue'&&!unsupportedOnly?[-3,-2,-1,-0,0,1,2,4,-0.5,0.5,3,5,NaN,Infinity,-Infinity]:[-3,-0.5,0.5,3,5,NaN,Infinity,-Infinity];
        const state=EditorState.create({doc,extensions:[support,rootTrace,cssTrace,jsTrace]});
        const tree=syntaxTree(state);
        assert.equal(tree.length,doc.length,name);
        for(const c of tree.children) assert(!c.prop?.(NodeProp.mounted)?.bracketed,name);
        const samples=[]; let previous;
        for(let pos=0;pos<=doc.length+1;pos++) {
          const row=sides.map(s=>{
            const got=state.languageDataAt('trace',pos,s).join('')||'-';
            assert.equal(got.length,1);
            if (![-2,-1,0,1,2,4].includes(s)) {
              assert.equal(tree.topNode.enter(pos,s,IterMode.ExcludeBuffers|IterMode.EnterBracketed),null);
              assert.equal(got,'H');
            }
            return got;
          }).join('');
          if(previous!==row) samples.push([pos,previous=row]);
        }
        console.log(JSON.stringify({language,name,units:Array.from({length:doc.length},(_,i)=>doc.charCodeAt(i)),sides:sides.map(x=>Object.is(x,-0)?'-0':String(x)),samples}));
      }
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
