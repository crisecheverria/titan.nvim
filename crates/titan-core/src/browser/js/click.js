const box = el.getBoundingClientRect();
const at = { bubbles: true, cancelable: true, composed: true, view: window, button: 0,
             clientX: box.left + box.width / 2, clientY: box.top + box.height / 2 };
el.dispatchEvent(new PointerEvent('pointerdown', { ...at, pointerId: 1, isPrimary: true }));
el.dispatchEvent(new MouseEvent('mousedown', at));
if (el.focus) el.focus();
el.dispatchEvent(new PointerEvent('pointerup', { ...at, pointerId: 1, isPrimary: true }));
el.dispatchEvent(new MouseEvent('mouseup', at));
el.click();
return { ok: true, text: ref + ' "' + label + '"' };
