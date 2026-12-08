// Matched as a value, not spliced into a selector: a ref the agent makes up can't break out of the match.
const el = [...document.querySelectorAll('[data-titan-ref]')].find(e => e.getAttribute('data-titan-ref') === ref);
if (!el) return { error: 'No element ' + ref + ' on the page now; take a new browser_snapshot.' };
el.scrollIntoView({ block: 'center', inline: 'center' });
const label = (el.getAttribute('aria-label') || el.innerText || el.value || el.getAttribute('placeholder') || el.tagName.toLowerCase()).replace(/\s+/g, ' ').trim().slice(0, 60);
