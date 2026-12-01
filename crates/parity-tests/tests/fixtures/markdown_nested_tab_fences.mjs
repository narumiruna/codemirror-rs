// Run from the repository root with Node 22.14+, pinned archives, and curl disabled:
// node crates/parity-tests/tests/fixtures/markdown_nested_tab_fences.mjs <archive-root>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'markdown-nested-tab-fences-'));
try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), root);
    const {commonmarkLanguage, markdownLanguage} = await load('@codemirror/lang-markdown');
    const packages = ['@codemirror/lang-markdown', '@lezer/markdown'].map(packageName => {
        const {name, version, integrity, commit} = pins.get(packageName);
        return {name, version, integrity, commit};
    });
    console.log(JSON.stringify({packages}));

    for (const [dialect, language] of [['commonmark', commonmarkLanguage], ['extended', markdownLanguage]]) {
        for (const [name, source] of [
            ['tab remainder counts toward a four-column indent', '- ```\n\t  ```\n  body\n  ```\n- next'],
            ['tab remainder still allows a three-column closing indent', '- ```\n  body\n\t ```\n- next'],
            ['outer partial tab carries into an inner list base', '- - ```\n\t    ```\n    body\n    ```\n- next'],
            ['inner list base can also end within a tab', '- - - ```\n\t\t  ```\n      body\n      ```\n- next'],
            ['nested item still accepts a three-column closing indent', '- - - ```\n      body\n\t\t ```\n- next'],
            ['tab crosses a three-column ordered item prefix', '1. ~~~\n\t   ~~~\n   body\n   ~~~\n2. next'],
            ['wide padding after a bullet consumes only one column', '-\t  code\n\n  ```\n\t  ```\n  body\n  ```\n- next'],
            ['blank opener uses the minimum item indent', '- \t\n  ```\n\t  ```\n  body\n  ```\n- next'],
            ['quote inside a tab-indented list item', '- > ```\n\t> \t  ```\n\t> body\n\t> ```\n- next'],
            ['tab after a continuing quote marker is consumed', '> ```\n>\t   ```\noutside'],
            ['tab remainder in unclosed fenced code at EOF', '- ```\n\t  ```\n  body'],
            ['mixed separators and UTF-8 text preserve byte ranges', '1. ```\r\n\t   ```\r   café 😀\r\n   ```\r2. 猫'],
        ]) {
            // Convert editor-normalized UTF-16 offsets to original UTF-8 byte offsets.
            const byte = [0];
            let at = 0, end = 0;
            for (const ch of source.match(/\r\n|[^]/gu)) {
                at += ch === '\r\n' ? 1 : ch.length;
                byte[at] = end += Buffer.byteLength(ch);
            }
            const nodes = [];
            language.parser.parse(source.replace(/\r\n?/g, '\n')).iterate({enter({name, from, to}) {
                nodes.push(`${name}:${byte[from]}..${byte[to]}`);
            }});
            console.log(JSON.stringify([name, dialect, source, nodes.join(' ')]));
        }
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
