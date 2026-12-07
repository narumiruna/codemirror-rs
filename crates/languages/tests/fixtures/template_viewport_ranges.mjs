// node template_viewport_ranges.mjs target/cm-reference/archives > template_viewport_ranges.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const root = mkdtempSync(join(tmpdir(),'template-cutoff-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]),root,{offline:true});
    const {json} = await load('@codemirror/lang-json');
    const {NodeProp,IterMode} = await load('@lezer/common');
    const base = json();
    for (const kind of ['jinja','liquid','php','php-program']) {
        const k = kind.split('-')[0], plain = kind === 'php-program';
        const pkg = await load('@codemirror/lang-' + k);
        const parser = pkg[k](k === 'php' ? {baseLanguage:base.language,plain} : {base}).language.parser;
        const start = plain ? 'echo $x; ?> ' : k === 'php' ? '<?= $x ?> ' : '{{x}}';
        const gap = k === 'php' ? '<?= $y ?> ' : '{{y}}';
        for (const end of [gap,gap.slice(0,-2)]) {
            const doc = start+'["a'+gap+'b",\n'+end+'2]';
            const rows = tree => {const nodes = []; tree.iterate({mode:IterMode.IgnoreMounts,enter:n=>{nodes.push([n.name,n.from,n.to]);}}); return nodes;};
            const stops = [];
            for (let at = 0; at <= doc.length; at++) {
                const p = parser.startParse(doc);
                if (at < doc.length) p.stopAt(at);
                let tree; while (!(tree=p.advance())) {}
                const mount = tree.prop(NodeProp.mounted);
                const ranges = mount?.overlay.map(r=>[r.from,r.to]) ?? [];
                assert(!mount || ranges.length);
                const snapshot = {outer:rows(tree),ranges,body:mount ? rows(mount.tree) : []};
                if (!stops.length || JSON.stringify(stops.at(-1)[1]) !== JSON.stringify(snapshot)) stops.push([at,snapshot]);
            }
            console.log(JSON.stringify({kind,doc,stops}));
        }
    }
} finally {rmSync(root,{recursive:true,force:true});}
