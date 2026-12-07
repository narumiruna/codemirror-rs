// capture_browser_fixture.mjs <archives> <chrome> codemirror,@codemirror/lang-go ../setup/browser.mjs driver.mjs
import setup from '../setup/driver.mjs';
export default (chrome, args, url) => setup(chrome, args, url + '#go');
