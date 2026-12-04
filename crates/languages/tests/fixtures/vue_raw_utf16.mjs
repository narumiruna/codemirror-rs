// node vue_raw_utf16.mjs <offline npm archives>
import {captureEmbeddedGrammar} from './embedded_grammar_units.mjs';

await captureEmbeddedGrammar('@codemirror/lang-vue', [
    ['Content', 'empty content', ''],
    ['Content', 'raw text with CRLF and lone halves', '\ud800😀\udc00\r\n\0\ufffd'],
    ['Content', 'CRLF and halves inside and outside an interpolation', "\ud800😀\r\n{{ '\udc00😀'\r\n }}\udc00"],
    ['Content', 'references and adjacent interpolations', 'a&amp;{{ x }}{{y}} &#9; &bogus;'],
    ['Content', 'empty interpolation and first delimiter wins', "a{{}}{{'a}}b'}}z"],
    ['Content', 'missing interpolation close at EOF', '😀\ud800\r\n{{ x \udc00'],
    ['Attribute', 'double quoted directive', ':title="\ud800😀\r\n\udc00"'],
    ['Attribute', 'single quoted directive and modifiers', '@click.stop.once=\'fn("\ud800")\r\n\''],
    ['Attribute', 'longhand directive', "v-bind:foo.camel\r\n=\t'x'"],
    ['Attribute', 'ordinary attribute with entities', 'id="\udc00😀&amp;&#9;\r\n"'],
    ['Attribute', 'directive without a value', 'v-else'],
    ['Attribute', 'empty directive script', ":title=''"],
    ['Attribute', 'missing single quote at EOF', "@click='😀\ud800\r\n\udc00"],
    ['Attribute', 'missing double quote at EOF', ':title="\udc00\r\n😀'],
    ['Attribute', 'unsupported unquoted script', ':title=\r\nrow.name', true],
    ['Attribute', 'unsupported dynamic name', ':[]="x"', true],
    ['Attribute', 'trailing junk after a directive', ":title='😀'\r\n\ud800", true],
]);
