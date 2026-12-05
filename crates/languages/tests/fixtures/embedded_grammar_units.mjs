import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

// Expose the raw parser built by the verified module, without changing its grammar, hooks, or runtime.
export async function captureEmbeddedGrammar(packageName, cases) {
    assert.equal(process.argv.length, 3, 'provide offline npm archives');
    const archives = resolve(process.argv[2]);
    const scratch = mkdtempSync(join(tmpdir(), 'embedded-grammar-units.'));
    try {
        const {load, pins} = pinnedModules(archives, scratch);
        for (const {name, version, tarball} of pins.values()) {
            const file = tarball?.split('/').at(-1) ?? `${name.split('/').at(-1)}-${version}.tgz`;
            assert(existsSync(join(archives, name.replace('/', '__'), file)));
        }
        await load(packageName);
        const dir = join(scratch, 'node_modules', packageName, 'dist');
        const bundled = readFileSync(join(dir, 'index.js'), 'utf8');
        assert(bundled.includes('const parser = /*@__PURE__*/LRParser.deserialize('));
        const exposed = join(dir, 'exposed-grammar.mjs');
        writeFileSync(exposed, `${bundled}\nexport { parser as rawParser };\n`);
        const {rawParser} = await import(pathToFileURL(exposed));
        function parse(top, text, strict) {
            try {
                const tree = rawParser.configure({top, strict, bufferLength: 0}).parse(text);
                const nodes = [];
                let depth = 0;
                tree.iterate({enter(node) { nodes.push([depth++, node.type.id, node.name, node.from, node.to]); }, leave() { depth--; }});
                return {nodes};
            } catch (error) {
                const match = strict && /^No parse at (\d+)\b/.exec(error.message);
                if (!match) throw error;
                return {offset: Number(match[1])};
            }
        }
        for (const [top, name, text, strictOnly] of cases) {
            const units = text.split('').map(unit => unit.charCodeAt(0));
            console.log(JSON.stringify({top, name, units, strict: parse(top, text, true),
                recovering: strictOnly ? undefined : parse(top, text, false)}));
        }
    } finally {
        rmSync(scratch, {recursive: true, force: true});
    }
}
