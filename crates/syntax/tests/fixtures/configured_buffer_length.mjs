// node configured_buffer_length.mjs <offline archive root> > configured_buffer_length.tsv
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const dir = mkdtempSync(join(tmpdir(), 'configured-buffer-length-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), dir, {offline:true});
    const {parser} = await load('@lezer/json');
    const doc = '[' + Array(47).fill('{"a":[10,20],"b":"🦀"}').join(',') + ']';
    const cuts = [11, 39, 71];
    function signature(tree) {
        let depth = 0, hash = 2166136261, count = 0;
        tree.iterate({enter(n) {
            count++;
            for (const w of [depth++, n.type.id, n.from, n.to, Number(!n.tree)])
                hash = Math.imul(hash ^ w, 16777619);
        }, leave() { depth--; }});
        return [count, hash >>> 0];
    }
    assert.equal(parser.bufferLength, 1024);
    for (const length of [0,1,7,15,16,31,32,33,128,1024,4096]) {
        const configured = parser.configure({bufferLength:length});
        for (const cut of [...cuts, doc.length]) {
            const parse = configured.startParse(doc);
            if (cut < doc.length) parse.stopAt(cut);
            let tree;
            while (!(tree = parse.advance())) {}
            console.log([length, cut, ...signature(tree)].join('\t'));
        }
    }
} finally { rmSync(dir, {recursive:true, force:true}); }
