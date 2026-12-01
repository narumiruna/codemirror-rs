// Replay with Node and the directory of SHA-512-pinned npm archives.
import {captureMountedLinePolicy} from './mounted_lr_lines_fixture.mjs';

await captureMountedLinePolicy({
    id: 'cpp',
    name: 'C++',
    aliases: ['cpp', 'c'],
    body: 'int main() {\r\n  // 😀\r  const char *hidden = "鳥";\r\n  const char *shown = "舟";\n  return 1;\r\n}\r\n',
    invalid(source) {
        const from = source.indexOf('const char *hidden');
        return [from, source.indexOf(';', from) + 1];
    },
});
