// node stylesheet_nesting.mjs target/cm-reference/archives
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const dir = mkdtempSync(join(tmpdir(), 'stylesheet-nesting-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), dir, {offline: true});
    const {sass} = await load('@codemirror/lang-sass');
    const {cssLanguage} = await load('@codemirror/lang-css');
    for (const [dialect, parser, levels] of [
        ['sass', sass({indented: true}).language.parser, [255, 256, 257]],
        // On this input, depth 51 first exhausted native frame-comparison work.
        ['css', cssLanguage.parser, [50, 51, 52, 64, 128, 256]],
    ]) for (const depth of levels) {
        const source = dialect === 'sass' ? Array.from({length: depth}, (_, i) => ' '.repeat(i) + '.a\n').join('') + ' '.repeat(depth) + 'x: 1'
            : 'a:hover { '.repeat(depth) + '--x: red;' + ' }'.repeat(depth);
        const rows = tree => {
            let count = 0, nest = 0, hash = 0xcbf29ce484222325n;
            tree.iterate({enter(n) {
                for (const byte of Buffer.from(`${nest++}:${n.name}:${n.from}:${n.to}\n`))
                    hash = BigInt.asUintN(64, (hash ^ BigInt(byte)) * 0x100000001b3n);
                count++;
            }, leave() { nest--; }});
            return [count, hash.toString(16)];
        };
        const strict = rows(parser.configure({strict: true}).parse(source));
        const recovering = rows(parser.parse(source));
        console.log(JSON.stringify({dialect,depth,strict,recovering}));
    }
} finally { rmSync(dir, {recursive: true, force: true}); }
