(() => {
  const host = location.hostname;
  const local = /^(localhost|127\.|10\.|192\.168\.|0\.0\.0\.0$|\[?::1\]?$)|\.(localhost|local|test)$/.test(host)
    || /^172\.(1[6-9]|2\d|3[01])\./.test(host);
  if (local || !/^https?:$/.test(location.protocol)) return;
  let told = false;
  const lock = () => {
    const fields = document.querySelectorAll('input[type=password], input[autocomplete~="current-password"], input[autocomplete~="one-time-code"]');
    for (const field of fields) {
      field.disabled = true;
      field.value = '';
      field.placeholder = 'Sign in in your own browser';
    }
    if (fields.length && !told) {
      told = true;
      window.webkit.messageHandlers.titanSignIn.postMessage(location.href);
    }
  };
  lock();
  new MutationObserver(lock).observe(document.documentElement, { subtree: true, childList: true, attributes: true, attributeFilter: ['type', 'autocomplete'] });
})();
