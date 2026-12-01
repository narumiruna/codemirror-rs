// Replay with Node and the directory of SHA-512-pinned npm archives.
import {captureMountedLinePolicy} from './mounted_lr_lines_fixture.mjs';

await captureMountedLinePolicy({
    id: 'go',
    name: 'Go',
    body: 'package main\r\nfunc f() {\r\n  // 😀\r  hidden := "鳥"\r\n  shown := "舟"\n  return\r\n}\r\n',
    invalid(source) {
        const from = source.indexOf('hidden :=');
        return [from, source.indexOf('\r\n', from)];
    },
});
