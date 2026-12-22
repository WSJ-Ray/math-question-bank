import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {test} from 'node:test';
import vm from 'node:vm';

const source = readFileSync(new URL('../../static/js/paper-live-preview.js', import.meta.url), 'utf8');

function fixture() {
    const window = {};
    vm.runInNewContext(source, {window, setTimeout, clearTimeout});
    let time = 0, key = 'A', active = true, nextId = 1;
    const pending = new Map(), requests = [];
    const preview = window.MathBankPaperLivePreview.create({
        snapshot: () => key == null ? null : {key, body: key},
        allowed: () => active,
        compile(draft) {
            return new Promise((resolve, reject) => requests.push({draft, resolve, reject}));
        },
        changed() {},
        now: () => time,
        defer(fn, after) {
            const id = nextId++;
            pending.set(id, {fn, when: time + after});
            return id;
        },
        cancel: id => pending.delete(id),
        quietMs: 1200,
        intervalMs: 5000
    });
    return {
        preview, requests, pending,
        key(value) {key = value; preview.sync();},
        active(value) {active = value; preview.sync();},
        async tick(ms) {
            await new Promise(setImmediate);
            const until = time + ms;
            for (;;) {
                const upcoming = [...pending].sort((a, b) => a[1].when - b[1].when)[0];
                if (!upcoming || upcoming[1].when > until) break;
                const [id, next] = upcoming;
                time = next.when;
                pending.delete(id);
                next.fn();
                await new Promise(setImmediate);
            }
            time = until;
        }
    };
}

test('disabled, inactive and incomplete papers do not compile', async () => {
    const f = fixture();
    f.preview.sync();
    await f.tick(9000);
    assert.equal(f.requests.length, 0);
    f.active(false);
    f.preview.setEnabled(true);
    await f.tick(9000);
    assert.equal(f.requests.length, 0);
    f.key(null);
    f.active(true);
    await f.tick(9000);
    assert.equal(f.requests.length, 0);
    f.key('ready');
    await f.tick(1200);
    assert.equal(f.requests.length, 1);
    assert.equal(f.requests[0].draft.body, 'ready');
});

test('debounces edits, never overlaps requests and drops stale completions', async () => {
    const f = fixture();
    f.preview.setEnabled(true);
    await f.tick(600);
    f.key('B');
    await f.tick(1199);
    assert.equal(f.requests.length, 0);
    await f.tick(1);
    assert.deepEqual(f.requests.map(r => r.draft.key), ['B']);
    f.key('C');
    f.key('D');
    await f.tick(5000);
    assert.equal(f.requests.length, 1);
    f.requests[0].resolve('stale PDF');
    await f.tick(0);
    assert.equal(f.preview.ready(), null);
    assert.deepEqual(f.requests.map(r => r.draft.key), ['B','D']);
    f.requests[1].resolve('current PDF');
    await f.tick(0);
    assert.equal(f.preview.ready(), 'current PDF');
    f.key('E');
    assert.equal(f.preview.ready(), null);
    await f.tick(4999);
    assert.equal(f.requests.length, 2);
    await f.tick(1);
    assert.deepEqual(f.requests.map(r => r.draft.key), ['B','D','E']);
});

test('stops queued requests on leave and ignores an old session’s in-flight result', async () => {
    const f = fixture();
    f.preview.setEnabled(true);
    f.preview.setEnabled(false);
    assert.equal(f.pending.size, 0);
    await f.tick(3000);
    assert.equal(f.requests.length, 0);
    f.preview.setEnabled(true);
    await f.tick(1200);
    assert.equal(f.requests.length, 1);
    f.preview.setEnabled(false);
    f.preview.setEnabled(true);
    f.requests[0].resolve('old session PDF');
    await f.tick(0);
    assert.equal(f.preview.ready(), null);
    await f.tick(5000);
    f.requests[1].resolve('new session PDF');
    await f.tick(0);
    assert.equal(f.preview.ready(), 'new session PDF');
});

test('failed requests are never auto-retried for the same draft', async () => {
    const f = fixture();
    f.preview.setEnabled(true);
    await f.tick(1200);
    f.requests[0].reject(new Error('XeLaTeX unavailable'));
    await f.tick(0);
    assert.equal(f.preview.view().failure, 'XeLaTeX unavailable');
    f.preview.sync();
    await f.tick(30000);
    assert.equal(f.requests.length, 1);
    f.preview.sync(true);
    await f.tick(1200);
    assert.equal(f.requests.length, 2);
});



test('production entry compiles locally and opens desktop viewer only on an explicit click', async () => {
    const calls = [];
    const node = () => ({addEventListener(){}, setAttribute(){}, removeAttribute(){}, hidden:false, disabled:false});
    const nodes = new Map();
    const document = {
        body: {dataset: {workspace: 'paper'}},
        addEventListener(){},
        getElementById(id) {
            if (!nodes.has(id)) nodes.set(id, node());
            return nodes.get(id);
        }
    };
    const window = {
        addEventListener(){},
        matchMedia: () => ({matches:false, addEventListener(){}}),
        MathBankClient: {desktop:true, previewPdf(blob, kind) {calls.push({blob, kind});}}
    };
    const fetch = async (path, request) => {
        calls.push({path, request});
        return new Response('%PDF-1.7\n%%EOF\n', {headers: {'content-type': 'application/pdf'}});
    };
    const pending = [];
    const defer = fn => pending.push(fn);
    const context = vm.createContext({window, document, setTimeout:defer, clearTimeout(){}, bindQuestionFilterPopover(){}, fetch, URL});
    vm.runInContext(source, context);
    const paper = readFileSync(new URL('../../static/js/paper.js', import.meta.url), 'utf8');
    vm.runInContext(paper, context);
    window.PaperStore.cart = [{id:7, score:8, content_override:'仅本卷题文'}];
    window.PaperStore.questionsMap[7] = {id:7, content:'原题文', question_type:'detailed_answer'};
    assert.equal(calls.length, 0);
    window.togglePaperLivePreview();
    await pending.shift()();
    assert.equal(calls.length, 1);
    assert.equal(calls[0].path, '/api/paper/export/pdf');
    const payload = JSON.parse(calls[0].request.body);
    assert.equal(payload.target, 'paper');
    assert.equal(payload.questions[0].content_override, '仅本卷题文');
    assert.equal(nodes.get('paperLiveOpen').hidden, false);
    assert.equal(nodes.get('paperLiveFrame').hidden, true);
    await window.openReadyPaperLivePdf();
    assert.equal(calls.length, 2);
    assert.equal(calls[1].kind, 'paper');
    assert.equal(await calls[1].blob.text(), '%PDF-1.7\n%%EOF\n');
    window.togglePaperLivePreview();
    assert.equal(nodes.get('paperLivePanel').hidden, true);
    await window.openReadyPaperLivePdf();
    assert.equal(calls.length, 2);
});


test('shared Tauri and HTTP UI asset manifest serves the controller before paper.js', () => {
    const assets = readFileSync(new URL('../ui_assets.txt', import.meta.url), 'utf8');
    assert.ok(assets.split('\n').includes('text/javascript; charset=utf-8\tjs/paper-live-preview.js'));
    const html = readFileSync(new URL('../../static/index.html', import.meta.url), 'utf8');
    const controller = html.indexOf('src="/static/js/paper-live-preview.js"');
    assert.ok(controller >= 0 && controller < html.indexOf('src="/static/js/paper.js"'));
});
