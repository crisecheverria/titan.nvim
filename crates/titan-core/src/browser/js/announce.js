if (window !== window.top) {
  globalThis.titanFrame = Math.random().toString(36).slice(2);
  window.webkit.messageHandlers.titanFrame.postMessage(globalThis.titanFrame);
}
