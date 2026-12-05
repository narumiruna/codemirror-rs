// Capture one_dark_lowest_cascade.jsonl with pinned local archives on macOS.
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {existsSync, mkdtempSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {pinnedModules} from './pinned_modules.mjs';

const [archiveDir, chromium] = process.argv.slice(2);
assert.ok(archiveDir && chromium, 'Give the archive directory and the Chrome executable');
const root = mkdtempSync(join(tmpdir(), 'one-dark-lowest-'));
try {
    const archives = resolve(archiveDir);
    const modules = pinnedModules(archives, root);
    // Fail before extraction if the manifest's local inputs are incomplete.
    // Never use pinnedModules' network fallback.
    for (const {name, version} of modules.pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert.ok(existsSync(file), `missing local archive: ${file}`);
    }
    for (const name of ['theme-one-dark', 'search', 'autocomplete']) {
        modules.install(`@codemirror/${name}`);
    }
    const imports = Object.fromEntries([...modules.installed].map(([name, {url}]) => [name, url.href]));
    const script = new URL('./one_dark_lowest_cascade.mjs', import.meta.url);
    const page = join(root, 'index.html');
    writeFileSync(page, `<!doctype html><meta charset=utf-8>
<script type="importmap">${JSON.stringify({imports})}</script>
<body><pre id="audit"></pre>
<script type="module" src="${script.href}"></script>
<script type="module">
const poll = setInterval(() => {
    if (!globalThis.nativeSupport) return;
    clearInterval(poll);
    document.querySelector('#audit').textContent = btoa(nativeSupport.join('\\n') + '\\n');
}, 10);
</script>`);
    const html = execFileSync('/usr/bin/sandbox-exec', [
        '-p', '(version 1) (allow default) (deny network*) (allow network* (local unix-socket))',
        resolve(chromium), '--headless', '--no-sandbox', '--disable-gpu', '--disable-background-networking',
        '--disable-component-update', '--disable-sync', '--no-first-run', '--no-default-browser-check',
        '--disable-crash-reporter', '--allow-file-access-from-files', `--user-data-dir=${join(root, 'profile')}`,
        '--dump-dom', '--virtual-time-budget=2500', pathToFileURL(page).href,
    ], {encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'], timeout: 60_000});
    const capture = /<pre id="audit">([a-zA-Z0-9+/=]+)<\/pre>/.exec(html);
    assert.ok(capture, 'No capture from headless Chrome');
    process.stdout.write(Buffer.from(capture[1], 'base64'));
} finally {
    rmSync(root, {recursive: true, force: true});
}
