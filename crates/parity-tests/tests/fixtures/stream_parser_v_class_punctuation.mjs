// node crates/parity-tests/tests/fixtures/stream_parser_v_class_punctuation.mjs <local-archives>
// Captured with Node 26.10.0 (V8 14.6, Unicode 17.0) and @codemirror/streamparser 6.0.0.
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'stream-v-class-punctuation.'));
try {
    const archives = resolve(process.argv[2]);
    const name = '@codemirror/streamparser';
    const modules = pinnedModules(archives, root);
    const archive = join(archives, '@codemirror__streamparser', `streamparser-${modules.pins.get(name).version}.tgz`);
    // The pinned package has no runtime dependencies. Do not use the loader's download fallback.
    assert.ok(existsSync(archive), 'local archive required');
    const {StringStream} = await modules.load(name);
    const R = String.raw;
    const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));

    function capture(source, flags, text, pos = 0, lastIndex = 0, consume = true, invalid = false) {
        const input = {source: units(source), flags, text: units(text), pos, lastIndex, consume};
        if (invalid) {
            assert.throws(() => new RegExp(source, flags), SyntaxError, source);
            console.log(JSON.stringify({...input, invalid}));
            return;
        }
        const regex = new RegExp(source, flags);
        const stream = new StringStream(text, 4, 2);
        stream.start = stream.pos = pos;
        regex.lastIndex = lastIndex;
        const match = stream.match(regex, consume);
        const result = match && {captures: match.map(units), indices: [...match.indices]};
        console.log(JSON.stringify({...input, result, end: stream.pos, lastAfter: regex.lastIndex, current: units(stream.current())}));
    }

    for (const flags of ['dv', 'div', 'diu']) {
        for (const text of ['#', '$', 'a', 'A', '🦀', '\ud800']) {
            capture(R`^([\P{Ll}#$])$`, flags, text);
        }
    }
    for (const source of [R`^([#$!]+)$`, R`^([!#$]+)$`]) {
        for (const flags of ['d', 'du', 'dv']) {
            for (const text of ['!#$', '%']) capture(source, flags, text);
        }
    }
    for (const [source, yes, no] of [
        [R`^([&!]+)$`, '&!', '#'],
        [R`^([!&]+)$`, '!&', '#'],
        [R`^([^^!]+)$`, '#$', '^'],
        [R`^([^#$]+)$`, '!^', '#'],
        [R`^([a^!]+)$`, 'a^!', '#'],
        [R`^([!-#$]+)$`, '"#$', '%'],
        [R`^([#!-%]+)$`, '!#%', '&'],
        [R`^([!&&[!#$]])$`, '!', '#'],
        [R`^([!&&\!&&[!#$]])$`, '!', '#'],
        [R`^([[#$]--\#])$`, '$', '#'],
        [R`^([[[#$]--[#]]&&\$])$`, '$', '#'],
        [R`^([\u{23}#\x24$\&\&\^\^]+)$`, '##$$&&^^', '!'],
        [R`^([\]#$\[]+)$`, ']#$[', '&'],
        [R`^([\p{ASCII}&&[#$]])$`, '$', 'A'],
        [R`^([\q{#$|!%|\u{23}#|\}#$|\[#$}])$`, '}#$', '#'],
        [R`^([\q{#$|!%|\u{23}#|\}#$|\[#$}])$`, '!%', '}#'],
        [R`^([[\q{#$|!%|\u{23}#}]--\q{!%}])$`, '#$', '!%'],
        [R`^([\q{\b#$}])$`, '\b#$', 'b#$'],
        [R`^([\q{^!|\u{5e}^}])$`, '^!', '!^'],
    ]) {
        capture(source, 'dv', yes);
        capture(source, 'dv', no);
    }
    for (const [source, flags, yes, no] of [
        [R`^((?i:[\P{Ll}#$])(?-i:[\P{Ll}#$]))$`, 'dv', '#A', '#a'],
        [R`^((?-i:[\P{Ll}#$])(?i:[^\P{Ll}#$]))$`, 'div', '$A', '$#'],
        [R`^(\p{ASCII})(\P{ASCII})([\p{ASCII}])([\P{ASCII}])([#$]+)$`, 'div', 'KKKſ#$', 'KKKſ#$'],
        [R`^([\P{Ll}&&[#$]])$`, 'div', '$', '^'],
        [R`^([\P{Ll}#$])(?<=([\P{Ll}#$]))!$`, 'div', '$!', 'A!'],
    ]) {
        capture(source, flags, yes);
        capture(source, flags, no);
    }
    capture(R`([#$]+)`, 'dvy', '🦀#$!', 2, 0, false);
    capture(R`([#$]+)`, 'dvy', '🦀!#$', 2, 1);
    capture(R`([#$]+)`, 'dvy', '🦀!#$', 2, 1, false);
    capture(R`([#$])`, 'dvy', '🦀!#$', 2, 0);
    capture(R`([\q{#$|#$!}])`, 'dvy', '🦀#$!!', 2);

    for (const double of '&& !! ## $$ %% ** ++ ,, .. :: ;; << == >> ?? @@ ^^ `` ~~'.split(' ')) {
        capture(`[a#${double}#]`, 'dv', '#', 0, 0, true, true);
        capture(String.raw`[\q{#${double}$}]`, 'dv', '#', 0, 0, true, true);
    }
    for (const source of [
        R`[^^^!]`, R`[\P{Ll}#$##]`, R`[\P{Ll}&&&]`, R`[!&&&]`, R`[&&#$]`,
        R`[!&&]`, R`[!&&[#$]--[!]]`, R`[!&&[#$]$]`, R`[!#$&&[!]]`, R`[!#$--[!]]`,
        R`[!#!-]`, R`[#!-#--$]`, R`[#$-!]`, R`[#!{}]`, R`[\u{+23}#$]`,
        R`[\p{not_a_property}#$]`, R`[^\q{#$|!%}]`, R`[\q{#$\u{bad!}}]`,
        R`[\q{#$[}]`, R`[\q{#$]}]`, R`[\q{#$--!}]`,
    ]) capture(source, 'dv', '#', 0, 0, true, true);
} finally {
    rmSync(root, {recursive: true, force: true});
}
