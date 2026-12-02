import {driveBrowser} from '../../host-probes/x11/browser-driver.mjs';

export default async function capture(chrome, args, url) {
    const captures = [];
    for (const scale of [1, 2]) {
        const result = await driveBrowser(chrome, [...args, '--window-size=1200,650',
            `--force-device-scale-factor=${scale}`], url, async ({page, evaluate, ready}) => {
            await ready('snippetLayout');
            for (const [name, fontPx] of [['one-dark', 20], ['light-large', 60], ['cleared', 60]]) {
                await evaluate(`snippetLayout.measure(${JSON.stringify(name)}, ${fontPx})`);
                const {data} = await page('Page.captureScreenshot', {format: 'png'});
                await evaluate(`snippetLayout.recordPixels(${JSON.stringify(data)})`);
            }
            await evaluate('snippetLayout.finish()');
        });
        captures.push(Buffer.from(result, 'base64'));
    }
    return Buffer.concat(captures).toString('base64');
}
