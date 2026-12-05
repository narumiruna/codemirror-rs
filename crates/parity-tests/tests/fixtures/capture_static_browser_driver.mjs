import {driveBrowser} from '../../host-probes/x11/browser-driver.mjs';

export default function capture(chrome, args, url) {
    return driveBrowser(chrome, args, url, () => {});
}
