// Replay with Node and the directory of SHA-512-pinned npm archives.
import {captureMountedLinePolicy} from './mounted_lr_lines_fixture.mjs';

await captureMountedLinePolicy({
    id: 'lezer',
    name: 'Lezer grammar',
    styleNode: 'Literal',
    materializeLf: true,
    probeIndent: {Body(context) {
        if (context.state.sliceDoc(context.node.from, context.node.from + 1) !== '{') {
            throw new Error('expected the body start in parent coordinates');
        }
        return context.baseIndent + 7;
    }},
    body: '@top Main {\r\n  // 😀\r  "鳥"\r\n  "舟"\n}\r\n',
    invalid(source) {
        const from = source.indexOf('"鳥"');
        return [from, from + '"鳥"'.length];
    },
});
