// Setting a value goes past `disabled`, and a password field locked for the
// person's browser (BrowserSession.passwordScript) is disabled.
if (el.disabled) return { error: ref + ' is disabled.' };
el.focus();
if (el.tagName === 'SELECT') {
  const option = [...el.options].find(o => o.text.trim() === text || o.value === text);
  if (!option) return { error: 'No option "' + text + '" in ' + ref + '; it has: ' + [...el.options].map(o => o.text.trim()).join(' | ') };
  el.value = option.value;
  el.dispatchEvent(new Event('input', { bubbles: true }));
  el.dispatchEvent(new Event('change', { bubbles: true }));
} else if (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA') {
  const proto = el.tagName === 'INPUT' ? HTMLInputElement.prototype : HTMLTextAreaElement.prototype;
  Object.getOwnPropertyDescriptor(proto, 'value').set.call(el, text);
  el.dispatchEvent(new InputEvent('input', { bubbles: true, inputType: 'insertText', data: text }));
  el.dispatchEvent(new Event('change', { bubbles: true }));
} else if (el.isContentEditable) {
  document.getSelection().selectAllChildren(el);
  document.execCommand('insertText', false, text);
} else {
  return { error: ref + ' is not something to type into.' };
}
if (submit) {
  const key = { key: 'Enter', code: 'Enter', keyCode: 13, which: 13, bubbles: true, cancelable: true };
  const go = el.dispatchEvent(new KeyboardEvent('keydown', key));
  el.dispatchEvent(new KeyboardEvent('keypress', key));
  el.dispatchEvent(new KeyboardEvent('keyup', key));
  if (go && el.form && el.tagName !== 'TEXTAREA') el.form.requestSubmit ? el.form.requestSubmit() : el.form.submit();
}
return { ok: true, text: ref + ' "' + label + '"' };
