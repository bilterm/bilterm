'use strict';
(() => {
  const $ = (s, r = document) => r.querySelector(s);
  const $$ = (s, r = document) => Array.from(r.querySelectorAll(s));
  document.documentElement.classList.add('js');

  // Copy buttons. The prompt glyph is drawn by CSS, so it is never copied.
  const legacyCopy = text => {
    const box = document.createElement('textarea');
    box.value = text;
    box.className = 'sr';
    document.body.appendChild(box);
    box.select();
    let ok = false;
    try { ok = document.execCommand('copy'); } catch (e) { ok = false; }
    box.remove();
    return ok;
  };
  $$('.copy').forEach(btn => btn.addEventListener('click', async () => {
    const code = document.getElementById(btn.dataset.copy);
    let ok = false;
    try { await navigator.clipboard.writeText(code.textContent); ok = true; }
    catch (e) { ok = legacyCopy(code.textContent); }
    if (!ok) getSelection().selectAllChildren(code);
    btn.textContent = ok ? 'Copied' : 'Selected';
    btn.classList.add('done');
    clearTimeout(btn.timer);
    btn.timer = setTimeout(() => { btn.textContent = 'Copy'; btn.classList.remove('done'); }, 1600);
  }));

  // Install tabs
  const tabs = $$('[role=tab]');
  const select = tab => tabs.forEach(t => {
    const on = t === tab;
    t.setAttribute('aria-selected', on);
    t.tabIndex = on ? 0 : -1;
    document.getElementById(t.getAttribute('aria-controls')).hidden = !on;
  });
  tabs.forEach((tab, i) => {
    tab.addEventListener('click', () => select(tab));
    tab.addEventListener('keydown', e => {
      const step = { ArrowRight: 1, ArrowLeft: -1 }[e.key];
      if (!step) return;
      e.preventDefault();
      const next = tabs[(i + step + tabs.length) % tabs.length];
      select(next);
      next.focus();
    });
  });
  // Start on the visitor's platform; nothing leaves the page.
  const ua = navigator.userAgent;
  const guess = /Windows/.test(ua) ? 'win' : /Linux (aarch64|arm64)/.test(ua) && !/Android/.test(ua) ? 'arm' : 'linux';
  select(document.getElementById('tab-' + guess));

  // Live filters
  const state = {};
  const filter = group => {
    const { cat = 'all', q = '' } = state[group] || {};
    const items = $$(`[data-item="${group}"]`);
    const words = q.toLowerCase().split(/\s+/).filter(Boolean);
    let shown = 0;
    items.forEach(el => {
      const text = el.textContent.toLowerCase();
      const hit = (cat === 'all' || el.dataset.cat === cat) && words.every(w => text.includes(w));
      el.hidden = !hit;
      if (hit) shown++;
    });
    const count = $(`[data-count="${group}"]`);
    if (count) count.textContent = shown === items.length ? `${items.length} ${group}` : `${shown} of ${items.length} ${group}`;
    const empty = $(`[data-empty="${group}"]`);
    if (empty) empty.hidden = shown !== 0;
  };
  $$('.pill').forEach(p => p.addEventListener('click', () => {
    const g = p.dataset.group;
    (state[g] = state[g] || {}).cat = p.dataset.cat;
    $$(`.pill[data-group="${g}"]`).forEach(o => o.setAttribute('aria-pressed', o === p));
    filter(g);
  }));
  $$('[data-search]').forEach(input => input.addEventListener('input', () => {
    const g = input.dataset.search;
    (state[g] = state[g] || {}).q = input.value;
    filter(g);
  }));

  // Theme preview
  $$('.swatch').forEach(s => s.addEventListener('click', () => {
    $$('.swatch').forEach(o => o.setAttribute('aria-pressed', o === s));
    const img = $('#theme-img');
    img.src = s.dataset.themeShot;
    img.alt = `Bilterm with the ${s.dataset.themeName} theme`;
    $('#theme-cmd').textContent = s.dataset.themeCmd;
  }));

  // Screenshot lightbox
  const box = $('#lightbox');
  let at = 0;
  const visible = () => $$('.tile:not([hidden]) .zoom');
  const show = i => {
    const list = visible();
    at = (i + list.length) % list.length;
    const b = list[at];
    $('#lb-img').src = b.dataset.full;
    $('#lb-img').alt = b.dataset.cap;
    $('#lb-title').textContent = b.dataset.title;
    $('#lb-cap').textContent = b.dataset.cap;
  };
  $$('.zoom').forEach(b => b.addEventListener('click', () => {
    show(visible().indexOf(b));
    box.showModal();
  }));
  $('#lb-close').addEventListener('click', () => box.close());
  $('#lb-prev').addEventListener('click', () => show(at - 1));
  $('#lb-next').addEventListener('click', () => show(at + 1));
  box.addEventListener('click', e => { if (e.target === box) box.close(); });
  box.addEventListener('keydown', e => {
    if (e.key === 'ArrowLeft') show(at - 1);
    if (e.key === 'ArrowRight') show(at + 1);
  });
})();
