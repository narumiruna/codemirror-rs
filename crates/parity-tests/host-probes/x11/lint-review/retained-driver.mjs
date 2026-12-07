// Use real frame and scroll event delivery, not Chromium's virtual-time budget.
import {driveBrowser} from '../browser-driver.mjs';
export default (chrome, args, url) => driveBrowser(chrome, args, url, async () => {});
