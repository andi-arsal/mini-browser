// Tombol "Unduh video/audio ini" di atas pemutar. Berjalan di setiap frame; kliknya hanya
// meminta aplikasi membuka daftar media, pengunduhan tetap dipilih pengguna di sana.
(() => {
  if (window.__miniMedia) return;
  window.__miniMedia = true;
  const labels = __LABELS__;
  const top_ = window === top;
  // Cara mengirim ke aplikasi berbeda tiap mesin web; diisi oleh aplikasi.
  const tell = () => { __SEND__ };
  const send = () => {
    if (top_) tell();
    else top.postMessage('mini:media', '*');
  };
  // Frame tertanam tidak bisa mengirim langsung ke aplikasi; halaman utama meneruskannya.
  if (top_) addEventListener('message', (e) => {
    if (e.data === 'mini:media') tell();
  });

  let player, host, button, timer;
  const dismissed = new WeakSet();

  const place = () => {
    const box = player?.getBoundingClientRect();
    const visible = player?.isConnected && box.width >= 160 && box.height >= 30
      && box.bottom > 0 && box.top < innerHeight && !document.fullscreenElement;
    if (!visible) { host.style.display = 'none'; return; }
    host.style.display = 'block';
    host.style.top = Math.max(4, box.top - (box.height < 90 ? 30 : -8)) + 'px';
    host.style.right = Math.max(4, document.documentElement.clientWidth - box.right + 8) + 'px';
  };

  const build = () => {
    host = document.createElement('div');
    host.style.cssText = 'all:initial;position:fixed;z-index:2147483647;display:none';
    const root = host.attachShadow({ mode: 'closed' });
    root.innerHTML = '<style>div{display:flex;font:13px "Segoe UI",sans-serif;background:#1f2430;color:#fff;'
      + 'border:1px solid #5b8cff;border-radius:6px;box-shadow:0 2px 8px #0006;overflow:hidden}'
      + 'button{all:unset;cursor:pointer;padding:5px 10px}button:hover{background:#333b4f}</style>'
      + '<div><button></button><button>✕</button></div>';
    const [main, close] = root.querySelectorAll('button');
    button = main;
    main.addEventListener('click', (e) => { if (e.isTrusted) send(); });
    close.addEventListener('click', () => {
      dismissed.add(player);
      player = null;
      host.style.display = 'none';
      clearInterval(timer);
    });
  };

  const show = (media) => {
    if (!(media instanceof HTMLMediaElement) || dismissed.has(media)) return;
    // Video bisu tanpa kontrol biasanya hiasan latar atau iklan.
    if (media.muted && media.loop && !media.controls) return;
    if (!host) build();
    player = media;
    const audio = media instanceof HTMLAudioElement || (media.videoWidth === 0 && media.readyState > 0);
    button.textContent = '⬇ ' + labels[audio ? 1 : 0];
    if (!host.isConnected) document.documentElement.appendChild(host);
    clearInterval(timer);
    timer = setInterval(place, 400);
    place();
  };

  for (const name of ['play', 'playing', 'loadedmetadata']) {
    addEventListener(name, (e) => {
      if (name !== 'loadedmetadata' || !e.target.paused) show(e.target);
    }, true);
  }
})();
