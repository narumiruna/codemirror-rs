// node stream_parser_regexp_scopes_and_sets.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.versions.node, '26.10.0');
assert.equal(process.versions.v8, '14.6.202.34-node.34');
assert.equal(process.versions.unicode, '17.0');
const root = mkdtempSync(join(tmpdir(), 'stream-regexp-scopes.'));
const R = String.raw;
const units = text => text == null ? null : text.split('').map(c => c.charCodeAt(0));
try {
    const modules = pinnedModules(resolve(process.argv[2]), root);
    assert.equal(modules.pins.get('@codemirror/streamparser').version, '6.0.0');
    const {StringStream} = await modules.load('@codemirror/streamparser');
    function record(source, flags, text, pos = 0, last = 0) {
        const stream = new StringStream(text, 4, 2);
        const regex = new RegExp(source, flags);
        stream.pos = pos;
        regex.lastIndex = last;
        const steps = [['setPos', pos], ['setLast', last]];
        for (const consume of [false, true]) {
            const m = stream.match(regex, consume);
            const value = m == null ? null : regex.global ? m.map(units) : {
                captures: [...m].map(units), index: m.index, input: units(m.input),
                names: Object.entries(m.groups ?? {}).map(([k, v]) => [k, units(v)]),
                indices: m.indices, namedIndices: m.indices.groups ? Object.entries(m.indices.groups) : null,
            };
            steps.push(['match', consume, value, stream.pos, regex.lastIndex]);
        }
        console.log(JSON.stringify({source, flags, text, steps}));
    }
    // The reference scope, not the capture scope, selects the comparison.
    for (const [source, flags] of [
        [R`^(?<c>.)(?i:\k<c>+?)$`, 'dy'], [R`^([\s\S])(?i:\1)+$`, 'd'],
        [R`^(s)(?i:\1)$`, 'd'], [R`^(?<c>.)(?-i:\k<c>)$`, 'di'],
        [R`^(.)?(?i:\1)$`, 'd'], [R`^(.)z(?i:\1)$`, 'd'],
        [R`^(?i:(.)(?-i:\1))$`, 'd'], [R`^(.)(?i:\1)$`, 'du'],
    ]) {
        for (const text of ['sS', 'ſS', 'sſ', 'iı', 'ᾀᾈ', 'SSs', 'ſſ', '']) record(source, flags, '🦀' + text, 2);
    }
    for (const [source, flags] of [[R`^(?-i:(?<c>.))(?i:\k<c>)$`, 'di'],
        [R`^(?i:(?:([sS])))(?-i:\1)$`, 'd'], [R`^(?-i:s|(.))(?i:\1)ſ$`, 'di'],
        [R`^(?=(.))(?i:\1)S$`, 'd']]) {
        for (const text of ['sS', 'ſS', 'sſ', 'ſſ', 'sSſ', 'SSſ']) record(source, flags, text);
    }
    record(R`(?<c>.)(?i:\k<c>)`, 'dg', '!sſ#Ss#ſſ', 1, 99);
    for (const source of [R`^s(.)?(?i:\1)ſ$`, R`^s(.)??\1ſ$`]) {
        for (const text of ['sſ', 'sSSſ', 'ssſſ', 'sſſſ']) record(source, 'di', text);
    }
    for (const flags of ['dyu', 'dyv', 'dgu', 'dgv']) {
        record(R`${'x'.repeat(300)}|(?<gap>\B)(?<right>.)?`, flags, 'x🦀a', 0, 2);
    }
    // No large match is needed: the unrelated branch makes the source long.
    for (const [n, atom, text] of [
        [256, '[k]', 'K'], [513, R`(?<c>.)\k<c>`, 'sſ'],
        [4097, R`(?<c>s)(?i:\k<c>)`, 'sſ'], [4097, R`(?<c>s)(?i:\k<c>)`, 'sS'],
    ]) record(`^(?:${'x'.repeat(n)}|${atom})$`, 'diy', text);

    // With only two literal branches the pin tries the longest first. A
    // third branch, even the empty string, can change the lookbehind capture.
    for (const atom of [R`[\q{zab|ab}]`, R`[\q{zab|ab|}]`, R`[\q{zab|ab|x}]`,
        R`[[\q{Zab|ab|long}][\q{!}]]`, R`[[\q{zab|ab|long|}]--[x-z]]`,
        R`[a-c\q{ab|}]`, R`[\q{ab|c|}&&[a-c]]`]) {
        for (const flags of ['dv', 'div']) {
            for (const text of ['zab!', 'ZAB!', 'c!', '!', 'x!']) {
                record(`^.*(?<=(?<suffix>${atom}))!$`, flags, text);
            }
            record(`^(?<prefix>${atom})(?<rest>.*)$`, flags, 'zab!');
        }
    }
    // A run of three common prefixes can be factored and sorted again.
    for (const [choices, input] of [['azab|ab', 'azab'], ['azab|ab|azzz', 'azab'],
        ['ababz|abz|abk|abb|ab', 'ababz'], ['azab|ab|ac|', 'azab'],
        ['🦀x🦀b|🦀b|🦁b|🦀z', '🦀x🦀b']]) {
        for (const flags of ['dv', 'div']) {
            const atom = R`[\q{${choices}}]`;
            record(`^.*(?<=(?<suffix>${atom}))!$`, flags, input + '!');
            record(`^.*(?<=^(?<suffix>${atom}))!$`, flags, input + '!');
        }
    }
    for (const [prop, suffix] of [['Emoji_Keycap_Sequence', '1️⃣'], ['RGI_Emoji_Flag_Sequence', '🇯🇵'], ['RGI_Emoji_Modifier_Sequence', '👍🏻']]) {
        for (const prefix of ['0', '1', 'Z', '🦀', '👍', '🇯', '\ue000']) {
            const atom = R`[\p{${prop}}\q{${prefix}${suffix}}]`;
            record(`^.*(?<=(?<s>${atom}))!$`, 'div', '🦀' + prefix + suffix + '!', 2);
        }
    }
    for (const atom of [R`[\q{zab|ab|}]`, R`[\p{Emoji_Keycap_Sequence}\q{z1️⃣}]`]) {
        const text = atom.includes('Keycap') ? 'z1️⃣!' : 'zab!';
        record(`^.*(?i:(?<=(?<s>${atom})))!$`, 'dv', text);
        record(`^.*(?-i:(?<=(?<s>${atom})))!$`, 'div', text);
        record(`^.*(?<!${atom})!$`, 'div', text);
        record(`^.*(?<=^(${atom}))!$`, 'div', text);
    }
    for (const [source, flags] of [[R`^(.) (?ii:\1)$`, 'd'], [R`[z-a\q{ab|}]`, 'dv'], [R`[^a-z\q{ab|}]`, 'dv']]) {
        assert.throws(() => new RegExp(source, flags), SyntaxError);
        console.log(JSON.stringify({source, flags, text: '', steps: null}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
