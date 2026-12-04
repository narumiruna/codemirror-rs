// node crates/parity-tests/tests/fixtures/stream_parser_v_character_property_sets.mjs /tmp/java-assigned-pins.10yGCH
// Captured with Node 26.10.0 (V8 14.6, Unicode 17.0).
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'stream-v-character-property-sets.'));
try {
    const name = '@codemirror/streamparser';
    const archives = resolve(process.argv[2]);
    const modules = pinnedModules(archives, root);
    assert.ok(existsSync(join(archives, '@codemirror__streamparser', `streamparser-${modules.pins.get(name).version}.tgz`)), 'local archive required');
    const {StringStream} = await modules.load(name);
    const R = String.raw;
    const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
    function capture(source, flags, text, pos = 0, lastIndex = 0, consume = true) {
        const input = {source: units(source), flags, text: units(text), pos, lastIndex, consume};
        let regex;
        try {
            regex = new RegExp(source, flags);
        } catch (error) {
            if (!(error instanceof SyntaxError)) throw error;
            console.log(JSON.stringify({...input, invalid: true}));
            return;
        }
        const stream = new StringStream(text, 4, 2);
        stream.start = stream.pos = pos;
        regex.lastIndex = lastIndex;
        const match = stream.match(regex, consume);
        const result = match && (regex.global ? match.map(units) : {
            captures: [...match].map(value => value == null ? null : units(value)),
            index: match.index,
            indices: [...match.indices],
            namedIndices: Object.entries(match.indices.groups ?? {}),
        });
        console.log(JSON.stringify({...input, result, end: stream.pos, lastAfter: regex.lastIndex, current: units(stream.current())}));
    }

    for (const atom of [
        R`[\P{Lowercase_Letter}1]`, R`[^\P{Ll}1]`, R`[\P{gc=Ll}a-z]`,
        R`[[\P{Ll}]1]`, R`[[^\p{Ll}]1]`, R`[[^\P{Ll}]1]`, R`[^[[\P{Ll}]1]]`,
        R`[\P{Ll}&&\p{ASCII}]`, R`[\p{ASCII}--\P{Ll}]`, R`[\p{Ll}&&[A-Z]]`,
        R`[[\P{Ll}1]--[0-9]--\p{Zs}]`, R`[\p{ASCII}&&[^\P{Ll}1]&&[a-z]]`,
        R`[^\P{Ll}&&\p{ASCII}]`, R`[^\p{ASCII}--\p{Ll}]`,
        R`[\P{Ll}\w]`, R`[\p{ASCII}--\W]`, R`[\P{Ll}--\d]`,
        R`[[\P{Ll}--\D]\s]`, R`[\P{Ll}--\S]`, R`[\p{Ll}&&[]]`,
        R`[\P{Ll}&&\p{Any}]`, R`[\P{Ll}&&\p{Surrogate}]`,
        R`[\p{ASCII}1]`, R`[\P{ASCII}1]`, R`[^\p{ASCII}1]`, R`[^\P{ASCII}1]`,
        R`[[\P{Ll}[^]]--[A-Z]]`, R`[\p{Script_Extensions=Greek}--\p{Lu}]`,
    ]) {
        for (const text of ['A', 'a', '1', 'K', 'ſ', 'Σ', 'ς', '𐐀', '🦀', '\ud800', '\udc00', ' ', '\n', '', '11']) {
            capture(`^(${atom})$`, 'div', text);
        }
    }

    for (const atom of [R`\p{ASCII}`, R`\P{ASCII}`, R`[\p{ASCII}]`, R`[\P{ASCII}]`,
        R`[^\p{ASCII}]`, R`[^\P{ASCII}]`]) {
        for (const text of ['A', 'K', 'ſ', 'ı', '\x00', '\x7f', '\x80', '🦀', '\ud800', '\n']) {
            capture(`^(${atom})$`, 'div', text);
        }
    }

    for (const args of [
        [R`^\p{ASCII}$`, 'diu', 'K'],
        [R`^\P{ASCII}$`, 'diu', 'K'],
        [R`^((?i:\p{ASCII}))$`, 'dv', 'K'],
        [R`^((?i:\P{ASCII}))$`, 'dv', 'K'],
        [R`^(?-i:[\p{ASCII}])\P{ASCII}+$`, 'div', 'KKſ'],
        [R`^.(?<=\P{ASCII})!`, 'div', 'K!'],
        [R`^([\P{Ll}1])$`, 'diu', 'A'],
        [R`^([\P{Ll}1])$`, 'dv', 'A'],
        [R`^([\P{Ll}1])$`, 'dv', 'a'],
        [R`^((?i:[\P{Ll}1]+))(?-i:[\P{Ll}1])$`, 'dv', '7!A'],
        [R`^((?i:[\P{Ll}1]+))(?-i:[\P{Ll}1])$`, 'dv', '7aA'],
        [R`^(?-i:[\P{Ll}1])([\P{Ll}1])$`, 'div', 'Aa'],
        [R`^(?-i:[\P{Ll}1])([\P{Ll}1])$`, 'div', 'A1'],
        [R`^(?<word>[^\P{Ll}1]+)(?<tail>[\P{Ll}1])$`, 'div', 'AK𐐀🦀'],
        [R`^(?<word>[^\P{Ll}1]+)(?<tail>[\P{Ll}1])$`, 'div', 'A\ud800'],
        [R`^(?<run>[\P{Ll}1]{1,3})\1$`, 'div', '1🦀1🦀'],
        [R`^([\P{Ll}1]+)1$`, 'div', '🦀11'],
        [R`^([\P{Ll}1]+?)1`, 'div', '🦀111'],
        [R`^([\p{Ll}&&[]])?(1)$`, 'div', '1'],
        [R`^.(?<=([^\P{Ll}1]))!`, 'div', 'A!'],
        [R`^.(?<=([^\P{Ll}1]))!`, 'div', '1!'],
        [R`^.(?<=(\p{Lu}|[\P{Ll}&&\p{Any}]))!`, 'div', '🦀!'],
        [R`^.(?<=([\P{Ll}&&\p{Any}]))!`, 'div', '\udc00!'],
        [R`^.(?<=([\P{ASCII}&&[a-z]]))!`, 'div', 'K!'],
        [R`^.(?<!([\P{Ll}&&\p{Any}]))!`, 'div', 'A!'],
        [R`^.(?<=.(?=([^\P{Ll}1])))A`, 'div', '1A'],
        [R`^(?=.(?<=([^\P{Ll}1])))A`, 'div', 'A'],
        [R`([\P{Ll}1]+)`, 'divy', '🦀A42', 2, 1],
        [R`([^\P{Ll}1]+)`, 'divy', '🦀AK42', 2, 0, false],
        [R`[^\P{Ll}1]+`, 'divg', '!A42z🦀', 1, 9],
        [R`[\P{Ll}1]+`, 'divgy', '!1🦀A2', 1, 3],
        [R`([\P{Ll}1]+)`, 'divy', 'A\ud8001\udc00A', 1, 0],
        [R`^[\P{Ll}&&[\uD800-\uDFFF]]$`, 'div', '\ud800'],
        [R`^[\P{Ll}&&[\uD800-\uDFFF]]$`, 'div', '🦀'],
        [R`^[\P{Ll}&&[\b-\r]]$`, 'div', '\x08'],
        [R`^[\P{Ll}&&[\uD83E\uDD80]]$`, 'div', '🦀'],
        [R`^[\P{Ll}&&[\u{D83E}\u{DD80}]]$`, 'div', '🦀'],
        [R`^[\P{Ll}&&[\u{D83E}\u{DD80}]]$`, 'div', '\ud83e'],
        [R`^[\P{Ll}&&[🦀]]$`, 'div', '🦀'],
        [R`^[\P{Ll}&&[[&]\&]]$`, 'div', '&'],
        [R`^[\p{Ll}&]$`, 'div', 'A'],
        [R`^[\P{Ll}&]$`, 'div', '!'],
        [R`^[\P{Ll}&&[\[\]\/\-\|]]$`, 'div', ']'],
        [R`^[\P{Ll}1]+A$`, 'div', '1'.repeat(96) + '!'],
        [R`^\P{Ll}[\P{Ll}][^\P{Ll}][^\P{Ll}1]$`, 'div', '1🦀aK'],
        [R`^\P{Ll}[\P{Ll}][^\P{Ll}][^\P{Ll}1]$`, 'div', 'A🦀aK'],
    ]) capture(...args);

    for (const source of [
        R`^[\P{not_a_property}1]$`, R`^[\P{LL}1]$`, R`^[\P{RGI_Emoji}1]$`,
        R`^[\P{Ll}-x]$`, R`^[x-\p{Ll}]$`, R`^[\P{Ll}z-a]$`, R`^[\P{Ll}\a]$`,
        R`^[\P{Ll}&&&1]$`, R`^[\P{Ll}&&&]$`, R`^[\P{Ll}&&]$`, R`^[\P{Ll}--]$`,
        R`^[\P{Ll}&&]]$`, R`^[\P{Ll}--]]$`, R`^[\P{Ll}!-]]$`,
        R`^[\P{Ll}&&[a]--[b]]$`, R`^[\P{Ll}a&&b]$`, R`^[\P{Ll}&&a-z]$`,
        R`^[\P{Ll}\u{+41}]$`, R`^[\P{Ll}!!]$`, R`^[\P{Ll}^]$`,
        R`^[^\P{Ll}\q{ab}]$`, R`^[^\P{Ll}[\p{RGI_Emoji}]]$`,
    ]) capture(source, 'div', 'A');
} finally {
    rmSync(root, {recursive: true, force: true});
}
