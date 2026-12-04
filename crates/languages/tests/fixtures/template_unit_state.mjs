// node template_unit_state.mjs <offline npm archive root> > template_unit_state.jsonl
// Use the stock outer parser and node properties, without the HTML wrapper.
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const units = text => text.split('').map(ch => ch.charCodeAt(0));
const span = range => range ? [range.from, range.to] : null;
const emit = row => console.log(JSON.stringify(row));
assert.equal(process.argv.length, 3, 'provide offline npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'template-unit-state-'));
try {
    const {load, pins, installed} = pinnedModules(archives, scratch);
    // Require local archives before calling the SHA512-checking loader.
    for (const {name, version, tarball} of pins.values()) {
        const file = tarball?.split('/').at(-1) ?? `${name.split('/').at(-1)}-${version}.tgz`;
        assert(existsSync(join(archives, name.replace('/', '__'), file)), file);
    }
    const {Compartment, EditorState, Prec, Text} = await load('@codemirror/state');
    const {IndentContext, foldable, foldNodeProp, forceParsing, getIndentation, indentNodeProp,
        language, languageDataProp, syntaxTree} = await load('@codemirror/language');
    const {NodeProp} = await load('@lezer/common');
    const {getStyleTags, highlightTree, tags} = await load('@lezer/highlight');
    const {jinjaLanguage} = await load('@codemirror/lang-jinja');
    const {liquidLanguage} = await load('@codemirror/lang-liquid');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const outer = stock => {
        const copy = stock.configure({});
        assert(copy.parser.hasWrappers());
        copy.parser.wrappers = [];
        assert(stock.parser.hasWrappers());
        return copy;
    };
    const jinja = outer(jinjaLanguage), liquid = outer(liquidLanguage);
    emit({kind: 'pins', packages: [...installed.keys()].sort().map(name => {
        const {version, integrity} = pins.get(name);
        return [name, version, integrity];
    })});
    const tagNames = new Map(Object.entries(tags).map(([name, tag]) => [tag, name]));
    for (const modifier of ['definition', 'special', 'standard', 'function'])
        tagNames.set(tags[modifier](tags.variableName), `variableName.${modifier}`);
    const names = list => list.map(tag => {
        assert(tagNames.has(tag), `unmapped tag ${tag}`);
        return tagNames.get(tag);
    });
    const prefixes = ['{%','{%-', '{%-  ', ' \t{% end', '{%-elif', '{% elsif', '{% when', '{%else',
        ' \u00a0\ufeff\u2028\u2029\r\n{%-\u3000else', '{% endif', '{% End', '{% else ', '{% else\n',
        '{%else%}', '{%--else', 'x{%end', '\u0085{%end', '{%\u180eend', '{%\u200bend',
        '\ud800{%end', '{%\udc00end', '😀{%end', ''];
    const keys = ['autocomplete', 'closeBrackets', 'commentTokens', 'indentOnInput', 'wordChars'];
    const metadata = (state, at, side) => Object.fromEntries(keys.map(key => [key,
        key === 'indentOnInput' ? state.languageDataAt(key, at, side).length : state.languageDataAt(key, at, side)]));
    function complete(state) {
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, state.doc.length, 5000));
        return view.state;
    }
    const stored = (lines, extensions) => EditorState.create({doc: Text.of(lines), extensions});
    function nodes(tree) {
        const result = [];
        let depth = 0;
        tree.iterate({enter(n) { result.push([depth++, n.type.id, n.name, n.from, n.to]); }, leave() { depth--; }});
        return result;
    }
    function snapshot(state, lang) {
        const source = state.doc.toString(), tree = syntaxTree(state);
        assert.equal(tree.length, source.length);
        assert.equal(tree.prop(NodeProp.mounted), undefined);
        const highlights = [], folds = [], indents = [];
        highlightTree(tree, {style: list => names(list).join(' ') || null},
            (from, to, style) => highlights.push([from, to, style.split(' ')]));
        const ctx = new IndentContext(state);
        for (let n = 1; n <= state.doc.lines; n++) {
            const {from, to} = state.doc.line(n);
            folds.push(span(foldable(state, from, to)));
            indents.push(getIndentation(ctx, from) ?? null);
        }
        const simulated = [];
        for (const tag of source.matchAll(/\{%[- ]*|{{[- ]*|\(/g)) {
            const at = tag.index + tag[0].length;
            for (const simulateDoubleBreak of [false, true]) {
                const ctx = new IndentContext(state, {simulateBreak: at, simulateDoubleBreak});
                simulated.push([at, simulateDoubleBreak, getIndentation(ctx, at) ?? null]);
            }
        }
        const inner = source.indexOf('😀') + 1;
        const positions = [0, inner, source.length];
        return {units: units(source), nodes: nodes(tree), highlights, folds, indents, simulated,
            regions: lang.findRegions(state).map(span),
            presence: positions.map(at => [-1, 1].map(side => lang.isActiveAt(state, at, side))),
            data: positions.map(at => [-1, 1].map(side => metadata(state, at, side)))};
    }
    const common = [
        ['empty', ['']],
        ['conditional', ['<div>😀\ud800\rraw</div>', '\t{% if value', ' and other %}',
            'plain {{ item.title | upcase }}\udc00', '\u00a0{%- else %}', ' fallback', '\t{% endif %}', '']],
        ['raw and quoted units', ['{% raw %}😀\ud800 {{ x }}\r\nkeep', '{% endraw %}',
            '\udc00{{ "x\ud800😀\ud800" }}']],
        ['stored breaks', ['{{ item.title', ' | upcase }}']],
        ['LF in stored content', ['{{ item.title\n | upcase }}']],
        ['strict failure with supplementary units', ['<p>😀\ud800</p>', '{{ value | }}']],
    ];
    const controls = {
        jinja: [
            ['comment and dict', ['{# a😀\ud800', ' tail\udc00 #}', '{{ {"clé": value.name, "a": 1} }}']],
            ['named and generic statements', ['  {% block title %}', '  {% for item in values %}',
                '{{ item | upper }}', '{% endfor %}', '{% endblock %}']],
        ],
        liquid: [
            ['comment and filter arguments', ['{% comment %}a😀\ud800', ' tail\udc00{% endcomment %}',
                '{% # inline %}{{ item["x"] | default: "x", fallback: true }}']],
            ['directive rules and missing row', ['  {% case value %}', ' {% when 1 %}', 'body',
                '  {% endcase %}', '  {% tablerow item in values %}', '{{ item }}', '{% endtablerow %}']],
            ['skipped inline comment in a tag', ['  {% liquid # comment', 'echo "x"', '%}']],
        ],
    };
    for (const lang of [jinja, liquid]) {
        const grammar = lang.name;
        const rows = lang.parser.nodeSet.types.map(t => {
            const style = getStyleTags({type: t});
            return [t.id, t.name, t.isTop, t.isSkipped, t.isAnonymous, t.isError,
                t.prop(NodeProp.group) ?? null, t.prop(NodeProp.openedBy) ?? null, t.prop(NodeProp.closedBy) ?? null,
                !!t.prop(indentNodeProp), !!t.prop(foldNodeProp), t.prop(languageDataProp) === lang.data,
                style ? [names(style.tags), style.inherit, style.opaque] : null];
        });
        const stock = lang.data.combine([])[0];
        emit({kind: 'rows', grammar, rows, keys: Object.keys(stock).sort(), prefixes: prefixes.map(units),
            matches: prefixes.map(prefix => stock.indentOnInput.test(prefix))});
        for (const [label, lines] of [...common, ...controls[grammar]]) {
            const state = complete(stored(lines, [EditorState.lineSeparator.of('|'), lang]));
            assert.deepEqual(state.doc.toJSON(), lines);
            let offset = null;
            try { lang.parser.configure({strict: true}).parse(state.doc.toString()); }
            catch (error) {
                const match = /^No parse at (\d+)$/.exec(error.message);
                if (!(error instanceof SyntaxError) || !match) throw error;
                offset = Number(match[1]);
            }
            const snap = snapshot(state, lang);
            let edit;
            if (label === 'conditional') {
                const at = state.doc.toString().indexOf('😀') + 1;
                const after = complete(state.update({changes: {from: at, to: at + 1, insert: 'q'}}).state);
                edit = {at, after: snapshot(after, lang)};
            }
            emit({kind: 'source', grammar, label, lines: lines.map(units), offset, ...snap, edit});
        }
    }

    const bad = ['😀\ud800', '{{ value | }}'];
    const good = ['\udc00<p>😀\ud800</p>{{ "x\ud800😀\ud800" }}'];
    for (const [template, other] of [[jinja, liquid], [liquid, jinja]]) {
        const strict = template.configure({strict: true}, `${template.name} strict`);
        for (const [label, starting, before, proposal, hook] of [
            ['switch and reject', other, bad, bad],
            ['switch and repair', other, bad, good],
            ['switch and replace candidate', other, bad, bad, 'replace'],
            ['switch and reject changes', other, good, bad, 'reject'],
            ['switch from JSON', jsonLanguage, ['{}'], good],
            ['first install checks starting text', [], bad, good],
        ]) {
            const slot = new Compartment();
            const extensions = [slot.of(starting)];
            if (hook === 'replace') extensions.push(EditorState.transactionFilter.of(tr => [{
                effects: tr.effects, changes: {from: 0, to: tr.startState.doc.length, insert: Text.of(good)},
            }]));
            if (hook === 'reject') extensions.push(EditorState.changeFilter.of(() => false));
            const start = starting.length === 0 ? stored(before, extensions) : complete(stored(before, extensions));
            let result;
            let phase = 'prepare';
            try {
                const tr = start.update({effects: slot.reconfigure(strict),
                    changes: {from: 0, to: start.doc.length, insert: Text.of(proposal)}});
                phase = 'state';
                const state = complete(tr.state);
                result = {units: units(state.doc.toString()), nodes: nodes(syntaxTree(state))};
            } catch (error) {
                const match = /^No parse at (\d+)$/.exec(error.message);
                if (!(error instanceof SyntaxError) || !match) throw error;
                result = {phase, offset: Number(match[1])};
            }
            emit({kind: 'switch', grammar: template.name, label, from: starting.name ?? 'bare', hook,
                before: before.map(units), proposal: proposal.map(units), accepted: (hook === 'replace' ? good : hook === 'reject' ? before : proposal).map(units), result});
        }
        for (const config of [[other, strict], [strict, Prec.high(other), other], [other, other, strict]]) {
            const state = complete(stored(bad, config));
            assert.equal(state.facet(language), other);
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
