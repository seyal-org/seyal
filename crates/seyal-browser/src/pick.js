// Runs in an isolated world (page scripts cannot see or call it). Outlines the element under the
// pointer; the element the person clicks is reported through the world-only binding.
(prompt) => {
  if (window.__seyalPickCleanup) window.__seyalPickCleanup();
  const box = document.createElement('div');
  box.style.cssText = 'position:fixed;pointer-events:none;z-index:2147483647;border:2px solid #4f8cff;' +
    'background:rgba(79,140,255,.12);border-radius:3px;left:0;top:0;width:0;height:0';
  const tip = document.createElement('div');
  tip.textContent = prompt || 'Click an element to send it to the agent (Esc cancels)';
  tip.style.cssText = 'position:fixed;top:8px;left:50%;transform:translateX(-50%);z-index:2147483647;' +
    'background:#1d2230;color:#fff;font:13px system-ui,sans-serif;padding:6px 10px;border-radius:6px;pointer-events:none';
  document.documentElement.append(box, tip);
  const path = (el) => {
    const parts = [];
    for (let e = el; e && e.nodeType === 1 && parts.length < 6; e = e.parentElement) {
      if (e.id) { parts.unshift('#' + CSS.escape(e.id)); break; }
      let p = e.tagName.toLowerCase();
      const sib = e.parentElement ? [...e.parentElement.children].filter(c => c.tagName === e.tagName) : [];
      if (sib.length > 1) p += ':nth-of-type(' + (sib.indexOf(e) + 1) + ')';
      parts.unshift(p);
    }
    return parts.join(' > ');
  };
  const move = (e) => {
    if (!e.isTrusted) return;
    const r = e.target.getBoundingClientRect();
    Object.assign(box.style, { left: r.left + 'px', top: r.top + 'px', width: r.width + 'px', height: r.height + 'px' });
  };
  const block = (e) => { e.preventDefault(); e.stopPropagation(); };
  const done = () => {
    removeEventListener('mousemove', move, true);
    removeEventListener('mousedown', block, true);
    removeEventListener('mouseup', block, true);
    removeEventListener('click', click, true);
    removeEventListener('keydown', key, true);
    box.remove(); tip.remove();
    window.__seyalPickCleanup = null;
  };
  const click = (e) => {
    // A click the page made up is not the person's pick (BRW-03).
    if (!e.isTrusted) return;
    block(e);
    const el = e.target;
    window.__seyalPicked = el;
    done();
    __seyalPick(JSON.stringify({
      tag: el.tagName.toLowerCase(),
      text: (el.innerText || el.value || el.getAttribute('aria-label') || '').trim().slice(0, 500),
      selector: path(el),
    }));
  };
  const key = (e) => {
    if (e.isTrusted && e.key === 'Escape') { block(e); done(); __seyalPick(JSON.stringify({ cancelled: true })); }
  };
  addEventListener('mousemove', move, true);
  addEventListener('mousedown', block, true);
  addEventListener('mouseup', block, true);
  addEventListener('click', click, true);
  addEventListener('keydown', key, true);
  window.__seyalPickCleanup = done;
  return true;
}
