// node template_raw_utf16.mjs <offline npm archives> > template_raw_utf16.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide offline npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'template-raw-utf16.'));
try {
    const {load, pins} = pinnedModules(archives, scratch);
    for (const {name, version, tarball} of pins.values()) {
        const artifact = tarball?.split('/').at(-1) ?? `${name.split('/').at(-1)}-${version}.tgz`;
        const file = join(archives, name.replace('/', '__'), artifact);
        assert(existsSync(file), file);
    }
    const {IterMode} = await load('@lezer/common');
    const {jinjaLanguage} = await load('@codemirror/lang-jinja');
    const {liquidLanguage} = await load('@codemirror/lang-liquid');
    const common = [
        ['empty', ''],
        ['HTML with embedded surrogate units', '<x-😀\ud800 a="\udc00">\u0000\r\n\uFFFF\r</x>'],
        ['raw endings and content around an interpolation', '<b>😀\r{{ "x\ud800😀\ud800" }}\r\ntail\udc00</b>'],
        ['members and filter', '{{ item.title | upcase }} 😀\ud800'],
        ['condition with separate HTML fragments', '{% if value %}<b>{{ value }}</b>{% else %}😀\ud800{% endif %}'],
        ['raw tag terminates only at endraw', '{% raw %}😀\ud800 {{ x }} {% endrawL %}\r\n{% endraw %}'],
        ['raw ending inside string', '{{ "a\r\nb\ud800\udc00" }} {{ "c\n\udc00d" }}'],
        ['escaped quote next to surrogate', '{{ "a\\\"\ud800b\\\\\udc00" }}'],
        ['bare CR near control delimiters', '{%\rif value\r%}foo😀{% endif %}'],
        ['missing operand after supplementary source', '😀\ud800 {{ value | }}'],
        ['missing closer after interpolation', '<x>{{ value\r\ny\ud800'],
    ];
    const controls = {
        jinja: [
            ['raw comment contains template delimiters', '{# 😀\ud800 {{ foo }}\r\n{% raw %} #}x\udc00'],
            ['trim marker keeps original ranges', 'a{{- "😀\ud800" -}}b'],
            ['dict and nested calls', '{{ {"x": foo("\udc00😀")} }}'],
            ['multiline statement and lone CR', '{% for item in values\r\nif item.ok %}{{ item }}{% endfor %}'],
            ['unexpected close with later text', '{{ }} 😀\ud800'],
        ],
        liquid: [
            ['block and inline comments', '{% comment %}😀\ud800 {{ foo }}\r\n{% endcomment %}{% # a\udc00 %}'],
            ['trim marker keeps original ranges', 'a{{- "😀\ud800" -}}b'],
            ['multi-line liquid and raw ends', '{% liquid\n  echo "😀\ud800"\r\n  # x\udc00\n%}'],
            ['render arguments', "{% render '😀\ud800' with item as obj, title: '\udc00' %}"],
            ['unexpected close with later text', '{{ }} 😀\ud800'],
        ],
    };
    function snapshot(parser, source) {
        let tree;
        try { tree = parser.parse(source); }
        catch (error) {
            const match = /^No parse at (\d+)$/.exec(error.message);
            if (!(error instanceof SyntaxError) || !match) throw error;
            return {offset: Number(match[1])};
        }
        const nodes = [];
        let depth = 0;
        tree.iterate({mode: IterMode.IgnoreMounts,
            enter(node) { nodes.push([depth++, node.type.id, node.name, node.from, node.to]); },
            leave() { depth--; },
        });
        return {nodes};
    }
    for (const [grammar, language] of [['jinja', jinjaLanguage], ['liquid', liquidLanguage]]) {
        const strict = language.parser.configure({strict: true});
        const recovering = language.parser.configure({strict: false});
        for (const [name, source] of [...common, ...controls[grammar]]) {
            const units = source.split('').map(unit => unit.charCodeAt(0));
            console.log(JSON.stringify({grammar, name, units,
                strict: snapshot(strict, source), recovering: snapshot(recovering, source)}));
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
