// Mengganti nama "Microsoft Edge" pada DevTools yang menempel menjadi nama aplikasi ini.
(() => {
  const rules = [
    [/Microsoft Edge DevTools/g, 'Mini Browser DevTools'],
    [/Microsoft Edge/g, 'Mini Browser'],
  ];
  // Tab "Welcome" ditutup begitu muncul (sekali saja). Dicari berkala karena tombol
  // tutupnya baru dibuat setelah tab-nya ada, di dalam shadow DOM.
  const findWelcomeButton = (root) => {
    for (const el of root.querySelectorAll('*')) {
      if (el.shadowRoot) {
        const found = findWelcomeButton(el.shadowRoot);
        if (found) return found;
      }
      if (el.id === 'tab-welcome') {
        const button = el.querySelector('.close-button');
        if (button) return button;
      }
    }
    return null;
  };
  let attempts = 0;
  const poll = setInterval(() => {
    const button = document.body ? findWelcomeButton(document) : null;
    if (button) {
      clearInterval(poll);
      button.click();
    } else if (++attempts > 100) {
      clearInterval(poll);
    }
  }, 300);
  const fix = (node) => {
    if (node.nodeType === 3) {
      let text = node.nodeValue;
      for (const [pattern, to] of rules) text = text.replace(pattern, to);
      if (text !== node.nodeValue) node.nodeValue = text;
      return;
    }
    if (node.nodeType !== 1 && node.nodeType !== 11) return;
    if (node.nodeType === 1 && (node.tagName === 'SCRIPT' || node.tagName === 'STYLE')) return;
    if (node.shadowRoot) { watch(node.shadowRoot); fix(node.shadowRoot); }
    for (const child of node.childNodes) fix(child);
  };
  const observer = new MutationObserver((changes) => {
    for (const change of changes) {
      if (change.type === 'characterData') fix(change.target);
      for (const added of change.addedNodes) fix(added);
    }
  });
  const watch = (root) => observer.observe(root, { childList: true, subtree: true, characterData: true });
  const attach = Element.prototype.attachShadow;
  Element.prototype.attachShadow = function (init) {
    const root = attach.call(this, init);
    watch(root);
    return root;
  };
  const start = () => { watch(document); fix(document); };
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', start); else start();
})();
