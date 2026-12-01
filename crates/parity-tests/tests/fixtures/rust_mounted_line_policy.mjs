// Replay with Node and the directory of SHA-512-pinned npm archives.
import {captureMountedLinePolicy} from './mounted_lr_lines_fixture.mjs';

await captureMountedLinePolicy({
    id: 'rust',
    name: 'Rust',
    probeIndent: {Block(context) {
        if (context.state.sliceDoc(context.node.from, context.node.from + 1) !== '{') {
            throw new Error('expected the block start in parent coordinates');
        }
        return context.baseIndent + 7;
    }},
    body: 'fn f() {\r\n  // 😀\r  let hidden = "鳥";\r\n  let shown = "舟";\n  return;\r\n}\r\n',
    invalid(source) {
        const from = source.indexOf('let hidden');
        return [from, source.indexOf(';', from) + 1];
    },
});
