// node crates/parity-tests/tests/fixtures/verify_pinned_modules.mjs [archive-root]
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {dirname, join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {pinnedModules} from './pinned_modules.mjs';

const inventory = JSON.parse(readFileSync(new URL('../../../../docs/codemirror-upstream-exports.json', import.meta.url)));

async function verifyExports(pins, root) {
    const resolver = pathToFileURL(join(root, 'resolve.mjs'));
    writeFileSync(resolver, 'export const resolve = name => import.meta.resolve(name);\n');
    const {resolve: resolveSpecifier} = await import(resolver);
    const counts = {modules: 0, specifiers: 0, exports: 0, exportsBySpecifier: 0};
    for (const entry of [...inventory.packages, ...inventory.referenceDependencies]) {
        const pin = pins.pins.get(entry.name);
        assert.equal(entry.version, pin.version, entry.name);
        assert.equal(entry.verifiedIntegrity, pin.integrity, entry.name);
        const dir = dirname(pins.install(entry.name).path);
        for (const {file, specifiers, exports} of entry.modules) {
            const url = pathToFileURL(realpathSync(join(dir, file.replace(/^package\//, '')))).href;
            for (const specifier of specifiers) {
                assert.equal(resolveSpecifier(specifier), url, specifier);
                assert.deepEqual(Object.keys(await import(url)).sort(), [...exports].sort(), specifier);
                counts.specifiers++;
                counts.exportsBySpecifier += exports.length;
            }
            counts.modules++;
            counts.exports += exports.length;
        }
    }
    assert.deepEqual(counts, inventory.counts.total);
    console.log(`Verified ESM imports for ${counts.specifiers} specifiers and ${counts.exports} export names per module.`);
}

const root = realpathSync(mkdtempSync(join(tmpdir(), 'codemirror-dependencies-')));
try {
    const modules = pinnedModules(process.argv[2] ? resolve(process.argv[2]) : root, root);
    for (const name of modules.pins.keys()) modules.install(name);
    assert.equal(modules.installed.size, modules.pins.size);
    writeFileSync(join(root, 'package.json'), JSON.stringify({private: true,
        dependencies: Object.fromEntries([...modules.pins.values()].map(pin => [pin.name, pin.version]))}));
    execFileSync('npm', ['ls', '--all', '--omit=dev', '--json'], {cwd: root, stdio: ['ignore', 'pipe', 'inherit']});
    const {LSPClient, signatureHelp} = await modules.load('@codemirror/lsp-client');
    assert.equal(typeof LSPClient, 'function');
    assert.equal(typeof signatureHelp, 'function');
    console.log(`Verified ${modules.installed.size} SHA-512 archives and the npm dependency graph.`);
    await verifyExports(modules, root);
} finally {
    rmSync(root, {recursive: true, force: true});
}
