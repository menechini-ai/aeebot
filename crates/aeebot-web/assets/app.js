(() => {
  'use strict';

  // ── i18n (en, pt-BR) ────────────────────────────────────────────────
  const I18N = {
    en: {
      newTopic: 'New topic', search: 'Search topics', status: 'Status', close: 'Close',
      welcomeTitle: 'How can I help?',
      welcomeBody: 'Ask anything. Aeebot can read files, run commands and search the web.',
      composer: 'Message Aeebot…', send: 'Send',
      loginTitle: 'Access token', signIn: 'Sign in',
      loginBody: 'Paste the token printed by aeebot webui, or open the full link from the terminal.',
      noTopics: 'No topics yet', deleteTopic: 'Delete topic', confirmDelete: 'Delete this topic?',
      copy: 'Copy', copied: 'Copied', args: 'Arguments', result: 'Result',
      model: 'Model', version: 'Version', tools: 'Tools', unauthorized: 'Invalid token',
      failed: 'Request failed', newChatTitle: 'New topic',
      s1: 'Summarize this project', s2: 'List files in the workspace', s3: 'Search the web for Rust news',
    },
    'pt-BR': {
      newTopic: 'Novo tópico', search: 'Buscar tópicos', status: 'Status', close: 'Fechar',
      welcomeTitle: 'Como posso ajudar?',
      welcomeBody: 'Pergunte o que quiser. O Aeebot lê arquivos, executa comandos e pesquisa na web.',
      composer: 'Mensagem para o Aeebot…', send: 'Enviar',
      loginTitle: 'Token de acesso', signIn: 'Entrar',
      loginBody: 'Cole o token exibido por aeebot webui, ou abra o link completo do terminal.',
      noTopics: 'Nenhum tópico ainda', deleteTopic: 'Excluir tópico', confirmDelete: 'Excluir este tópico?',
      copy: 'Copiar', copied: 'Copiado', args: 'Argumentos', result: 'Resultado',
      model: 'Modelo', version: 'Versão', tools: 'Ferramentas', unauthorized: 'Token inválido',
      failed: 'A requisição falhou', newChatTitle: 'Novo tópico',
      s1: 'Resuma este projeto', s2: 'Liste os arquivos do workspace', s3: 'Pesquise novidades de Rust na web',
    },
  };
  const lang = (navigator.language || 'en').toLowerCase().startsWith('pt') ? 'pt-BR' : 'en';
  const t = (k) => I18N[lang][k] || I18N.en[k] || k;

  // ── helpers ─────────────────────────────────────────────────────────
  const $ = (id) => document.getElementById(id);
  const el = (tag, cls, text) => {
    const n = document.createElement(tag);
    if (cls) n.className = cls;
    if (text !== undefined) n.textContent = text;
    return n;
  };
  const esc = (s) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');

  let toastTimer;
  function toast(msg) {
    const n = $('toast');
    n.textContent = msg; n.hidden = false;
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => { n.hidden = true; }, 3000);
  }

  // ── safe markdown ───────────────────────────────────────────────────
  // Input is HTML-escaped first, so only the tags produced below can appear.
  function inline(src) {
    let s = esc(src);
    const codes = [];
    s = s.replace(/`([^`\n]+)`/g, (_, c) => { codes.push(c); return '\u0000' + (codes.length - 1) + '\u0000'; });
    s = s.replace(/\[([^\]\n]+)\]\((https?:\/\/[^\s)]+)\)/g,
      (_, label, url) => '<a href="' + url + '" target="_blank" rel="noopener noreferrer">' + label + '</a>');
    s = s.replace(/\*\*([^*\n]+)\*\*/g, '<strong>$1</strong>');
    s = s.replace(/(^|[^*\w])\*([^*\n]+)\*(?!\w)/g, '$1<em>$2</em>');
    return s.replace(/\u0000(\d+)\u0000/g, (_, i) => '<code>' + codes[+i] + '</code>');
  }

  function renderMarkdown(text) {
    const blocks = [];
    const body = text.replace(/```([\w+-]*)\n([\s\S]*?)```/g, (_, lang, code) => {
      blocks.push({ lang, code: code.replace(/\n$/, '') });
      return '\n\u0001' + (blocks.length - 1) + '\u0001\n';
    });
    const out = [];
    let list = null; // 'ul' | 'ol'
    let para = [];
    const flushPara = () => { if (para.length) { out.push('<p>' + para.map(inline).join('<br>') + '</p>'); para = []; } };
    const closeList = () => { if (list) { out.push('</' + list + '>'); list = null; } };
    for (const line of body.split('\n')) {
      let m;
      if ((m = line.match(/^\u0001(\d+)\u0001$/))) {
        flushPara(); closeList();
        const b = blocks[+m[1]];
        out.push('<div class="codeblock">' + (b.lang ? '<span class="lang">' + esc(b.lang) + '</span>' : '') +
          '<button class="copy" type="button">' + esc(t('copy')) + '</button><pre><code>' + esc(b.code) + '</code></pre></div>');
      } else if ((m = line.match(/^(#{1,3})\s+(.*)$/))) {
        flushPara(); closeList();
        out.push('<h' + m[1].length + '>' + inline(m[2]) + '</h' + m[1].length + '>');
      } else if ((m = line.match(/^\s*[-*+]\s+(.*)$/))) {
        flushPara(); if (list !== 'ul') { closeList(); out.push('<ul>'); list = 'ul'; }
        out.push('<li>' + inline(m[1]) + '</li>');
      } else if ((m = line.match(/^\s*\d+[.)]\s+(.*)$/))) {
        flushPara(); if (list !== 'ol') { closeList(); out.push('<ol>'); list = 'ol'; }
        out.push('<li>' + inline(m[1]) + '</li>');
      } else if ((m = line.match(/^>\s?(.*)$/))) {
        flushPara(); closeList(); out.push('<blockquote>' + inline(m[1]) + '</blockquote>');
      } else if (/^\s*([-*_])\1{2,}\s*$/.test(line)) {
        flushPara(); closeList(); out.push('<hr>');
      } else if (line.trim() === '') {
        flushPara(); closeList();
      } else {
        closeList(); para.push(line);
      }
    }
    flushPara(); closeList();
    return out.join('');
  }

  // ── API ─────────────────────────────────────────────────────────────
  let token = sessionStorage.getItem('aeebot-token') || '';
  const fromHash = new URLSearchParams(location.hash.slice(1)).get('token');
  if (fromHash) {
    token = fromHash;
    sessionStorage.setItem('aeebot-token', token);
    history.replaceState(null, '', location.pathname); // keep the token out of the address bar
  }

  async function api(path, opts = {}) {
    const res = await fetch('/api' + path, {
      ...opts,
      headers: { ...(opts.headers || {}), Authorization: 'Bearer ' + token, 'Content-Type': 'application/json' },
    });
    if (res.status === 401) { askLogin(); throw new Error(t('unauthorized')); }
    return res;
  }
  const getJSON = async (path) => (await api(path)).json();

  function askLogin() {
    const d = $('login-dialog');
    if (!d.open) d.showModal();
  }
  $('login-form').addEventListener('submit', (e) => {
    e.preventDefault();
    token = $('login-token').value.trim();
    sessionStorage.setItem('aeebot-token', token);
    $('login-dialog').close();
    boot();
  });

  // ── state / topics ──────────────────────────────────────────────────
  let sessions = [];
  let current = null; // session id or null (new topic)
  let busy = false;

  async function loadSessions() {
    sessions = (await getJSON('/sessions')).sessions
      .sort((a, b) => String(b.updated_at).localeCompare(String(a.updated_at)));
    renderTopics();
  }

  function renderTopics() {
    const q = $('search').value.trim().toLowerCase();
    const list = $('topics');
    list.replaceChildren();
    const shown = sessions.filter((s) => !q || s.title.toLowerCase().includes(q));
    if (!shown.length) list.append(el('li', 'empty-note', t('noTopics')));
    for (const s of shown) {
      const li = el('li', 'topic' + (s.id === current ? ' active' : ''));
      const open = el('button', 'topic-open', s.title);
      open.type = 'button'; open.title = s.title;
      open.addEventListener('click', () => openSession(s.id));
      const del = el('button', 'topic-del', '✕');
      del.type = 'button'; del.setAttribute('aria-label', t('deleteTopic')); del.title = t('deleteTopic');
      del.addEventListener('click', async () => {
        if (!confirm(t('confirmDelete'))) return;
        await api('/sessions/' + s.id, { method: 'DELETE' });
        if (current === s.id) newTopic();
        loadSessions();
      });
      li.append(open, del);
      list.append(li);
    }
  }

  function setTitle(text) { $('title').textContent = text || t('newChatTitle'); document.title = (text ? text + ' · ' : '') + 'Aeebot'; }

  function newTopic() {
    current = null;
    $('messages').replaceChildren();
    $('welcome').hidden = false;
    setTitle('');
    renderTopics();
    closeRail();
    $('input').focus();
  }

  async function openSession(id) {
    if (busy) return;
    current = id;
    const { messages } = await getJSON('/sessions/' + id + '/messages');
    $('messages').replaceChildren();
    $('welcome').hidden = true;
    for (const m of messages) addMessage(m.role, m.content);
    setTitle((sessions.find((s) => s.id === id) || {}).title);
    renderTopics(); closeRail(); scrollDown();
  }

  // ── thread rendering ────────────────────────────────────────────────
  function scrollDown() { const th = $('thread'); th.scrollTop = th.scrollHeight; }

  function addMessage(role, text) {
    const wrap = el('div', 'msg ' + role);
    const bubble = el('div', 'bubble');
    if (role === 'assistant') bubble.innerHTML = renderMarkdown(text); else bubble.textContent = text;
    wrap.append(bubble);
    $('messages').append(wrap);
    return wrap;
  }

  document.addEventListener('click', async (e) => {
    const btn = e.target.closest && e.target.closest('.codeblock .copy');
    if (!btn) return;
    try {
      await navigator.clipboard.writeText(btn.parentElement.querySelector('code').textContent);
      btn.textContent = t('copied'); setTimeout(() => { btn.textContent = t('copy'); }, 1500);
    } catch { toast(t('failed')); }
  });

  function toolCard(call) {
    const d = el('details', 'tool running');
    const sum = el('summary');
    const hint = (call.arguments && (call.arguments.command || call.arguments.path || call.arguments.query || call.arguments.url)) || '';
    sum.append(el('span', 'dot'), el('span', 'name', call.name), el('span', 'hint', String(hint)));
    d.append(sum, el('div', 'label', t('args')), el('pre', null, JSON.stringify(call.arguments, null, 2)));
    return d;
  }

  // ── chat (SSE over fetch) ───────────────────────────────────────────
  async function send(text) {
    if (busy || !text.trim()) return;
    busy = true; $('send').disabled = true;
    $('welcome').hidden = true;
    addMessage('user', text);
    const typing = el('div', 'typing'); typing.append(el('i'), el('i'), el('i'));
    const holder = el('div', 'msg assistant'); holder.append(typing);
    $('messages').append(holder); scrollDown();
    const cards = new Map();
    let answered = false;

    try {
      const res = await api('/chat', { method: 'POST', body: JSON.stringify({ session: current, message: text }) });
      if (!res.ok) throw new Error((await res.json().catch(() => ({}))).error || t('failed'));
      const reader = res.body.getReader();
      const dec = new TextDecoder();
      let buf = '';
      for (;;) {
        const { value, done } = await reader.read();
        if (done) break;
        buf += dec.decode(value, { stream: true }).replace(/\r\n/g, '\n');
        let idx;
        while ((idx = buf.indexOf('\n\n')) >= 0) {
          const raw = buf.slice(0, idx); buf = buf.slice(idx + 2);
          let ev = 'message', data = '';
          for (const l of raw.split('\n')) {
            if (l.startsWith('event:')) ev = l.slice(6).trim();
            else if (l.startsWith('data:')) data += l.slice(5).trim();
          }
          if (!data) continue;
          const p = JSON.parse(data);
          if (ev === 'session') { current = p.id; }
          else if (ev === 'tool_call') {
            const c = toolCard(p); cards.set(p.id, c);
            holder.insertBefore(c, typing); scrollDown();
          } else if (ev === 'tool_result') {
            const c = cards.get(p.id);
            if (c) {
              c.classList.remove('running'); c.classList.add(p.ok ? 'ok' : 'fail');
              c.append(el('div', 'label', t('result')), el('pre', null, p.result));
            }
          } else if (ev === 'message') {
            typing.remove(); answered = true;
            const b = el('div', 'bubble'); b.innerHTML = renderMarkdown(p.content); holder.append(b);
          } else if (ev === 'error') {
            typing.remove(); answered = true;
            holder.append(el('div', 'bubble error', p.message));
          }
          scrollDown();
        }
      }
    } catch (e) {
      typing.remove(); answered = true;
      holder.append(el('div', 'bubble error', e.message || t('failed')));
    } finally {
      if (!answered) typing.remove();
      busy = false; $('send').disabled = false; $('input').focus();
      try { await loadSessions(); const s = sessions.find((x) => x.id === current); if (s) setTitle(s.title); } catch { /* ignore */ }
    }
  }

  // ── composer ────────────────────────────────────────────────────────
  const input = $('input');
  const grow = () => { input.style.height = 'auto'; input.style.height = Math.min(input.scrollHeight, 200) + 'px'; };
  input.addEventListener('input', grow);
  input.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) { e.preventDefault(); $('composer').requestSubmit(); }
  });
  $('composer').addEventListener('submit', (e) => {
    e.preventDefault();
    const text = input.value; input.value = ''; grow();
    send(text);
  });

  // ── chrome: rail, theme, status ─────────────────────────────────────
  const closeRail = () => { $('app').classList.remove('rail-open'); $('scrim').hidden = true; };
  $('menu').addEventListener('click', () => { $('app').classList.add('rail-open'); $('scrim').hidden = false; });
  $('scrim').addEventListener('click', closeRail);
  $('new-topic').addEventListener('click', newTopic);
  $('search').addEventListener('input', renderTopics);

  const applyTheme = (th) => { document.documentElement.dataset.theme = th; };
  applyTheme(localStorage.getItem('aeebot-theme') ||
    (matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light'));
  $('theme').addEventListener('click', () => {
    const next = document.documentElement.dataset.theme === 'dark' ? 'light' : 'dark';
    localStorage.setItem('aeebot-theme', next); applyTheme(next);
  });

  $('open-status').addEventListener('click', async () => {
    try {
      const s = await getJSON('/status');
      const dl = $('status-body'); dl.replaceChildren();
      const row = (k, v) => { dl.append(el('dt', null, k)); const dd = el('dd'); dd.append(v); dl.append(dd); };
      row(t('version'), document.createTextNode(s.version));
      row(t('model'), document.createTextNode(s.model));
      const tools = el('div', 'tools-list');
      for (const tool of s.tools) { const sp = el('span', null, tool.name); sp.title = tool.description; tools.append(sp); }
      row(t('tools'), tools);
      $('status-dialog').showModal();
    } catch (e) { toast(e.message); }
  });

  // ── boot ────────────────────────────────────────────────────────────
  for (const n of document.querySelectorAll('[data-i18n]')) n.textContent = t(n.dataset.i18n);
  for (const n of document.querySelectorAll('[data-i18n-placeholder]')) n.placeholder = t(n.dataset.i18nPlaceholder);
  document.documentElement.lang = lang;
  const sug = $('suggestions');
  for (const k of ['s1', 's2', 's3']) {
    const b = el('button', null, t(k)); b.type = 'button';
    b.addEventListener('click', () => send(t(k)));
    sug.append(b);
  }

  async function boot() {
    if (!token) { askLogin(); return; }
    try {
      const s = await getJSON('/status');
      $('model').textContent = s.model; $('model').hidden = false;
      await loadSessions();
    } catch { /* login dialog already shown on 401 */ }
  }
  setTitle('');
  boot();
})();
