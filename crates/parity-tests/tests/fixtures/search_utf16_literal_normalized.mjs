// node crates/parity-tests/tests/fixtures/search_utf16_literal_normalized.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'search-utf16-normalized-'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), scratch);
    assert.equal(pins.get('@codemirror/search').version, '6.7.3');
    const {ChangeSet, EditorState, Text} = await load('@codemirror/state');
    const {SearchQuery, replaceAll, search, setSearchQuery} = await load('@codemirror/search');
    const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
    const lines = doc => doc.toJSON().map(units);
    const wire = changes => changes.toJSON().map(part =>
        Array.isArray(part) ? [part[0], ...part.slice(1).map(units)] : part);
    const high = '\ud835', low = '\udc00', mathA = high + low;
    const deseretUpper = '\u{10400}', deseretLower = '\u{10428}', deseretLowerHalf = '\udc28';
    const accents = ['é e\u0301 É E\u0301'];
    const mathLine = ['x' + mathA + 'A'];

    for (const [name, input, query, ignoreCase = false, from = 0, to] of [
        ['composed query and both source forms', accents, 'é'],
        ['decomposed query with ignore case', accents, 'E\u0301', true],
        ['partial accents end imprecisely only in composed text', accents, 'e'],
        ['partial accents start imprecisely only in composed text', accents, '\u0301'],
        ['whole query reorders marks but source does not', ['a\u0315\u0300 a\u0300\u0315'], 'a\u0315\u0300'],
        ['full ligature', ['ﬃ ffi'], 'ffi'],
        ['first partial hit consumes the rest of a ligature', ['ﬃff'], 'f'],
        ['fallback inside a ligature has an imprecise start', ['ﬃfi'], 'fi'],
        ['normalization across a stored LF with a content CR', ['é\r', 'ﬃ'], 'e\u0301\r\nffi'],
        ['supplementary scalar decomposes to one unit', mathLine, 'A'],
        ['supplementary query also decomposes to one unit', mathLine, mathA],
        ['compatibility decomposition precedes lowercasing', mathLine, 'a', true],
        ['dotted I matches an imprecise prefix', ['İ i I ı'], 'i', true],
        ['dotted I matches its complete expansion', ['İ i\u0307 I'], 'i\u0307', true],
        ['lowercase is not full case folding', ['ß SS ss'], 'ss', true],
        ['whole-query lowercase uses final sigma but source lowercase is per scalar', ['ΟΣ Ος οσ ος'], 'ΟΣ', true],
        ['lone surrogates split query casing context', ['Οσ' + high + 'Α Ος' + high + 'Α'], 'ΟΣ' + high + 'Α', true],
        ['lone surrogates are not replacement characters', [high + '\ufffd' + low], '\ufffd'],
        ['lone surrogates survive alongside a decomposed query', [low + 'é' + high], low + 'e\u0301' + high],
        ['case mapping retains a precise low-half start', [deseretUpper + deseretLower], deseretLowerHalf, true],
        ['imprecise high-half match includes the original low half', [deseretUpper + '\ud801'], '\ud801', true],
        ['same low half without ignore case', [deseretUpper + deseretLower], deseretLowerHalf],
        ['window ending after a decomposed base cannot see the mark', ['ée\u0301'], 'é', false, 0, 2],
        ['full scalar cannot normalize at a right clip', mathLine, 'A', false, 1, 2],
        ['right clip exposes a precise high half', mathLine, high, false, 1, 2],
        ['left clip exposes a precise low half', mathLine, low, false, 2, 3],
        ['left clip prevents the case mapping of a pair', [deseretUpper], deseretLowerHalf, true, 1, 2],
    ]) {
        const doc = Text.of(input);
        const end = to ?? doc.length;
        const spec = new SearchQuery({search: query, caseSensitive: !ignoreCase, literal: true});
        const matches = [...spec.getCursor(doc, from, end)].map(hit => [hit.from, hit.to, hit.precise]);
        console.log(JSON.stringify({kind: 'cursor', name, lines: lines(doc), query: units(query), ignoreCase,
            range: [from, end], matches}));
    }

    const separator = '::';
    for (const [name, input, query, insert, ignoreCase = false] of [
        ['replace standalone bases but not partial accent expansions', accents, 'e', ['X']],
        ['skip every imprecise hit', ['ﬃﬃ'], 'fi', ['X']],
        ['do not retry an overlapping precise hit after skipping an imprecise one', ['fﬀ ff'], 'ff', ['X']],
        ['replace complete expansions and keep replacement units lossless', ['ﬃ ffi'], 'ffi', [high + '\n', low]],
        ['skip lowercased dotted I and replace precise bases', ['İ i I ı'], 'i', ['X'], true],
        ['do not round precise low-half replacements', [deseretUpper + deseretLower], deseretLowerHalf, ['X'], true],
    ]) {
        const doc = Text.of(input);
        const initial = EditorState.create({doc, extensions: [search(), EditorState.lineSeparator.of(separator)]});
        const spec = new SearchQuery({search: query, replace: insert.join(separator), caseSensitive: !ignoreCase, literal: true});
        const state = initial.update({effects: setSearchQuery.of(spec)}).state;
        let tx;
        const replaced = replaceAll({state, dispatch(change) { tx = state.update(change); }});
        assert.equal(replaced, !!tx);
        console.log(JSON.stringify({kind: 'replace', name, lines: lines(doc), query: units(query), ignoreCase,
            insert: lines(Text.of(insert)), wire: wire(tx?.changes ?? ChangeSet.empty(doc.length)), result: lines(tx?.newDoc ?? doc)}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
