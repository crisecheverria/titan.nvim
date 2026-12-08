// A frame reloaded since it was found is another document, found again by its own message.
if (token && globalThis.titanFrame !== token) return { stale: true };
// A hidden frame, as most trackers are, has nothing to show.
if (token && (innerWidth < 2 || innerHeight < 2)) return { ok: true, text: '' };
const place = location.origin === 'null' ? location.href.slice(0, 60) : location.origin + location.pathname;
for (const old of document.querySelectorAll('[data-titan-ref]')) old.removeAttribute('data-titan-ref');
let next = 1;
const lines = [];
let line = '';
const flush = () => { const t = line.replace(/\s+/g, ' ').trim(); if (t) lines.push(t); line = ''; };
// An iframe's document isn't its children: the frame is read on its own (PageReader).
const skip = new Set(['SCRIPT', 'STYLE', 'NOSCRIPT', 'TEMPLATE', 'SVG', 'HEAD', 'META', 'LINK', 'IFRAME']);
const block = /^(block|flex|grid|list-item|table|table-row|flow-root)/;
const interactive = el => {
  const tag = el.tagName;
  if (tag === 'A' && el.hasAttribute('href')) return true;
  if (['BUTTON', 'INPUT', 'TEXTAREA', 'SELECT', 'SUMMARY'].includes(tag)) return true;
  if (el.isContentEditable && !el.parentElement?.isContentEditable) return true;
  const role = el.getAttribute('role');
  if (['button', 'link', 'checkbox', 'radio', 'tab', 'menuitem', 'option', 'switch', 'combobox', 'textbox'].includes(role)) return true;
  return el.hasAttribute('onclick') || (el.tabIndex >= 0 && el.hasAttribute('tabindex'));
};
const name = el => {
  const label = el.getAttribute('aria-label') || (el.labels && el.labels[0] && el.labels[0].innerText)
    || el.innerText || el.getAttribute('placeholder') || el.getAttribute('title') || el.getAttribute('alt')
    || el.getAttribute('name') || el.querySelector?.('img[alt]')?.getAttribute('alt') || '';
  return label.replace(/\s+/g, ' ').trim().slice(0, 80);
};
const describe = el => {
  const tag = el.tagName;
  const role = el.getAttribute('role');
  let kind = role || { A: 'link', BUTTON: 'button', TEXTAREA: 'textbox', SELECT: 'select', SUMMARY: 'summary' }[tag] || tag.toLowerCase();
  let extra = '';
  if (tag === 'INPUT') {
    const type = (el.type || 'text').toLowerCase();
    kind = ['checkbox', 'radio'].includes(type) ? type : ['submit', 'button', 'reset'].includes(type) ? 'button' : 'textbox' + (type !== 'text' ? ' (' + type + ')' : '');
    if (['checkbox', 'radio'].includes(type)) extra += el.checked ? ' checked' : '';
    else if (el.value && type !== 'password') extra += ' value="' + el.value.slice(0, 80) + '"';
  } else if (tag === 'TEXTAREA' && el.value) {
    extra += ' value="' + el.value.slice(0, 80).replace(/\n/g, ' ') + '"';
  } else if (tag === 'SELECT') {
    extra += ' selected="' + (el.selectedOptions[0]?.text || '') + '" options: ' + [...el.options].map(o => o.text.trim()).slice(0, 20).join(' | ');
  } else if (el.isContentEditable) {
    kind = 'editable';
  }
  if (tag === 'A') {
    const href = el.getAttribute('href');
    if (href && !href.startsWith('javascript:')) extra += ' -> ' + href.slice(0, 120);
  }
  if (el.disabled) extra += ' disabled';
  const label = (tag === 'INPUT' && ['submit', 'button'].includes(el.type)) ? el.value : name(el);
  return kind + (label ? ' "' + label + '"' : '') + extra;
};
const visible = el => {
  const style = getComputedStyle(el);
  if (style.display === 'none' || style.visibility === 'hidden' || el.getAttribute('aria-hidden') === 'true') return false;
  return !(el.offsetWidth === 0 && el.offsetHeight === 0 && style.position !== 'fixed' && !el.getClientRects().length);
};
let length = 0;
const walk = node => {
  if (length > limit) return;
  if (node.nodeType === Node.TEXT_NODE) { line += node.textContent; return; }
  if (node.nodeType !== Node.ELEMENT_NODE) return;
  const el = node;
  if (skip.has(el.tagName.toUpperCase()) || !visible(el)) return;
  if (interactive(el)) {
    const ref = prefix + 'e' + next++;
    el.setAttribute('data-titan-ref', ref);
    line += ' [' + ref + '] ' + describe(el) + ' ';
    if (['INPUT', 'TEXTAREA', 'SELECT', 'BUTTON'].includes(el.tagName) || el.tagName === 'A') return;
  }
  const isBlock = block.test(getComputedStyle(el).display) || el.tagName === 'BR';
  const heading = /^H([1-6])$/.exec(el.tagName);
  if (isBlock) flush();
  if (heading) line += '#'.repeat(Number(heading[1])) + ' ';
  if (el.tagName === 'LI') line += '- ';
  if (el.tagName === 'IMG' && el.alt) line += ' (image: ' + el.alt + ') ';
  for (const child of (el.shadowRoot ? el.shadowRoot.childNodes : el.childNodes)) walk(child);
  if (isBlock) { flush(); length = lines.reduce((n, l) => n + l.length, 0); }
};
if (document.body) walk(document.body);
flush();
let text = lines.join('\n');
if (text.length > limit) text = text.slice(0, limit) + '\n… (cut here; use browser_evaluate for the rest)';
return { ok: true, place, text };
