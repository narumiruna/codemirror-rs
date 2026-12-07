import assert from 'node:assert/strict';
import {setTimeout as delay} from 'node:timers/promises';
import {driveBrowser} from '../browser-driver.mjs';
export default (chrome,args,url)=>driveBrowser(chrome,args,url,async({page,ready,evaluate})=>{
  assert.equal((await page('Browser.getVersion')).product,'Chrome/159.0.8154.6');
  await ready('placementScene');
  for(const dir of ['ltr','rtl','ltr-center','rtl-center']) for(const width of dir.endsWith('center')?[900]:[900,300]) {
    await page('Emulation.setDeviceMetricsOverride',{width,height:400,deviceScaleFactor:1,mobile:false});
    if(width===900) await evaluate(`placementScene.open('${dir}')`);
    await delay(300);await evaluate(`placementScene.sample(${dir.endsWith('center')})`);
  }
  await evaluate('placementScene.done()');
});
