// Run via capture_browser_fixture.mjs with @codemirror/view.
import {Compartment, EditorState} from '@codemirror/state';

// Exercise the pinned fallback without requiring a browser that lacks tab-size.
Object.defineProperty(document.body, 'style', {value: {}});
const {EditorView, highlightSpecialChars} = await import('@codemirror/view');
const rows = [];
for (const [name, source, matcher, sizes] of [
    ['stock', 'a\t\t\0\r\ná\t👩‍💻\t\rz\t', null, [4, 8]],
    ['joiner-before-tab', '😀\u200d\tb\tc\t\r\n\t\u200d\t\u200d\tX\t', null, [4, 8]],
    ['exact-tab-wins', 'a\t字a\tx\t字', /\t字|字|x\t/gu, [4]],
    ['sources-not-flags', 'Y\t猫y\t', /[y]/gi, [3]],
    ['inactive', 'a\t\0', false, [4]],
]) {
    const config = new Compartment();
    const activate = (size) => [EditorState.tabSize.of(size),
        matcher === false ? [] : highlightSpecialChars(matcher ? {specialChars: matcher} : {})];
    const view = new EditorView({doc: source, parent: document.body, extensions: [config.of([])]});
    view.measure();
    const positions = [0];
    const enc = new TextEncoder();
    for (const part of source.match(/\r\n|[^]/gu) ?? []) {
        if (part.length === 2 && part !== '\r\n') positions.push(null);
        const prev = positions.at(part.length === 2 && part !== '\r\n' ? -2 : -1);
        positions.push(prev + enc.encode(part).length);
    }
    for (const tabSize of sizes) {
        view.dispatch({effects: config.reconfigure(activate(tabSize))});
        view.measure();
        const marks = [];
        const tabs = [];
        const baseUnit = view.defaultCharacterWidth / view.scaleX;
        for (const provider of view.state.facet(EditorView.decorations)) {
            const set = typeof provider === 'function' ? provider(view) : provider;
            for (let cursor = set.iter(); cursor.value; cursor.next()) {
                const widget = cursor.value.spec.widget;
                const range = [positions[cursor.from], positions[cursor.to]];
                if (typeof widget?.code === 'number') marks.push([...range, 'char', widget.code]);
                if (typeof widget?.width === 'number') {
                    const columns = widget.width / baseUnit;
                    if (Math.abs(columns - Math.round(columns)) > 1e-4) throw new Error('Unexpected tab width');
                    marks.push([...range, 'tab', Math.round(columns)]);
                    tabs.push(widget.width);
                }
            }
        }
        if (matcher !== false && tabs.length === 0) throw new Error(`Fallback was not activated in ${name}`);
        const dom = [...view.contentDOM.querySelectorAll('.cm-tab')];
        if (dom.length !== tabs.length || dom.some((node, i) => Math.abs(parseFloat(node.style.width) - tabs[i]) > 1e-3)) {
            throw new Error(`Tab widgets do not match DOM in ${name}`);
        }
        rows.push({name, source, tabSize, marks});
    }
    view.destroy();
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
