'use strict';
// Text-first explorer: sessions and windows as a keyboard-operable tree. The scoped token lives
// only in this variable (never in storage or the URL).
(function () {
  var token = null, epoch = null, nextId = 1;
  var status = document.getElementById('status'), tree = document.getElementById('tree');

  function rpc(method, params) {
    return fetch('rpc', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', 'Authorization': 'Bearer ' + token },
      body: JSON.stringify({ jsonrpc: '2.0', id: nextId++, method: method, params: params || {} })
    }).then(function (r) { return r.json(); }).then(function (j) {
      if (j.error) { throw new Error(j.error.message || 'request failed'); }
      return j.result;
    });
  }

  function focus(session, window_) {
    var p = { session: session };
    if (window_ !== undefined) { p.window = window_; }
    rpc('explorer.focus', p).then(refresh, function (e) { status.textContent = e.message; });
  }

  function button(label, current, onClick) {
    var b = document.createElement('button');
    b.type = 'button';
    b.textContent = (current ? '\u25cf ' : '') + label;
    if (current) { b.className = 'cur'; b.setAttribute('aria-current', 'true'); }
    b.addEventListener('click', onClick);
    return b;
  }

  function render(g) {
    tree.textContent = '';
    var ul = document.createElement('ul');
    g.sessions.forEach(function (s) {
      var li = document.createElement('li');
      li.appendChild(button(s.name + (s.live ? '' : ' (saved)'), s.active, function () { focus(s.name); }));
      var inner = document.createElement('ul');
      s.windows.forEach(function (w) {
        var wi = document.createElement('li');
        wi.appendChild(button(w.id + ' ' + w.title, s.active && w.focused, function () { focus(s.name, w.id); }));
        inner.appendChild(wi);
      });
      li.appendChild(inner);
      ul.appendChild(li);
    });
    tree.appendChild(ul);
    status.textContent = g.sessions.length + (g.sessions.length === 1 ? ' session' : ' sessions');
  }

  function refresh() {
    var p = epoch ? { since: epoch } : {};
    return rpc('explorer.graph', p).then(function (g) {
      epoch = g.epoch;
      if (!g.unchanged) { render(g); }
    }, function (e) { status.textContent = e.message; });
  }

  var nonce = new URLSearchParams(location.search).get('n');
  history.replaceState(null, '', location.pathname);
  fetch('session', {
    method: 'POST', headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ nonce: nonce })
  }).then(function (r) { return r.json(); }).then(function (j) {
    if (!j.token) { throw new Error(j.error || 'no token'); }
    token = j.token;
    refresh();
    setInterval(refresh, 2000);
  }).catch(function (e) { status.textContent = 'Not connected: ' + e.message + '. Reopen with :explorer.'; });
})();
