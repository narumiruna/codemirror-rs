// Run with capture_browser_fixture.mjs and @codemirror/theme-one-dark.
import {EditorView} from '@codemirror/view';
import {EditorState} from '@codemirror/state';
import {highlightingFor} from '@codemirror/language';
import {tags} from '@lezer/highlight';

// Capture the theme's own declarations before style-mod expands selectors.
// Computed style alone cannot distinguish a declaration from inherited paint.
const theme = EditorView.theme;
let spec, options;
EditorView.theme = (styles, config) => {
    spec = styles;
    options = config;
    return theme(styles, config);
};
const pkg = await import('@codemirror/theme-one-dark');
EditorView.theme = theme;
const {color, oneDarkTheme, oneDarkHighlightStyle: style, oneDark} = pkg;
const state = EditorState.create({extensions: oneDark});
if (oneDark.length !== 2 || oneDark[0] !== oneDarkTheme || !state.facet(EditorView.darkTheme) ||
    style.scope !== undefined || style.themeType !== undefined ||
    highlightingFor(state, [tags.keyword]) !== style.style([tags.keyword])) throw Error('unexpected preset');
const rows = [ ['exports', ...Object.keys(pkg)], ['options', JSON.stringify(options)] ];
for (const [key, value] of Object.entries(color)) rows.push(['color', key, value]);
function declarations(selector, props) {
    for (const [key, value] of Object.entries(props)) {
        if (typeof value === 'object') declarations(key.replace('&', selector), value);
        else rows.push(['view', selector, key, value]);
    }
}
for (const [selector, props] of Object.entries(spec)) declarations(selector, props);
for (const {tag, ...props} of style.specs) {
    rows.push(['syntax', [tag].flat().join(','), ...Object.entries(props).map(([k,v]) => `${k}=${v}`)]);
}
globalThis.nativeSupport = rows.map(row => row.join('\t'));
