// Optional Chromium acceptance: NODE_PATH=<playwright module root> node native/validation/v4_mobile_drafts_browser.cjs
// Runs the shipped records entry point and real DOM events, using only synthetic in-memory IPC replies.
const assert = require('node:assert/strict');
const {resolve} = require('node:path');
const {chromium} = require('playwright');

(async () => {
    const browser = await chromium.launch({executablePath: process.env.CHROMIUM_BIN || undefined, headless: true});
    try {
        const page = await browser.newPage();
        page.on("pageerror", error => console.error(error.message));
        const draft = {title:'合成周测',subtitle:'',paper_type:'quiz',show_notice:false,show_secret:false,saved:500,
            questions:[{id:9,score:0},{id:2,score:12}]};
        const html = '<section id="recordsWorkspaceSection"><div class="records-filters"><label for="savedPaperSearch"></label></div><div id="savedPapersListContainer"></div></section>';
        await page.route('**/*', route => {
            if (route.request().url() === 'http://localhost/') return route.fulfill({contentType:'text/html',body:html});
            return route.abort();
        });
        await page.goto('http://localhost/');
        await page.evaluate(d => {
            window.__mathbankDesktop = true;
            window.bindQuestionFilterPopover = () => {}; // unrelated editor.js helper for the paper filter panel
            window.selectWorkspace = key => { document.body.dataset.workspace = key; };
            window.showToast = message => { window.lastToast = message; };
            window.confirmed = true;
            window.confirm = () => window.confirmed;
            window.fetch = async (url, options = {}) => {
                window.calls.push([url,options.method || 'GET']);
                if (url === '/api/papers') return Response.json({status:'success',data:[]});
                if (url === '/api/mobile-link/drafts') return Response.json({items:[d]});
                if (url.startsWith('/api/paper/questions?ids=')) {
                    if (window.mutate) window.PaperStore.meta.title = '保留修改';
                    const ids=url.split('=').pop().split(',').map(Number);
                    return Response.json({status:'success', data: window.missing ? [] : ids.map(id => ({id,content:'synthetic'}))});
                }
                throw Error('Unexpected request: '+url);
            };
            window.calls=[];
        },draft);
        await page.addScriptTag({path:resolve(__dirname,'../../static/js/paper.js')});
        const open = async () => { await page.evaluate(() => window.openSavedPapersModal()); return page.getByRole('combobox',{name:'接续手机选题'}); };
        const pick = async () => { const s=await open(); await s.selectOption('0'); await page.waitForFunction(()=> !document.querySelector('[data-phone-baskets]')?.disabled); };
        const snap = () => page.evaluate(()=>({cart:window.PaperStore.cart,meta:window.PaperStore.meta,workspace:document.body.dataset.workspace,toast:window.lastToast}));
        await pick();
        let v=await snap();
        assert.deepEqual(v.cart,draft.questions); assert.equal(v.meta.title,'合成周测'); assert.equal(v.workspace,'paper');
        assert.deepEqual(await page.evaluate(()=>JSON.parse(localStorage.getItem('mathbank_paper_cart'))),draft.questions);
        console.log('PASS: opening saved records and selecting a staged draft preserves order and zero score');
        await page.evaluate(()=> {window.PaperStore.cart=[{id:9,score:42}];window.PaperStore.meta.title='保留旧卷';});
        await pick(); v=await snap();assert.deepEqual(v.cart,[{id:9,score:42},{id:2,score:12}]);assert.equal(v.meta.title,'保留旧卷');
        console.log('PASS: merge retains existing score/title and adds only missing questions');
        await page.evaluate(()=>{window.PaperStore.cart=[];window.confirmed=false;});
        await pick();assert.deepEqual((await snap()).cart,[]);
        console.log('PASS: declining changes nothing');
        await page.evaluate(()=>{window.confirmed=true;window.missing=true;});await pick();assert.deepEqual((await snap()).cart,[]);
        console.log('PASS: missing questions cannot be partially applied');
        await page.evaluate(()=>{window.missing=false;window.mutate=true;});await pick();v=await snap();
        assert.deepEqual(v.cart,[]);assert.equal(v.meta.title,'保留修改');
        console.log('PASS: concurrent local edit is not overwritten');
        await page.evaluate(()=>{window.mutate=false;window.PaperStore.cart=Array.from({length:199},(_,i)=>({id:i+100,score:5}));});await pick();
        assert.equal((await snap()).cart.length,199);
        console.log('PASS: refuses merge beyond 200 questions');
        await page.evaluate(()=>{window.__mathbankDesktop=false;window.calls=[];});await open();assert.equal(await page.locator('[data-phone-baskets]').count(),0);
        assert.deepEqual(await page.evaluate(()=>window.calls),[['/api/papers','GET']]);
        console.log('PASS: ordinary web entry never requests paired-device drafts');
    } finally { await browser.close(); }
})().catch(e=>{console.error(e);process.exitCode=1;});
