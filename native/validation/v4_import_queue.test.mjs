import assert from 'node:assert/strict';
import {test} from 'node:test';
import {createRequire} from 'node:module';

const {dispatchQueue} = createRequire(import.meta.url)('../../static/js/document-import-queue.js');
const tick = () => new Promise(resolve => setImmediate(resolve));

test('heterogeneous queue starts four; first completion opens a slot; PDF engine limit is two', async () => {
    const rows = ['pdf', 'pdf', 'pdf', 'docx', 'tex', 'markdown'].map((kind, id) => ({kind, id}));
    const running = new Map(), started = [], finished = [];
    let max = 0;
    const execution = dispatchQueue(rows, {limit: () => 4, stopped: () => false, onError: assert.fail,
        run: async ({kind, id}) => {
            started.push(id);
            await new Promise(resolve => {
                running.set(id, {kind, resolve}); max = Math.max(max, running.size);
                assert.ok([...running.values()].filter(v => v.kind === 'pdf').length <= 2);
            });
            running.delete(id); finished.push(id);
        }});
    await tick();
    assert.deepEqual(started, [0, 1, 3, 4]);
    running.get(4).resolve(); await tick();
    assert.deepEqual(finished, [4]); assert.deepEqual(started, [0, 1, 3, 4, 5]);
    running.get(0).resolve(); await tick();
    assert.ok(running.has(2));
    for (const {resolve} of running.values()) resolve();
    await execution;
    assert.equal(new Set(started).size, rows.length);
    assert.equal(finished.length, rows.length); assert.equal(max, 4);
});

test('pause only stops unclaimed papers; accepted workers settle without cancellation or replay', async () => {
    const rows = Array.from({length: 8}, (_, id) => ({kind: 'docx', id}));
    let stop = false;
    const started = [], gates = [], finished = [];
    const execution = dispatchQueue(rows, {limit: () => 4, stopped: () => stop, onError: assert.fail,
        run: async row => {
            started.push(row.id);
            await new Promise(r => gates.push(r));
            finished.push(row.id);
        }});
    await tick();
    stop = true; gates.forEach(resolve => resolve()); await execution;
    assert.deepEqual(started, [0,1,2,3]); assert.deepEqual(finished, started);
});

test('native queue UI accepts four formats and LaTeX ZIP and opens a completed paper while another is still running', async () => {
    const {runInNewContext} = await import('node:vm');
    const {readFile} = await import('node:fs/promises');
    const source = await readFile(new URL('../../static/js/document-import-queue.js', import.meta.url), 'utf8');
    const nodes = new Map();
    class Node {
        constructor(id) { this.id = id; this.children = []; this.dataset = {}; }
        append(...items) { this.children.push(...items); for (const item of items) if (item?.id) nodes.set(item.id, item); }
        after(item) { this.append(item); }
        add(option) { this.children.push(option); }
        querySelector(key) { return node(key); }
        setAttribute(k, v) { this[k] = v; }
        replaceChildren() { this.children = []; }
    }
    const node = id => { if (!nodes.has(id)) nodes.set(id, new Node(id)); return nodes.get(id); };
    const doc = {getElementById: node, createElement: () => new Node(), readyState: 'complete', addEventListener() {}};
    const dbRows = new Map(), releases = new Map(), receipts = new Map(), notifications = [];
    const db = {
        transaction() {
            const tx = {objectStore: () => store};
            const store = {
                getAll() { return {result: [...dbRows.values()].map(structuredCloneSafe)}; },
                get(key) {
                    const request = {result: dbRows.get(key)};
                    queueMicrotask(() => request.onsuccess?.());
                    return request;
                },
                put(value) { dbRows.set(value.id, structuredCloneSafe(value)); },
            };
            setImmediate(() => tx.oncomplete());
            return tx;
        }
    };
    const structuredCloneSafe = value => structuredClone(value);
    const indexedDB = {open() {const req = {result: db}; queueMicrotask(() => req.onsuccess()); return req;}};
    let locked = false, selected = null, uuid = 0;
    const window = {__mathbankNativeOnly: true, confirm: () => true, addEventListener() {},
        MathBankDocumentQueueImport: {options: () => ({}), ready: () => true, snapshot: () => null,
            show: job => { selected = job.name; window.currentPdfTaskId = job.taskId; }}};
    class Form { constructor() { this.fields = new Map(); } append(k, v, name) { this.fields.set(k, name || v); } }
    const fetchDocumentImportJson = async (url, options) => {
        const parts = url.split('/'), id = parts[3], run = parts[4] === 'run';
        if (options?.method === 'POST' && !run) {
            const name = options.body.fields.get('file');
            const ext = name.split('.').at(-1).toLowerCase();
            receipts.set(id, {name, task_id: id, status: 'queued', document_type: ext === 'md' ? 'markdown' : ext === 'zip' ? 'tex_project' : ext});
            return {status:'success', task_id:id};
        }
        const task = receipts.get(id);
        if (run) {
            await new Promise(resolve => releases.set(task.name, resolve));
            task.status = 'completed'; task.data = [{content: 'synthetic question'}];
            task.diagnostics = task.document_type === 'tex_project'
                ? {tex_project: {entry:'卷/main.tex', files:['卷/main.tex','卷/part.tex'], visits:2}} : {};
            task.saved_cards = {};
        }
        return structuredClone(task);
    };
    const until = async condition => {
        for (let i = 0; i < 300 && !condition(); ++i) await tick();
        assert.ok(condition(), notifications.join('\n'));
    };
    const context = {window, document: doc, indexedDB, setTimeout, setInterval, clearInterval,
        navigator: {locks:{request: async (_, opts, fn) => {
            assert.equal(locked, false, 'review should reuse current running queue lock');
            locked = true; try {return await fn({});} finally {locked = false;}
        }}}, crypto:{randomUUID: () => String(++uuid)}, Option: class {constructor(t,v){this.value=v;}},
        FormData:Form, fetchDocumentImportJson, MathBankTimeouts:{UPLOAD_MS:30000},
        showToast:msg => notifications.push(msg)};
    runInNewContext(source, context);
    await until(() => node('documentQueueStart').disabled === true);
    assert.equal(node('documentQueueFiles').accept, '.docx,.pdf,.tex,.md,.zip');
    assert.equal(node('documentQueueConcurrency').value, '4');
    await window.MathBankDocumentQueue.add(['slow.docx','page.pdf','typeset.tex','ready.zip'].map(name => ({name})));
    const done = window.MathBankDocumentQueue.start();
    await until(() => releases.size === 4);
    releases.get('ready.zip')();
    const reviewButton = () => node('documentQueueList').children
        .find(row => row.children[0]?.textContent.startsWith('ready.zip'))
        ?.children.at(-1)?.children.find(b => b.textContent === '查看题目');
    await until(() => reviewButton()?.disabled === false);
    await reviewButton().onclick();
    assert.equal(selected, 'ready.zip');
    const reviewRow = node('documentQueueList').children
        .find(row => row.children[0]?.textContent.startsWith('ready.zip'));
    assert.ok(reviewRow.children.some(details =>
        details.children.some(label => label.textContent === '工程来源：卷/main.tex · 2 个 TeX 文件')));
    assert.equal(node('parsedCardsContainer').inert, false);
    assert.equal(window.MathBankDocumentQueue.reviewBusy(), false);
    assert.equal(window.MathBankDocumentQueue.active(), true);
    for (const resolve of releases.values()) resolve();
    await done;
    assert.equal(receipts.size, 4); assert.deepEqual(notifications, []);
    assert.equal(window.MathBankDocumentQueue.active(), false);
});
