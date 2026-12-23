// Configuration belongs to the current desktop executable and registered library.
// No network fallback; opening this panel never registers a client or starts a server.
(() => {
    'use strict';
    const byId = id => document.getElementById(id);
    const trigger = byId('btn-settings-mcp');
    const invoke = window.__mathbankDesktop && window.__TAURI__?.core?.invoke;
    if (!trigger || typeof invoke !== 'function') return;
    const panel = byId('settings-tab-mcp');
    const select = byId('mcpSettingsClient');
    const preview = byId('mcpSettingsPreview');
    const copy = byId('mcpSettingsCopy');
    const retry = byId('mcpSettingsRetry');
    const status = byId('mcpSettingsStatus');
    const format = byId('mcpSettingsFormat');
    const clients = new Set(['codex', 'claude-code', 'claude-desktop', 'workbuddy']);
    let generation = 0;
    let active = false;
    let ready = '';
    const announce = message => { status.textContent = message; };
    function clear() {
        generation++;
        ready = '';
        preview.value = '';
        copy.disabled = true;
        retry.hidden = true;
        panel.setAttribute('aria-busy', 'false');
        announce('');
    }
    async function load() {
        if (!active) return;
        clear();
        const key = generation;
        const client = select.value;
        if (!clients.has(client)) {
            announce('请选择支持的客户端。');
            return;
        }
        const isCurrent = () => active && key === generation && select.value === client;
        format.textContent = client === 'codex' ? 'TOML' : 'JSON';
        panel.setAttribute('aria-busy', 'true');
        announce('正在生成当前题库的配置…');
        try {
            const config = await invoke('mcp_client_config', {client});
            if (!isCurrent()) return;
            if (typeof config !== 'string' || !config.trim()) throw Error('empty');
            ready = config;
            preview.value = ready;
            copy.disabled = false;
            announce('配置已生成，可复制到所选客户端。');
        } catch {
            if (!isCurrent()) return;
            announce('未能生成配置。请确认当前打开的是已登记题库，然后重试。');
            retry.hidden = false;
        } finally {
            if (isCurrent()) panel.setAttribute('aria-busy', 'false');
        }
    }
    async function copyConfig() {
        const key = generation;
        const text = ready;
        if (!active || !text || copy.disabled) return;
        const current = () => active && generation === key && ready === text;
        let copied = false;
        if (typeof navigator.clipboard?.writeText === 'function') {
            try {
                await navigator.clipboard.writeText(text);
                copied = true;
            } catch { /* Try explicit selection on WebViews without clipboard permission. */ }
        }
        if (!current()) return;
        if (!copied) {
            preview.focus();
            preview.select();
            try { copied = document.execCommand('copy') === true; } catch { /* manual fallback */ }
        }
        if (current()) announce(copied ? '已复制配置。' : '配置已选中，请按 Ctrl+C 或 ⌘C 手动复制。');
    }
    select.addEventListener('change', load);
    retry.addEventListener('click', load);
    copy.addEventListener('click', copyConfig);
    window.MathBankMcpSettings = Object.freeze({
        open() { active = true; return load(); },
        leave() { active = false; clear(); }
    });
    trigger.hidden = false;
    trigger.classList.remove('hidden');
})();
