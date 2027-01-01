import { chromium } from 'playwright';
import fs from 'fs'; const qs = JSON.parse(fs.readFileSync('q.json')).flatMap(x=>x.slice(1));
const b = await chromium.launch({channel:'chrome'}); const p = await b.newPage({locale:'fr-FR'});
p.on('response', async r => { if (r.url().includes('pathfinder') && (r.request().postData()||r.url()).includes('search')) { try { const v=await r.json(); const t=v.data?.searchV2?.tracksV2?.items||v.data?.searchV2?.topResultsV2?.itemsV2||[]; for (const i of t.slice(0,6)) { const d=i.item?.data; console.log('  ', JSON.stringify([d?.__typename,d?.name,d?.artists?.items?.map(a=>a.profile.name),i.matchedFields])); } } catch(e){console.log('  err',e.message)} } });
for (const q of qs) { console.log('## spotify', q); await p.goto('https://open.spotify.com/search/'+encodeURIComponent(q)+'/tracks',{waitUntil:'domcontentloaded'}).catch(e=>console.log(e.message)); await p.waitForTimeout(6000); }
await b.close();
