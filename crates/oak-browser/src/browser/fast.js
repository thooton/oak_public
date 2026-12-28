// Fast browsing's page helper (Oak's own). Installed once per document as
// window.__oakFast; every function the act commands use lives here.
//   list()                 the page as lines: [id] kind "label" ... for controls, "text" for text
//   at(id)                 a control's centre in viewport pixels, scrolled into view first
//   find(text, near)       the control a quoted target names: its id, or why there is none
//   seek(text)             scroll to text on the page and highlight it: the passage around it
//   mark(id, note)         highlight a control with a note; unmark() clears highlights
//   settle(quiet, cap, busyCap)  resolves once the page has been still for `quiet` ms
//                          with no fetch/XHR in flight (at most cap, or busyCap while busy)
// Ids live on the elements (a JS property, never an attribute, so the page's DOM is
// untouched) and in a registry. An element that is re-rendered gets its predecessor's
// id back, matched by what it is, what it says and which row it sits in.
(() => {
  if (window.__oakFast && window.__oakFast.v === 1) return;
  const O = { v: 1, next: 1, byKey: new Map(), byId: new Map(), net: 0, still: performance.now() };
  window.__oakFast = O;

  // ---------------------------------------------------------------- activity
  try {
    const origFetch = window.fetch;
    if (origFetch) {
      window.fetch = function (...a) {
        O.net++;
        return origFetch.apply(this, a).finally(() => { O.net = Math.max(0, O.net - 1); });
      };
    }
    const origSend = XMLHttpRequest.prototype.send;
    XMLHttpRequest.prototype.send = function (...a) {
      O.net++;
      this.addEventListener('loadend', () => { O.net = Math.max(0, O.net - 1); }, { once: true });
      return origSend.apply(this, a);
    };
  } catch (e) { /* a page that locks these down: no network count */ }
  const ui = n => {
    const e = n && (n.nodeType === 1 ? n : n.parentElement);
    return !!(e && e.closest && e.closest('[data-oak-fast-ui]'));
  };
  const onlyUi = m => ui(m.target) || (m.type === 'childList' &&
    m.addedNodes.length + m.removedNodes.length > 0 && [...m.addedNodes, ...m.removedNodes].every(ui));
  try {
    new MutationObserver(ms => { if (ms.some(m => !onlyUi(m))) O.still = performance.now(); })
      .observe(document, { subtree: true, childList: true, attributes: true, characterData: true });
  } catch (e) {}
  O.settle = (quiet, cap, busyCap) => new Promise(done => {
    const t0 = performance.now();
    const check = () => {
      const now = performance.now(), busy = O.net > 0;
      if ((!busy && now - O.still >= quiet) || now - t0 >= (busy ? busyCap : cap)) return done(Math.round(now - t0));
      setTimeout(check, 10);
    };
    setTimeout(check, 10);
  });

  // ------------------------------------------------------------------ basics
  const squash = s => (typeof s === 'string' ? s : '').replace(/\s+/g, ' ').trim();
  const cut = (s, n) => squash(s).slice(0, n);
  const low = s => squash(s).toLowerCase();
  const styleOf = el => el.ownerDocument.defaultView.getComputedStyle(el);
  const shown = el => {
    const r = el.getBoundingClientRect();
    if (r.width < 1 || r.height < 1) return null;
    const s = styleOf(el);
    if (s.visibility === 'hidden' || s.display === 'none' || parseFloat(s.opacity) === 0) return null;
    return r;
  };
  // Where a frame's content starts in the top viewport.
  const frameOffset = doc => {
    let x = 0, y = 0, w = doc.defaultView;
    while (w && w !== window && w.frameElement) {
      const f = w.frameElement, r = f.getBoundingClientRect();
      x += r.left + f.clientLeft; y += r.top + f.clientTop;
      w = f.ownerDocument.defaultView;
    }
    return [x, y];
  };
  const boxOf = el => {
    const r = el.getBoundingClientRect(), [dx, dy] = frameOffset(el.ownerDocument);
    return { left: r.left + dx, top: r.top + dy, width: r.width, height: r.height, right: r.right + dx, bottom: r.bottom + dy };
  };

  // --------------------------------------------------------------------- ids
  const ROWS = 'tr,li,[role=row],[role=listitem],article,.card';
  const identity = el => {
    const said = cut(el.getAttribute('aria-label') || el.getAttribute('placeholder') || el.getAttribute('name') ||
                     el.id || el.innerText || el.textContent, 40);
    const row = el.closest(ROWS);
    const where = row && row !== el ? cut(row.innerText, 80) : '';
    return [el.tagName, el.getAttribute('role') || '', el.type || '', said, where].join('|');
  };
  let occurrences = new Map();
  const idFor = el => {
    const mine = el.__oakId;
    if (mine && O.byId.get(mine)?.deref() === el) return mine;
    const base = identity(el), n = (occurrences.get(base) || 0) + 1;
    occurrences.set(base, n);
    const key = base + '#' + n;
    let id = O.byKey.get(key);
    const holder = id && O.byId.get(id)?.deref();
    if (!id || (holder && holder !== el && holder.isConnected)) {
      id = String(O.next++);
      O.byKey.set(key, id);
    }
    el.__oakId = id;
    O.byId.set(id, new WeakRef(el));
    return id;
  };
  O.el = id => {
    const el = O.byId.get(String(id))?.deref();
    return el && el.isConnected ? el : null;
  };

  // ----------------------------------------------------------------- listing
  const CONTROL_TAGS = new Set(['A', 'BUTTON', 'INPUT', 'SELECT', 'TEXTAREA', 'SUMMARY', 'LABEL']);
  const CONTROL_ROLES = /^(button|link|checkbox|radio|tab|menuitem|menuitemcheckbox|menuitemradio|option|switch|combobox|textbox|searchbox|treeitem|slider|spinbutton|listitem|gridcell)$/;
  const SKIP = new Set(['SCRIPT', 'STYLE', 'NOSCRIPT', 'META', 'LINK', 'HEAD', 'TEMPLATE', 'OPTION']);
  const SHAPES = new Set(['rect', 'circle', 'ellipse', 'polygon', 'polyline', 'path', 'line', 'text']);
  const isControl = el => {
    if (el.tagName === 'LABEL') return !(el.htmlFor || el.querySelector('input,select,textarea'));
    if (CONTROL_TAGS.has(el.tagName)) return true;
    const role = el.getAttribute('role');
    if (role && CONTROL_ROLES.test(role)) return true;
    if (el.isContentEditable && !(el.parentElement && el.parentElement.isContentEditable)) return true;
    if (el.onclick || el.hasAttribute('onclick') || el.onmousedown) return true;
    if (el.tabIndex >= 0 && el.tagName !== 'DIV' && el.tagName !== 'BODY' && el.tagName !== 'HTML') return true;
    const s = styleOf(el);
    if (s.cursor === 'pointer' && !(el.parentElement && styleOf(el.parentElement).cursor === 'pointer')) return true;
    return [...el.classList].some(c => /^(btn|button|clickable)\b|[-_](btn|button)$/i.test(c));
  };
  const ownText = el => {
    let t = '';
    for (const n of el.childNodes) if (n.nodeType === 3) t += n.textContent + ' ';
    return cut(t, 300);
  };
  const byIds = (el, attr) => cut((el.getAttribute(attr) || '').split(/\s+/)
    .map(i => el.ownerDocument.getElementById(i)?.innerText || '').join(' '), 80);
  // A <label>'s own words, without the fields (and options) inside it.
  const labelText = l => {
    const copy = l.cloneNode(true);
    copy.querySelectorAll('input,select,textarea,option').forEach(n => n.remove());
    return cut(copy.textContent, 80);
  };
  const labelFor = el => {
    const direct = cut(el.getAttribute('aria-label') || byIds(el, 'aria-labelledby'), 80) ||
                   (el.labels && el.labels[0] ? labelText(el.labels[0]) : '');
    if (direct) return direct;
    const wrap = el.closest('label');
    if (wrap) {
      const t = labelText(wrap);
      if (t) return t;
    }
    const hint = cut(el.placeholder || el.getAttribute('title'), 80);
    if (hint) return hint;
    for (let p = el.parentElement, d = 0; p && d < 3 && p !== el.ownerDocument.body; p = p.parentElement, d++) {
      if (p.querySelectorAll('input:not([type=hidden]),select,textarea').length > 1) break;
      const l = p.querySelector('label,legend,h1,h2,h3,h4,h5,h6');
      if (l && !l.contains(el)) { const t = cut(l.innerText, 80); if (t) return t; }
    }
    return cut(el.name || el.id, 60);
  };
  const SECRET = /password|passcode|cc-|card.?num|credit.?card|cvc|cvv|security.?code|one.time|\botp\b/i;
  const secret = el => el.type === 'password' ||
    SECRET.test([el.autocomplete, el.name, el.id, el.getAttribute('aria-label'), el.placeholder].join(' '));
  const describe = el => {
    const tag = el.tagName.toLowerCase(), id = idFor(el), bits = [];
    let kind = el.getAttribute('role') || tag;
    if (tag === 'input') {
      const type = (el.type || 'text').toLowerCase();
      kind = type === 'text' ? 'input' : type;
      if (type === 'checkbox' || type === 'radio') {
        bits.push(JSON.stringify(labelFor(el) || cut(el.value, 40)));
        if (el.checked) bits.push('checked');
      } else {
        const l = labelFor(el);
        if (l) bits.push(JSON.stringify(l));
        bits.push('value=' + JSON.stringify(secret(el) ? (el.value ? '[hidden]' : '') : (el.value || '').slice(0, 200)));
        if (el.readOnly) bits.push('readonly');
        if (el.getAttribute('aria-autocomplete') || el.getAttribute('list')) bits.push('autocomplete');
        if (type === 'range' || type === 'number') bits.push(`min=${el.min} max=${el.max}`);
      }
    } else if (tag === 'textarea') {
      const l = labelFor(el);
      if (l) bits.push(JSON.stringify(l));
      bits.push('value=' + JSON.stringify((el.value || '').slice(0, 600)));
    } else if (tag === 'select') {
      const l = labelFor(el);
      if (l) bits.push(JSON.stringify(l));
      bits.push('options=' + JSON.stringify([...el.options].slice(0, 40).map(o => cut(o.text, 30))));
      bits.push('selected=' + JSON.stringify(cut(el.options[el.selectedIndex]?.text, 40)));
    } else {
      const t = cut(el.getAttribute('aria-label') || el.innerText || el.title || el.value || el.getAttribute('alt'), 120);
      if (t) bits.push(JSON.stringify(t));
      else if (typeof el.className === 'string' && el.className.trim()) bits.push('class=' + cut(el.className, 60));
      else if (el.id) bits.push('id=' + cut(el.id, 40));
      const exp = el.getAttribute('aria-expanded');
      if (exp) bits.push('expanded=' + exp);
      if (el.getAttribute('aria-selected') === 'true' || el.getAttribute('aria-checked') === 'true') bits.push('selected');
    }
    if (el.disabled || el.getAttribute('aria-disabled') === 'true') bits.push('disabled');
    if (el.ownerDocument.activeElement === el) bits.push('focused');
    return `[${id}] ${kind} ${bits.join(' ')}`.trim();
  };
  // Table and grid columns: a cell's line says which column it is in.
  const columnsOf = el => {
    let cells = [];
    if (el.tagName === 'TABLE' && el.rows && el.rows.length) cells = [...el.rows[0].cells];
    else {
      const d = styleOf(el).display;
      if (d !== 'grid' && d !== 'inline-grid' || !el.children.length) return null;
      const top = el.children[0].getBoundingClientRect().top;
      cells = [...el.children].filter(k => Math.abs(k.getBoundingClientRect().top - top) < 2);
    }
    const cols = cells.map(c => { const r = c.getBoundingClientRect(); return { x0: r.left, x1: r.right, name: cut(c.innerText, 30), cell: c }; })
      .filter(c => c.x1 > c.x0);
    return cols.filter(c => c.name).length >= 2 ? cols : null;
  };
  const columnNote = (cols, r, el) => {
    if (!cols || !r) return '';
    if (cols.filter(c => r.left < c.x1 - 1 && r.right > c.x0 + 1).length > 1) return '';
    const mid = r.left + r.width / 2, c = cols.find(c => mid >= c.x0 && mid <= c.x1);
    return c && c.name && c.cell !== el && !c.cell.contains(el) ? ` (col: ${c.name})` : '';
  };

  O.list = () => {
    occurrences = new Map();
    const lines = [], controlAt = new Map();
    let canvas = false, beyond = 0;
    const vh = innerHeight;
    const far = r => r.top > vh * 1.8 || r.bottom < -vh * 0.8;
    let cols = null;
    const walk = (el, depth, said) => {
      if (!el || SKIP.has(el.tagName) || el.hasAttribute?.('data-oak-fast-ui')) return;
      const pad = '  '.repeat(depth);
      if (el.namespaceURI === 'http://www.w3.org/2000/svg') {
        const tag = el.tagName.toLowerCase(), r = SHAPES.has(tag) && shown(el);
        if (r) {
          const b = boxOf(el), fill = el.getAttribute('fill') || styleOf(el).fill;
          const bits = [`[${idFor(el)}] svg-${tag}`];
          if (tag === 'text') bits.push(JSON.stringify(cut(el.textContent, 20)));
          if (fill && fill !== 'none') bits.push('fill=' + fill);
          if (el.getAttribute('class')) bits.push('class=' + cut(el.getAttribute('class'), 30));
          bits.push(`at=(${Math.round(b.left + b.width / 2)},${Math.round(b.top + b.height / 2)}) size=${Math.round(b.width)}x${Math.round(b.height)}`);
          lines.push(pad + bits.join(' '));
        }
        for (const c of el.children) walk(c, depth, said);
        return;
      }
      const r = shown(el);
      if (!r && styleOf(el).display === 'none') return;
      if (el.tagName === 'CANVAS' && r) {
        canvas = true;
        lines.push(pad + `[${idFor(el)}] canvas ${Math.round(r.width)}x${Math.round(r.height)} (screenshot shows it)`);
        return;
      }
      if (el.tagName === 'IFRAME') {
        let doc = null;
        try { doc = el.contentDocument; } catch (e) {}
        if (r && doc && doc.body) {
          const b = boxOf(el);
          lines.push(pad + `=== frame ${cut(el.src || el.name || '', 80)} at (${Math.round(b.left)},${Math.round(b.top)}) ===`);
          walk(doc.body, depth + 1, false);
        } else if (r) {
          lines.push(pad + `[${idFor(el)}] iframe ${cut(el.title || el.src, 80)} (another site's frame: not listed; clickxy or screenshot)`);
        }
        return;
      }
      if (r && (el.getAttribute('role') === 'dialog' || el.getAttribute('aria-modal') === 'true' || el.tagName === 'DIALOG' ||
                (styleOf(el).position === 'fixed' && r.width * r.height > 0.5 * innerWidth * vh && el.children.length))) {
        lines.push(pad + '=== dialog / overlay (on top of the page) ===');
      }
      let depthIn = depth, saidIn = said;
      const outer = cols, mine = r ? columnsOf(el) : null;
      const b = r ? boxOf(el) : null;
      if (r && isControl(el)) {
        if (far(b) && (el.tagName === 'A' || !/^(INPUT|SELECT|TEXTAREA|BUTTON)$/.test(el.tagName))) {
          beyond++;
        } else {
          let line = describe(el) + columnNote(cols, r, el);
          if (/ "/.test(line) && (el.innerText || '').length <= 120) saidIn = true;
          if (b.bottom < 0 || b.top > vh) line += ' offscreen';
          controlAt.set(lines.length, el);
          lines.push(pad + line);
          depthIn = depth + 1;
          if (/^(INPUT|SELECT|TEXTAREA|BUTTON|A)$/.test(el.tagName) || el.getAttribute('role') === 'button') return;
        }
      } else if (r && !said) {
        const t = ownText(el);
        if (t && far(b)) beyond++;
        else if (t) lines.push(pad + JSON.stringify(t) + columnNote(cols, r, el));
      }
      if (mine) cols = mine;
      for (const c of el.children) walk(c, depthIn, saidIn);
      if (el.shadowRoot) for (const c of el.shadowRoot.children) walk(c, depthIn, saidIn);
      cols = outer;
    };
    walk(document.body || document.documentElement, 0, false);
    // Identical controls (each row's "Edit"): say whose each is.
    const sameness = l => l.replace(/^\s*\[\d+\]\s*/, '').replace(/ \(col: [^)]*\)$/, '');
    const count = new Map();
    for (const i of controlAt.keys()) { const k = sameness(lines[i]); count.set(k, (count.get(k) || 0) + 1); }
    for (const [i, el] of controlAt) {
      if (count.get(sameness(lines[i])) < 2) continue;
      let c = el.closest(ROWS);
      if (!c) for (c = el.parentElement; c && squash(c.innerText).length < 12; c = c.parentElement);
      if (c && c !== el.ownerDocument.body) lines[i] += ` (in: ${JSON.stringify(cut(c.innerText, 50))})`;
    }
    // Repeats in a row, and long runs of plain links (menus, footers).
    const out = [], isLink = l => /^\s*\[\d+\] (a|link) "/.test(l);
    const kept = lines.filter((l, i) => l !== lines[i - 1]);
    for (let i = 0; i < kept.length;) {
      let j = i;
      while (j < kept.length && isLink(kept[j])) j++;
      if (j - i > 14) {
        out.push(...kept.slice(i, i + 8));
        out.push(kept[i].match(/^\s*/)[0] + `(… ${j - i - 8} more links here: click "link text" or find reaches them)`);
        i = j;
      } else if (j > i) { out.push(...kept.slice(i, j)); i = j; }
      else { out.push(kept[i]); i++; }
    }
    const gates = [];
    if (document.querySelector('input[type=password]')) gates.push('a password field');
    if (document.querySelector('input[autocomplete="one-time-code"],input[name*="otp" i]')) gates.push('a one-time code field');
    if (document.querySelector('input[autocomplete^="cc-"],input[name*="cardnumber" i]')) gates.push('payment card fields');
    let text = out.join('\n');
    if (gates.length) text = `!! This page has ${gates.join(', ')}.\n` + text;
    if (text.length > 14000) text = text.slice(0, 14000) + '\n(… listing cut at 14000 characters: scroll, or find "text")';
    if (beyond) text += `\n(${beyond} more items further up or down the page: scroll, or find "text")`;
    const se = document.scrollingElement || document.documentElement;
    const head = `URL: ${location.href}\nTitle: ${document.title}\n` +
      (se.scrollHeight > vh * 1.2 ? `Scroll: ${Math.round(scrollY)}/${Math.max(0, se.scrollHeight - vh)} px\n` : '');
    return { text: head + text, canvas };
  };

  // ----------------------------------------------------------------- targets
  // A control's centre in the top viewport, brought into view (and out from under
  // sticky headers and footers) first.
  O.at = id => {
    const el = O.el(id);
    if (!el) return { error: `element ${id} is no longer on the page (look again)` };
    let r = el.getBoundingClientRect();
    const win = el.ownerDocument.defaultView;
    if (r.width <= 0 || r.height <= 0 || r.top < 72 || r.bottom > win.innerHeight - 72 || r.left < 0 || r.right > win.innerWidth) {
      el.scrollIntoView({ block: 'center', inline: 'nearest', behavior: 'instant' });
      r = el.getBoundingClientRect();
    }
    const cx = Math.max(0, Math.min(win.innerWidth - 1, r.left + r.width / 2));
    const cy = Math.max(0, Math.min(win.innerHeight - 1, r.top + r.height / 2));
    const hit = el.ownerDocument.elementFromPoint(cx, cy);
    if (hit && hit !== el && !el.contains(hit) && !hit.contains(el)) {
      for (let p = hit; p && p !== el.ownerDocument.body; p = p.parentElement) {
        const pos = styleOf(p).position;
        if ((pos === 'fixed' || pos === 'sticky') && !p.contains(el)) {
          const br = p.getBoundingClientRect();
          win.scrollBy(0, br.top < win.innerHeight / 2 ? -(br.bottom - r.top + 28) : r.bottom - br.top + 28);
          r = el.getBoundingClientRect();
          break;
        }
      }
    }
    if (r.width < 1 || r.height < 1) return { error: `element ${id} is not visible (look again)` };
    const b = boxOf(el);
    return { x: b.left + b.width / 2, y: b.top + b.height / 2, desc: describe(el).replace(/^\[\d+\] /, ''), tag: el.tagName,
             type: (el.type || '').toLowerCase(), editable: el.isContentEditable || /^(INPUT|TEXTAREA)$/.test(el.tagName),
             select: el.tagName === 'SELECT' };
  };

  const labelsOf = el => {
    if (/^(INPUT|TEXTAREA|SELECT)$/.test(el.tagName)) {
      return [el.getAttribute('aria-label'), el.labels && el.labels[0] && labelText(el.labels[0]), el.placeholder, el.name, el.id,
              /^(submit|button|reset)$/i.test(el.type) ? el.value : '', labelFor(el)].map(low).filter(Boolean);
    }
    return [el.getAttribute('aria-label'), el.innerText, el.getAttribute('title'), el.getAttribute('alt'),
            typeof el.value === 'string' ? el.value : ''].map(low).filter(Boolean);
  };
  const looksClickable = el => /^(A|BUTTON|INPUT|SELECT|TEXTAREA|SUMMARY|OPTION)$/.test(el.tagName) ||
    el.hasAttribute('role') || !!el.onclick || styleOf(el).cursor === 'pointer';
  const topLayer = () => {
    const open = [...document.querySelectorAll('[role=dialog],[aria-modal=true],dialog[open]')].filter(shown);
    if (open.length) return open[open.length - 1];
    const covers = [...document.querySelectorAll('body *')].filter(e => {
      if (styleOf(e).position !== 'fixed' || !e.children.length) return false;
      const r = shown(e);
      return r && r.width * r.height > 0.4 * innerWidth * innerHeight;
    });
    return covers.length ? covers[covers.length - 1] : document.body;
  };
  // The control quoted text names: exact label 3, prefix 2, containing 1; controls
  // +1.5; long texts lose a little. With `near`, the one closest to that text
  // (in the same row first); refused when that text's rows hold none.
  O.find = (text, near) => {
    const q = low(text), n = low(near);
    if (!q) return { error: 'empty target' };
    const scope = topLayer(), found = [];
    for (const el of scope.querySelectorAll('*')) {
      const r = shown(el);
      if (!r) continue;
      let score = 0;
      for (const l of labelsOf(el)) {
        if (l === q) score = Math.max(score, 3);
        else if (l.startsWith(q)) score = Math.max(score, 2);
        else if (q.length > 2 && l.includes(q)) score = Math.max(score, 1);
      }
      if (!score) continue;
      if (looksClickable(el)) score += 1.5;
      score -= Math.min(1, low(el.innerText).length / 400);
      found.push({ el, r, score });
    }
    if (!found.length) return { error: 'none' };
    let best = found.filter(c => !found.some(o => o !== c && c.el.contains(o.el) && o.score >= c.score - 1.5));
    if (!best.length) best = found;
    if (n) {
      const anchors = [...document.body.querySelectorAll('*')]
        .filter(e => shown(e) && low(e.innerText).includes(n) && ![...e.children].some(k => low(k.innerText).includes(n)));
      if (!anchors.length) return { error: 'near' };
      const rows = anchors.map(a => a.closest(ROWS)).filter(Boolean);
      if (rows.length === anchors.length && !best.some(c => rows.some(r => r.contains(c.el)))) return { error: 'row' };
      const cost = c => {
        let d = Infinity;
        for (const a of anchors) {
          const ra = a.getBoundingClientRect(), row = a.closest(ROWS) || a.parentElement;
          let dist = Math.hypot(c.r.left + c.r.width / 2 - (ra.left + ra.width / 2), c.r.top + c.r.height / 2 - (ra.top + ra.height / 2));
          if (row && row.contains(c.el)) dist -= 5000;
          d = Math.min(d, dist);
        }
        return d - c.score * 50;
      };
      best.sort((a, b) => cost(a) - cost(b));
      return { id: idFor(best[0].el), count: best.length };
    }
    best.sort((a, b) => b.score - a.score);
    const tie = best.length > 1 && best[1].score >= best[0].score - 0.01;
    return { id: idFor(best[0].el), count: best.length, ambiguous: tie };
  };

  // -------------------------------------------------------------- highlights
  const ring = (rect, note) => {
    const d = document.createElement('div');
    d.setAttribute('data-oak-fast-ui', '');
    Object.assign(d.style, { position: 'fixed', zIndex: 2147483646, pointerEvents: 'none', boxSizing: 'border-box',
      border: '3px solid #2f9e44', borderRadius: '6px', background: 'rgba(47,158,68,.10)' });
    if (note) {
      const l = document.createElement('div');
      l.textContent = note;
      Object.assign(l.style, { position: 'absolute', left: '-3px', bottom: '100%', marginBottom: '4px', background: '#2f9e44',
        color: '#fff', font: '600 13px system-ui, sans-serif', padding: '3px 8px', borderRadius: '5px', whiteSpace: 'nowrap' });
      d.appendChild(l);
    }
    document.documentElement.appendChild(d);
    const place = () => {
      if (!d.isConnected) return;
      const r = rect();
      if (!r) { d.remove(); return; }
      Object.assign(d.style, { left: r.left - 4 + 'px', top: r.top - 4 + 'px', width: r.width + 8 + 'px', height: r.height + 8 + 'px' });
      requestAnimationFrame(place);
    };
    place();
    setTimeout(() => d.remove(), 12000);
  };
  O.unmark = () => document.querySelectorAll('[data-oak-fast-ui]').forEach(n => n.remove());
  O.mark = (id, note) => {
    const el = O.el(id);
    if (!el) return { error: `element ${id} is no longer on the page (look again)` };
    el.scrollIntoView({ block: 'center', behavior: 'instant' });
    ring(() => (el.isConnected ? boxOf(el) : null), note);
    const b = boxOf(el);
    return { x: b.left + b.width / 2, y: b.top + b.height / 2 };
  };
  O.seek = text => {
    const q = low(text);
    if (!q) return null;
    const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    for (let t; (t = walker.nextNode());) {
      const at = t.textContent.toLowerCase().indexOf(q), p = t.parentElement;
      if (at < 0 || !p || !shown(p)) continue;
      p.scrollIntoView({ block: 'center', behavior: 'instant' });
      const range = document.createRange();
      range.setStart(t, at);
      range.setEnd(t, Math.min(t.textContent.length, at + q.length));
      ring(() => (range.startContainer.isConnected ? range.getBoundingClientRect() : null), '');
      const whole = squash((p.closest('p,li,td,tr,section,div') || p).innerText || t.textContent);
      const k = whole.toLowerCase().indexOf(q);
      const r = range.getBoundingClientRect();
      return { passage: whole.slice(Math.max(0, k - 200), k + 300), x: r.left + r.width / 2, y: r.top + r.height / 2 };
    }
    return null;
  };

  // ------------------------------------------------------------------ fields
  const fire = el => {
    el.dispatchEvent(new Event('input', { bubbles: true }));
    el.dispatchEvent(new Event('change', { bubbles: true }));
  };
  // Date and time inputs take ISO values; set them as a script would.
  O.setValue = (id, value) => {
    const el = O.el(id);
    if (!el) return { error: `element ${id} is no longer on the page (look again)` };
    const proto = el.tagName === 'TEXTAREA' ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
    Object.getOwnPropertyDescriptor(proto, 'value').set.call(el, value);
    fire(el);
    return { value: el.value };
  };
  O.choose = (id, label) => {
    const el = O.el(id);
    if (!el) return { error: `element ${id} is no longer on the page (look again)` };
    if (el.tagName !== 'SELECT') return { error: `element ${id} is not a drop-down (<select>): click it, look, then click the option` };
    const q = low(label), opts = [...el.options];
    const o = opts.find(o => low(o.text) === q) || opts.find(o => low(o.value) === q) ||
              opts.find(o => low(o.text).startsWith(q)) || opts.find(o => q.length > 1 && low(o.text).includes(q));
    if (!o) return { error: `no option ${JSON.stringify(label)}; the options are ${JSON.stringify(opts.slice(0, 40).map(o => cut(o.text, 30)))}` };
    el.value = o.value;
    o.selected = true;
    fire(el);
    return { chosen: cut(o.text, 60) };
  };
  O.caretToEnd = id => {
    const el = O.el(id);
    if (!el) return false;
    if (typeof el.setSelectionRange === 'function' && typeof el.value === 'string') {
      try { el.setSelectionRange(el.value.length, el.value.length); return true; } catch (e) {}
    }
    if (el.isContentEditable) {
      const s = el.ownerDocument.getSelection(), r = el.ownerDocument.createRange();
      r.selectNodeContents(el); r.collapse(false); s.removeAllRanges(); s.addRange(r);
    }
    return true;
  };
  O.fileInput = id => {
    const el = O.el(id);
    if (!el) return null;
    if (el.tagName === 'INPUT' && el.type === 'file') return el;
    return el.querySelector('input[type=file]') ||
      (el.closest('label,form,section,li,tr,div') || el.ownerDocument).querySelector('input[type=file]');
  };
})();
