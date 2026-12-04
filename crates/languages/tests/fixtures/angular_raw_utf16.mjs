// node angular_raw_utf16.mjs <offline npm archives>
import {captureEmbeddedGrammar} from './embedded_grammar_units.mjs';

await captureEmbeddedGrammar('@codemirror/lang-angular', [
    ['Content', 'empty', ''],
    ['Content', 'text across CRLF, NUL, noncharacters, and surrogate units', '<p>\ud800🦀\0\r\n\udc00\r&x;\uffff'],
    ['Content', 'opaque interpolation and adjacent text', '🦀\ud800 {x\r\n{{ a}\r\n🦀 }}\r\nend\udc00'],
    ['Content', 'adjacent interpolations with one empty body', '{{first}}{{}}'],
    ['Content', 'missing interpolation close', '🦀\ud800\r\n{{value'],
    ['Content', 'surrogate after interpolation text', '{{ 🦀\udc00 }}', true],
    ['Attribute', 'empty root', ''],
    ['Attribute', 'flag', 'disabled'],
    ['Attribute', 'quoted value with surrounding whitespace', '  title\r\n = \r\n"x" \t'],
    ['Attribute', 'unquoted value rejected', 'role=button', true],
    ['Attribute', 'lone high surrogate in identifier', '[🦀\ud800]="x"', true],
    ['Attribute', 'empty ordinary quoted value', 'title=""'],
    ['Attribute', 'quoted interpolation and entities', 'title="\ud800\r\n&amp;&#65;{{ 🦀 }}\udc00"'],
    ['Attribute', 'single quote and invalid entity', "title='& missing\r\n{{x}}'"],
    ['Attribute', 'binding with opaque double-quoted body', '[title]="x&{{\ud800\r\n🦀\udc00}}\'"'],
    ['Attribute', 'two-way binding and single-quoted body', "[(ngModel)]='value\"'"],
    ['Attribute', 'event statement', "(click)='if (x) { run(\"🦀\") }'"],
    ['Attribute', 'reference', '#item="input"'],
    ['Attribute', 'directive', '*ngFor="let item of items"'],
    ['Attribute', 'missing binding closer', '[title="\ud800🦀\r\n\udc00"'],
    ['Attribute', 'empty binding body', "[title]=''"],
    ['Attribute', 'missing event value', '(click)='],
    ['Attribute', 'missing closing quote', '[title]="ab\ud800\r\n'],
]);
