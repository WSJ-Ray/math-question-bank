(() => {
    'use strict';
    function mount() {
        const launch = document.getElementById('paperMcpShare');
        const invoke = window.__mathbankDesktop && window.__TAURI__?.core?.invoke;
        if (!launch || !invoke) return;
        const dialog = document.getElementById('paperMcpShareDialog');
        const publish = document.getElementById('paperMcpShareCreate');
        const status = document.getElementById('paperMcpShareStatus');
        const list = document.getElementById('paperMcpShareList');
        const close = document.getElementById('paperMcpShareClose');
        let busy = false;

        async function refresh() {
            const rows = await invoke('manage_mcp_carts', { cartId: null });
            list.replaceChildren();
            for (const row of rows) {
                const li = document.createElement('li');
                const label = document.createElement('label');
                label.textContent = row.title + '（' + row.count + ' 题）';
                const token = document.createElement('input');
                token.readOnly = true;
                token.value = row.cart_id;
                token.setAttribute('aria-label', '选题篮分享编号');
                token.addEventListener('focus', () => token.select());
                const revoke = document.createElement('button');
                revoke.type = 'button';
                revoke.textContent = '撤回';
                revoke.addEventListener('click', async () => {
                    if (busy) return;
                    busy = true;
                    revoke.disabled = true;
                    try {
                        await invoke('manage_mcp_carts', { cartId: row.cart_id });
                        status.textContent = '已撤回，助手无法再读取这个编号。';
                        await refresh();
                    } catch (error) {
                        status.textContent = String(error);
                        revoke.disabled = false;
                    } finally { busy = false; }
                });
                const expires = document.createElement('small');
                const expiry = new Date(row.expires);
                expires.textContent = Number.isNaN(expiry.getTime()) ? '' : '有效至 ' + expiry.toLocaleString();
                label.append(token);
                li.append(label, expires, revoke);
                list.append(li);
            }
            if (!rows.length) {
                const empty = document.createElement('li');
                empty.textContent = '没有有效的选题篮分享。';
                list.append(empty);
            }
        }

        launch.hidden = false;
        launch.addEventListener('click', async () => {
            status.textContent = '';
            list.replaceChildren();
            dialog.showModal();
            try { await refresh(); } catch (error) { status.textContent = String(error); }
        });
        close.addEventListener('click', () => dialog.close());
        dialog.addEventListener('close', () => launch.focus());
        publish.addEventListener('click', async () => {
            if (busy) return;
            busy = true;
            publish.disabled = true;
            try {
                const payload = window.captureMcpPaperCart();
                if (!payload.items.length) throw Error('请先选择需要分享的题目。');
                const shared = await invoke('share_mcp_cart', { payload });
                if (!shared) {
                    status.textContent = '已取消，未创建分享。';
                    return;
                }
                status.textContent = '已分享 ' + shared.count + ' 题。复制下方编号交给你的本机助手；未向模型发送。';
                await refresh();
                list.querySelector('input')?.focus();
            } catch (error) {
                status.textContent = error instanceof Error ? error.message : String(error);
            } finally {
                busy = false;
                publish.disabled = false;
            }
        });
    }
    document.addEventListener('DOMContentLoaded', mount);
})();
