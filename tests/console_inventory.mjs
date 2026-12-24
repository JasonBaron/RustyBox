import assert from 'node:assert/strict';
import {healthCandidates,healthSelection,catalogTitles,inventoryScope,mountSummary,groupInventory,sendSelection,selectionState,consoleEvidence} from '../web/js/console-inventory.js';
const iso={library_id:1,item_id:10,title_id:'12345678',name:'Two disc game',kind:'iso',disc:1,discs:2,media_id:'AABBCCDD',available:true,size:9000,relpath:'disc1.iso'};
const god={...iso,library_id:2,item_id:20,kind:'god',disc:null,size:4000,packages:[{path:'00007000/A',disc:1,discs:2,media_id:'AABBCCDD',bytes:2000},{path:'00007000/B',disc:2,discs:2,media_id:'11223344',bytes:2000}]};
const groups=groupInventory([iso,god],[{title_id:'12345678',name:'Game',path:'/Hdd1/GOD/12345678',packages:[{disc:1,media_id:'AABBCCDD',health:null}]}]);
assert.equal(groups.length,1);assert.equal(groups[0].slots.length,2);assert.equal(groups[0].slots[0].source.kind,'god');assert.equal(groups[0].slots[0].status,'present_unverified');assert.equal(groups[0].slots[1].status,'missing');
const selected=sendSelection(groups[0].slots.map((s)=>s.source));assert.equal(selected.items.length,1);assert.deepEqual(selected.packages[20],['00007000/A','00007000/B']);
const partial=groupInventory([iso],[]);assert.deepEqual(partial[0].missing_discs,[2]);assert.equal(partial[0].review,true);
assert.equal(groupInventory([iso],[{title_id:'12345678',name:'Game',path:'/Hdd1/GOD/12345678'}])[0].slots[0].status,'title_only');
assert.equal(groupInventory([iso],[],false)[0].slots[0].status,'not_scanned');

const copies = [
  {title_id:iso.title_id, path:'/Hdd1/GOD/12345678', packages:[{...god.packages[0], health:'missing data'}]},
  {title_id:iso.title_id, path:'/Usb0/Games/12345678', packages:[god.packages[0]]},
];
const [multi] = groupInventory([god], copies);
assert.equal(multi.slots[0].status, 'present_unverified');
assert.deepEqual(multi.slots[0].locations.map((p) => p.location), [
  '/Hdd1/GOD/12345678/00007000/A', '/Usb0/Games/12345678/00007000/A',
]);
assert.deepEqual(multi.slots[1].locations, []);
assert.ok(multi.searchText.includes('usb0/games'));
const [other] = groupInventory([{...iso, discs:1, media_id:'FEEDBEEF'}], copies);
assert.equal(other.slots[0].status, 'different_release');
assert.equal(other.review, true);
assert.equal(consoleEvidence({...iso, media_id:'00000000'}, copies).status, 'unverified_release');
assert.equal(consoleEvidence(iso, [copies[0]]).status, 'incomplete');
assert.equal(consoleEvidence(iso, [{path:'/Hdd1/Games', packages:[]}]).status, 'title_only');

const selectedDisc = new Set([multi.slots[1].key]);
assert.deepEqual(selectionState(multi, selectedDisc), {checked:false, indeterminate:true, disabled:false});
const [damaged] = groupInventory([{...god, health:'first disc damaged', packages:copies[0].packages.concat(god.packages[1])}], []);
assert.equal(damaged.slots[0].selectable, false);
assert.equal(damaged.slots[1].selectable, true);
assert.deepEqual(selectionState(damaged, selectedDisc), {checked:true, indeterminate:false, disabled:false});
assert.equal(selectionState(groupInventory([],copies)[0], new Set()).disabled, true);
console.log('Console grouping, source selection, disc locations, release conflicts and partial selections passed');

const catalog_source={provider:"romm",item_id:"99",file_id:"22"};
const [rommGame]=groupInventory([god,{...iso,catalog_source,name:"Catalog title"}],[]);
assert.equal(rommGame.name,"Catalog title");
assert.equal(rommGame.slots[0].source.kind,"god");
assert.deepEqual(sendSelection([rommGame.slots[0].sources[1]]).catalog_sources[10],catalog_source);
const zar={...iso,kind:"zar",library_id:3,item_id:32,catalog_source};
const choices=catalogTitles([zar,iso,god,{...iso,title_id:"22222222"}]);
const [combined]=groupInventory(choices,[]);
assert.equal(choices.length,3);
assert.deepEqual(combined.slots[0].sources.map(s=>s.kind),["zar","god","iso"]);
assert.equal(inventoryScope("auto",{items:choices,romm:{matched:1}}),"0");
const request=sendSelection([combined.slots[0].source]);
assert.equal(groupInventory([god,{...zar,health:"bad archive"}],[])[0].slots[0].source.kind,"god");
assert.equal(groupInventory([god,{...zar,available:false}],[])[0].slots[0].source.kind,"god");
assert.equal(groupInventory([god,{...zar,catalog_source:null}],[])[0].slots[0].source.kind,"god");
assert.equal(request.items[0].item_id,32);
assert.equal(request.exact_source,true);
assert.deepEqual(request.catalog_sources[32],catalog_source);
const verified={...god.packages[0],verified_at_upload:true};
assert.equal(consoleEvidence(iso,[{packages:[verified]}]).status,"verified_at_upload");
assert.equal(consoleEvidence(iso,[{packages:[{...verified,health:"missing"}]}]).status,"incomplete");

const local = {items:[iso,god],romm:{roms:58,matched:0}};
for (const scope of ["auto", "romm"]) {
  assert.equal(inventoryScope(scope, local), "0");
  assert.equal(inventoryScope(scope, {items:local.items}), "0");
  const catalog = {items:[{...iso,catalog_source:{item_id:"1"}}],romm:{roms:3,matched:1}};
  assert.equal(inventoryScope(scope, catalog), "romm");
  assert.equal(inventoryScope("0",catalog),"0");
  catalog.items[0].available = false;
  assert.equal(inventoryScope(scope, catalog), "0");
}
assert.equal(inventoryScope("1",local),"1");
assert.match(mountSummary({iso:0,zar:44,zip:8}),/0 ISO.XISO · 44 ZAR · 8 ZIP/);
assert.match(mountSummary(null),/Refresh/);

const drives = ["Hdd1/GOD","Usb0/Games"];
const broken = groupInventory([iso,god],[copies[0]]);
const matches = healthCandidates(broken,drives);
assert.equal(matches.length,1);
assert.equal(matches[0].source.kind,"god");
assert.equal(matches[0].layout,"titleid");
const selection = healthSelection(matches);
assert.deepEqual(selection.targets[20],[{path:"/Hdd1/GOD/12345678/00007000/A",disc:1,media_id:"AABBCCDD"}]);
assert.equal(selection.repair && selection.checksum_readback,true);
assert.equal(selection.after_copy,"none");
assert.equal(healthCandidates([multi],drives).length,0);
assert.equal(healthCandidates([other],drives).length,0);
assert.equal(healthCandidates(broken,["Usb0/Games"]).length,0);
assert.equal(healthCandidates(groupInventory([iso],[{...copies[0],packages:[{...copies[0].packages[0],path:"00007000/AABBCCDD"}]}]),drives)[0].source.kind,"iso");
assert.equal(healthCandidates(broken,drives,new Set()).length,0);
assert.equal(consoleEvidence(iso,[{packages:[{...god.packages[0],size_confirmed:true}]}]).status,"size_confirmed");
{
  const remote = {...iso, library_id:-1, item_id:-4503599627370496, name:"RomM edition", catalog_source};
  const [g]=groupInventory([god,remote],[]);
  assert.equal(g.name,remote.name);
  assert.equal(g.slots[0].source.item_id,remote.item_id);
  const selection=JSON.parse(JSON.stringify(sendSelection([g.slots[0].source])));
  assert.deepEqual(selection.items,[{library_id:-1,item_id:remote.item_id}]);
  assert.deepEqual(selection.catalog_sources[remote.item_id],catalog_source);
}
