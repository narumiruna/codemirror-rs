// node php_raw_utf16.mjs <local archives> > php_raw_utf16.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide offline npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'php-raw-utf16.'));
try {
    const {load, pins} = pinnedModules(archives, scratch);
    for (const name of ['@lezer/common', '@lezer/highlight', '@lezer/lr', '@lezer/php']) {
        const {version} = pins.get(name);
        assert(existsSync(join(archives, name.replace('/', '__'), `${name.split('/')[1]}-${version}.tgz`)));
    }
    const {parser} = await load('@lezer/php');
    const cases = {
        Program: [
            ['empty', ''],
            ['raw identifier and string units', '$\uD800 = "😀\uD800\uD800"; $\uDC00 = $\uD800;'],
            ['literal CR and LF in comments', '// 😀\uD800\r$x = 1;\n# あ\r\n$x = 2;'],
            ['quoted and doubled escape units', "$x = 'a😀\ud800\\\\b'; $y = \"\\xAF\\u{1F600}\\1234\udc00\";"],
            ['interpolation and nullable member', '$x = "a😀\uD800${name}{$array[1]}$user?->name";'],
            ['casts and both line ending widths', '$x = (\r\nINT) 1; $y = ( object\r) $x;'],
            ['case-insensitive keywords', 'WhIlE (TrUe) { BrEaK; }'],
            ['Kelvin sign after a keyword-like ASCII name', 'while (TRUE) { BrEaK; }'],
            ['lower-case static and class', 'class S { public static function f() { return Thing::class; } }'],
            ['upper-case static and class', 'CLASS S { PUBLIC STATIC function f() { return Thing::CLASS; } }'],
            ['mixed spelling of static and class', 'cLaSs S { public StAtIc function f() { return Thing::ClAsS; } }'],
            ['lone surrogate in heredoc delimiter', "$x = <<<\uD800tag\r\nhi😀\udc00\n  \uD800tag;"],
            ['nowdoc tag uses code-unit equality', "$x = <<<'TAG\uDC00'\rvalue\uD800😀\nTAG\uDC00;"],
            ['distinct surrogates do not close heredoc', '$x = <<<\uD800tag\nare\n\uD801tag\nyes\n\uD800tag;'],
            ['noncharacter and NUL string content', '$x = "a\0\uFFFF😀b";'],
            ['unfinished after supplementary text', '$x = "😀\uDC00" + ;'],
            ['unterminated quote', '$x = "😀\uD800'],
            ['unterminated block comment', '$x=1; /* 😀\uD800'],
        ],
        Template: [
            ['empty', ''],
            ['text before and after PHP', '<b>😀\uD800</b>\r<?= "\uDC00" ?> <i>x</i>'],
            ['raw HTML is not mounted', '<style>div { color:red }</style><?php echo "😀"; ?>'],
            ['lexical HTML after closing token', '<? echo "😀\uD800" /* x */ ?>hi\uDC00<?= 1 ?>'],
            ['closing-like tokens in strings', '<?php echo "x ?>\uD800";\r\n?>tail'],
            ['multiline PHP and raw text', 'x\r<?php //😀\uD800\r\n\t$v = 7;\r?>\r\n\uDC00'],
            ['template can end inside PHP', '<x><?php $variable = "😀\uD800";'],
            ['cannot skip a lone surrogate before a missing statement', '<?php $x = "😀\uD800" + ; ?>tail'],
        ],
    };
    function snapshot(variant, source) {
        let tree;
        try { tree = variant.parse(source); }
        catch (error) {
            const match = /^No parse at (\d+)$/.exec(error.message);
            if (!(error instanceof SyntaxError) || !match) throw error;
            return {offset: Number(match[1])};
        }
        const nodes = [];
        let depth = 0;
        tree.iterate({
            enter(node) { nodes.push([depth++, node.type.id, node.name, node.from, node.to]); },
            leave() { depth--; },
        });
        return {nodes};
    }
    for (const [top, inputs] of Object.entries(cases)) {
        const strict = parser.configure({top, strict: true});
        const recovering = parser.configure({top, strict: false});
        for (const [name, source] of inputs) {
            const units = source.split('').map(unit => unit.charCodeAt(0));
            console.log(JSON.stringify({name, top, units,
                strict: snapshot(strict, source), recovering: snapshot(recovering, source)}));
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
