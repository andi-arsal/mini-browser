// Bahasa (bawaan Inggris) dan tema (bawaan mengikuti sistem); pilihan diingat di peramban.
(function () {
  // URL aplikasi web Apps Script (berakhiran /exec), lihat counter/Code.gs. Kosong: penghitung mati.
  var COUNTER_URL = "https://script.google.com/macros/s/AKfycbxzmbMrqFCYxb0RpVvSDHJexS1MnkMTazf_GNn_1OnBvP9AFPigNIa7xL4cu4Yl7oxS6w/exec";
  var counts = null;
  var root = document.documentElement;
  // Tautan unduhan mengikuti sistem pengunjung. Ditandai sebelum halaman digambar agar tidak berkedip.
  var platform = (navigator.userAgentData && navigator.userAgentData.platform) || navigator.userAgent;
  root.dataset.os = /Windows/i.test(platform) && !/Windows Phone/i.test(platform) ? "windows" : /Linux/i.test(platform) && !/Android/i.test(navigator.userAgent) ? "linux" : "other";
  function read(key) {
    try {
      return localStorage.getItem(key);
    } catch (e) {
      return null;
    }
  }
  function write(key, value) {
    try {
      localStorage.setItem(key, value);
    } catch (e) {}
  }

  var lang = read("lang") === "id" ? "id" : "en";
  var theme = read("theme") || (matchMedia("(prefers-color-scheme: light)").matches ? "light" : "dark");

  function apply() {
    var id = lang === "id",
      light = theme === "light";
    root.lang = lang;
    root.dataset.theme = theme;
    showCounts();
    document.title = id ? "Mini Browser — Unduh untuk Windows dan Linux" : "Mini Browser — Download for Windows and Linux";
    var langButton = document.getElementById("lang-toggle");
    if (!langButton) return;
    langButton.setAttribute("aria-checked", String(!id));
    langButton.setAttribute("aria-label", id ? "Switch to English" : "Ganti ke Bahasa Indonesia");
    var themeButton = document.getElementById("theme-toggle");
    themeButton.setAttribute("aria-checked", String(light));
    themeButton.setAttribute("aria-label", id ? "Tema terang" : "Light theme");
  }

  var calm = matchMedia("(prefers-reduced-motion: reduce)");
  // Ganti bahasa: isi halaman memudar, teks ditukar, lalu muncul lagi. Tema cukup memudarkan
  // warnanya lewat CSS. Keduanya tanpa view transition agar bulatan sakelar tetap terlihat meluncur.
  function fade() {
    document.getElementById("lang-toggle").setAttribute("aria-checked", String(lang === "en"));
    if (calm.matches) return apply();
    root.classList.add("swapping");
    setTimeout(function () {
      apply();
      root.classList.remove("swapping");
    }, 200);
  }

  // Bagian di bawah layar memudar masuk saat digulir ke sana, bergiliran dalam satu baris.
  function reveal() {
    if (!("IntersectionObserver" in window) || calm.matches) return;
    var observer = new IntersectionObserver(
      function (entries) {
        var order = 0;
        entries.forEach(function (entry) {
          if (!entry.isIntersecting) return;
          var item = entry.target;
          item.style.setProperty("--delay", order++ * 0.12 + "s");
          item.classList.add("shown");
          observer.unobserve(item);
        });
      },
      { threshold: 0.15 },
    );
    document.querySelectorAll("section:not(.hero) h2, article, details, section > .note, footer").forEach(function (item) {
      item.classList.add("reveal");
      observer.observe(item);
    });
  }

  // Angka diacak dulu, lalu mengunci satu per satu dari kiri sampai tinggal angka aslinya.
  var shown = {},
    rolling = {};

  function put(box, key, text) {
    box.querySelectorAll('[data-count="' + key + '"]').forEach(function (item) {
      item.textContent = text;
    });
  }

  function roll(box, key) {
    var target = counts[key];
    shown[key] = target;
    clearInterval(rolling[key]);
    if (calm.matches) return put(box, key, target.toLocaleString(locale()));
    var start = Date.now(),
      span = 1200;
    rolling[key] = setInterval(function () {
      var text = target.toLocaleString(locale()),
        done = Date.now() - start >= span;
      if (done) {
        clearInterval(rolling[key]);
        rolling[key] = 0;
        return put(box, key, text);
      }
      var locked = Math.floor(((Date.now() - start) / span) * text.length);
      put(
        box,
        key,
        text
          .split("")
          .map(function (ch, i) {
            return /\d/.test(ch) && i >= text.length - (text.length - locked) ? String(Math.floor(Math.random() * 10)) : ch;
          })
          .join("")
      );
    }, 45);
  }

  function locale() {
    return lang === "id" ? "id-ID" : "en-US";
  }

  function showCounts() {
    var box = document.getElementById("stats");
    if (!box || !counts) return;
    ["visits", "downloads"].forEach(function (key) {
      if (shown[key] !== counts[key]) roll(box, key);
      else if (!rolling[key]) put(box, key, counts[key].toLocaleString(locale()));
    });
    box.hidden = false;
  }

  function receive(response) {
    return response.json().then(function (data) {
      if (typeof data.visits !== "number" || typeof data.downloads !== "number") return;
      counts = data;
      showCounts();
    });
  }

  // Badan berupa teks biasa, jadi peramban tidak perlu preflight yang tidak dilayani Apps Script.
  function send(data) {
    return fetch(COUNTER_URL, { method: "POST", body: JSON.stringify(data), keepalive: true });
  }

  // Kunjungan dihitung sekali per sesi tab; muat ulang hanya membaca angkanya.
  function count() {
    if (!COUNTER_URL || !window.fetch) return;
    var seen = false;
    try {
      seen = sessionStorage.getItem("visited") === "1";
      sessionStorage.setItem("visited", "1");
    } catch (e) {}
    (seen ? fetch(COUNTER_URL) : send({ event: "visit" })).then(receive).catch(function () {});
    document.querySelectorAll("a[download]").forEach(function (link) {
      link.addEventListener("click", function () {
        send({ event: "download", file: link.getAttribute("href").split("/").pop() })
          .then(receive)
          .catch(function () {});
      });
    });
  }

  apply();
  document.addEventListener("DOMContentLoaded", function () {
    apply();
    reveal();
    count();
    document.getElementById("lang-toggle").onclick = function () {
      lang = lang === "en" ? "id" : "en";
      write("lang", lang);
      fade();
    };
    document.getElementById("theme-toggle").onclick = function () {
      theme = theme === "dark" ? "light" : "dark";
      write("theme", theme);
      apply();
    };
  });
})();
