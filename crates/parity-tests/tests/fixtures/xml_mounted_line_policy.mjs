// Replay with Node and the directory of SHA-512-pinned npm archives.
import {captureMountedLinePolicy} from './mounted_lr_lines_fixture.mjs';

await captureMountedLinePolicy({
    id: 'xml',
    name: 'XML',
    commentTag: 'blockComment',
    styleNode: 'AttributeValue',
    probeIndent: {Element(context) {
        if (context.state.sliceDoc(context.node.from, context.node.from + 1) !== '<') {
            throw new Error('expected the tag start in parent coordinates');
        }
        return context.baseIndent + 7;
    }},
    body: '<root>\r  <child note="鳥">\r\n    <!-- é😀\r inside -->\r\n    text\n  </child>\r\n</root>\r\n',
    invalid(source) {
        const from = source.indexOf('</child>');
        return [from + 2, from + '</child'.length];
    },
});
