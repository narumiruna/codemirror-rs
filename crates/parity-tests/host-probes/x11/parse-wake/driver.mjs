import {driveBrowser} from '../browser-driver.mjs';
// Use real platform timers, not --dump-dom's virtual time budget.
export default (chrome,args,url) => driveBrowser(chrome,args,url, async () => {});
