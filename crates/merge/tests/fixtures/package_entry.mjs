// Exercise both bare package conditions from the verified archive tree.
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {mkdtempSync, readFileSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {basename, dirname, join, resolve} from 'node:path';
import {fileURLToPath} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'merge-entry-'));
try {
    const {path} = pinnedModules(resolve(process.argv[2]), root, {offline:true}).install('@codemirror/merge');
    const meta = JSON.parse(readFileSync(path));
    const expected = readFileSync(new URL('live_merge.tsv', import.meta.url), 'utf8').split(/\r?\n/)[0].split('\t')[1];
    for (const [mode, load] of [['module',`import * as m from '@codemirror/merge'; const entry = import.meta.resolve('@codemirror/merge')`], ['commonjs',`const m = require('@codemirror/merge'); const entry = require.resolve('@codemirror/merge')`]]) {
        const code = `${load};console.log(JSON.stringify([entry,Object.keys(m).sort().join(','),m.diff('A','B').map(c=>[c.fromA,c.toA,c.fromB,c.toB])]))`;
        const [entry, exports, diff] = JSON.parse(execFileSync(process.execPath, [`--input-type=${mode}`, '-e', code], {cwd:root}));
        const file = mode === 'module' ? fileURLToPath(entry) : entry;
        assert.equal(file, resolve(dirname(path), mode === 'module' ? meta.module : meta.main));
        assert.equal(exports, expected);
        assert.deepEqual(diff, [[0,1,0,1]]);
        console.log(`${mode}: ${exports.split(',').length} runtime exports; ${basename(file)}`);
    }
    const declarations = readFileSync(join(dirname(path), meta.types), 'utf8');
    const names = pattern => declarations.match(pattern)[1].split(',').map(n=>n.trim()).sort().join(',');
    assert.equal(names(/^export \{(.*)\};$/m), expected);
    assert.equal(names(/^export type \{(.*)\};$/m), 'DiffConfig,DirectMergeConfig,MergeConfig');
} finally { rmSync(root, {recursive:true,force:true}); }
