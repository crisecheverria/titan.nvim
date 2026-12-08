(() => {
  const post = (level, parts) => {
    try {
      const text = parts.map(p => {
        if (typeof p === 'string') return p;
        if (p instanceof Error) return p.stack || String(p);
        try { return JSON.stringify(p); } catch { return String(p); }
      }).join(' ');
      window.webkit.messageHandlers.titanConsole.postMessage({ level, text });
    } catch {}
  };
  for (const level of ['log', 'info', 'warn', 'error', 'debug']) {
    const original = console[level];
    console[level] = function (...parts) { post(level, parts); return original.apply(this, parts); };
  }
  addEventListener('error', e => {
    if (e.target && e.target !== window && (e.target.src || e.target.href)) {
      post('error', ['failed to load ' + (e.target.src || e.target.href)]);
    } else {
      post('error', [(e.error && e.error.stack) || e.message + ' at ' + e.filename + ':' + e.lineno]);
    }
  }, true);
  addEventListener('unhandledrejection', e => post('error', ['unhandled rejection:', e.reason]));
})();
