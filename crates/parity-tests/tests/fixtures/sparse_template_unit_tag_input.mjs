// node sparse_template_unit_tag_input.mjs <offline npm archives>
import assert from 'node:assert/strict';
import {appendFileSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'sparse-template-input-'));
const units = text => text.split('').map(unit => unit.charCodeAt(0));
try {
    const {load, install} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    appendFileSync(install('@codemirror/view').url, '\nexport {applyDOMChangeInner};\n');
    const {applyDOMChangeInner} = await load('@codemirror/view');
    const {Compartment, EditorSelection, EditorState, Text, Transaction} = await load('@codemirror/state');
    const {htmlLanguage} = await load('@codemirror/lang-html');
    const {xmlLanguage} = await load('@codemirror/lang-xml');
    const {jinja, closePercentBrace: jinjaPercent} = await load('@codemirror/lang-jinja');
    const {liquid, closePercentBrace: liquidPercent} = await load('@codemirror/lang-liquid');
    const {php} = await load('@codemirror/lang-php');

    for (const [language, bundle, gap, inner, percent] of [
        ['jinja', jinja(), '{{ word }}', '{{ word| }}', jinjaPercent],
        ['liquid', liquid(), '{{ word }}', '{{ word| }}', liquidPercent],
        ['php', php(), '<?= $word ?>', '<?= $word| ?>', []],
    ]) for (const [name, marked, key, mode = 'plain', separator = '||'] of [
        ['open after a template gap', [`${gap}<x-😀\ud800|`], '>'],
        ['slash after a template gap', [`<x-😀\udc00>${gap}<|>tail`], '/'],
        ['end tag after split attributes', [`<section title="x${gap}y"|`], '>'],
        ['split opening name', [`<x-${gap}tail|`], '>'],
        ['first unit after a gap still takes left association', [`${gap}|<section`], '>'],
        ['empty raw body appears after input', [`${gap}<style|`], '>'],
        ['type inside CSS', [`${gap}<style>a{content:"|"}</style>`], '>'],
        ['type inside JSX', [`${gap}<script type=text/jsx>const x = <X|</script>`], '>'],
        ['type inside template', [`<x>${inner}</x>`], '>'],
        ['markup first across stored lines', [`${gap}<x|`, `<y>${inner}</y>`], '>'],
        ['template first across stored lines', [`<y>${inner}</y>`, `${gap}<x|`], '>'],
        ['two markup selections', [`${gap}<x|`, `${gap}<y|`], '>'],
        ['accepted name rewrite', [`${gap}<x|`], '>', 'rename'],
        ['accepted raw name rewrite', [`${gap}<x|`], '>', 'raw-name'],
        ['decline after rewritten input in a script mount', ['<x|'], '>', 'wrap'],
        ['accepted XML after switch', [`${gap}<x|`], '>', 'switch-xml'],
        ['default denied', [`${gap}<x|`], '>', 'deny'],
        ['generated close denied', [`${gap}<x|`], '>', 'deny-close'],
        ['syntax only', [`${gap}<x|`], '>', 'bare'],
        ['percent between braces', [`${gap}<x>{|}</x>`], '%'],
        ['percent is independent of syntax context', [`<x>${inner.replace('|', '{|}')}</x>`], '%'],
        ['percent uses the reported range and replaces a different selection', ['😀{•} x|old¦'], '%'],
        ['percent replaces a secondary nonempty selection', ['😀{|}', 'prefix|old¦\ud800'], '%'],
        ['percent does not handle a nonempty reported range', ['{|c¦}'], '%'],
        ['percent declines with the caret between stored lines', ['{|', '}'], '%'],
        ['percent text can itself be the line separator', [`${gap}<x>{|}</x>`], '%', 'plain', '%%'],
        ['percent passes %%-input through', ['{|}'], '%%'],
        ['percent read-only policy belongs to the outer host', ['{|}'], '%', 'read-only'],
        ['percent uses one denied candidate', ['{|}'], '%', 'deny'],
        ['percent syntax only', ['{|}'], '%', 'bare'],
    ]) {
        const ranges = [];
        let offset = 0, reported;
        const lines = marked.map(line => {
            let text = '';
            for (const unit of line.split('')) {
                if (unit === '|') ranges.push([offset + text.length, offset + text.length]);
                else if (unit === '¦') ranges.at(-1)[1] = offset + text.length;
                else if (unit === '•') reported = [offset + text.length, offset + text.length];
                else text += unit;
            }
            offset += text.length + 1;
            return text;
        });
        const [from, to] = reported ?? ranges[0];
        const slot = new Compartment(), hooks = [], steps = [];
        const replacement = {
            rename: {from: from - 1, to: from, insert: 'z'},
            'raw-name': {from: from - 1, to: from, insert: 'script'},
            wrap: {from: 0, to: 0, insert: '<script>'},
        }[mode];
        // The exported percent handler reads the reported range, not a syntax tree.
        const attachment = key.startsWith('%') ? mode === 'bare' ? [] : percent :
            mode === 'bare' ? bundle.language : bundle;
        const start = EditorState.create({doc: Text.of(lines),
            selection: EditorSelection.create(ranges.map(([a, h]) => EditorSelection.range(a, h))),
            extensions: [slot.of(attachment),
                EditorState.allowMultipleSelections.of(true), EditorState.lineSeparator.of(separator),
                EditorState.readOnly.of(mode === 'read-only'),
                EditorState.changeFilter.of(tr => !(mode === 'deny' && tr.isUserEvent('input.type') ||
                    mode === 'deny-close' && tr.isUserEvent('input.complete'))),
                EditorState.transactionFilter.of(tr => {
                    hooks.push(`filter:${tr.annotation(Transaction.userEvent)}`);
                    if (!tr.isUserEvent('input.type')) return tr;
                    if (replacement) return [tr, {changes: replacement, sequential: true}];
                    if (mode === 'switch-xml') return [tr, {effects: slot.reconfigure(xmlLanguage)}];
                    return tr;
                }),
                EditorState.transactionExtender.of(tr => {
                    hooks.push(`extend:${tr.annotation(Transaction.userEvent)}`);
                    return null;
                }),
            ]});
        let batches = 0, accepted;
        const view = {
            state: start, composing: false, inputState: {composing: -1},
            dispatch(...specs) {
                batches++;
                const transactions = Array.isArray(specs[0]) ? specs[0] : specs[0] instanceof Transaction ?
                    specs : [this.state.update(...specs)];
                for (const tr of transactions) {
                    assert.equal(tr.startState, this.state);
                    this.state = tr.state;
                    accepted ??= tr.state;
                    steps.push({lines: this.state.doc.toJSON().map(units),
                        ranges: tr.state.selection.ranges.map(r => [r.anchor, r.head, r.assoc]),
                        event: tr.annotation(Transaction.userEvent), scroll: tr.scrollIntoView});
                }
            },
        };
        assert(applyDOMChangeInner(view, {from, to, insert: Text.of([key])}, null));
        assert.equal(batches, 1);
        const htmlBefore = htmlLanguage.isActiveAt(start, from, -1);
        const acceptedHtml = accepted.selection.ranges.map(r => htmlLanguage.isActiveAt(accepted, r.head, -1));
        console.log(JSON.stringify({language, name, lines: lines.map(units), ranges, at: [from, to],
            input: units(key), mode, separator: units(separator), htmlBefore, acceptedHtml, steps, hooks}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
