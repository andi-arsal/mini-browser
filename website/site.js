// Bahasa (bawaan Inggris) dan tema (bawaan mengikuti sistem); pilihan diingat di peramban.
(function () {
  var root = document.documentElement;
  // Tautan unduhan mengikuti sistem pengunjung. Ditandai sebelum halaman digambar agar tidak berkedip.
  var platform = (navigator.userAgentData && navigator.userAgentData.platform) || navigator.userAgent;
  root.dataset.os = /Windows/i.test(platform) && !/Windows Phone/i.test(platform) ? "windows"
    : /Linux/i.test(platform) && !/Android/i.test(navigator.userAgent) ? "linux" : "other";
  function read(key) { try { return localStorage.getItem(key); } catch (e) { return null; } }
  function write(key, value) { try { localStorage.setItem(key, value); } catch (e) {} }

  var lang = read("lang") === "id" ? "id" : "en";
  var theme = read("theme") || (matchMedia("(prefers-color-scheme: light)").matches ? "light" : "dark");

  function apply() {
    var id = lang === "id", light = theme === "light";
    root.lang = lang;
    root.dataset.theme = theme;
    document.title = id ? "Mini Browser — Unduh untuk Windows dan Linux" : "Mini Browser — Download for Windows and Linux";
    var langButton = document.getElementById("lang-toggle");
    if (!langButton) return;
    langButton.textContent = id ? "EN" : "ID";
    langButton.setAttribute("aria-label", id ? "Switch to English" : "Ganti ke Bahasa Indonesia");
    var themeButton = document.getElementById("theme-toggle");
    themeButton.setAttribute("aria-checked", String(light));
    themeButton.setAttribute("aria-label", id ? "Tema terang" : "Light theme");
  }

  var calm = matchMedia("(prefers-reduced-motion: reduce)");
  // Ganti bahasa dengan pudar silang. Ganti tema cukup memudarkan warnanya lewat CSS,
  // supaya bulatan sakelar tetap terlihat meluncur.
  function fade() {
    if (calm.matches || !document.startViewTransition) apply();
    else document.startViewTransition(apply);
  }

  // Bagian di bawah layar memudar masuk saat digulir ke sana, bergiliran dalam satu baris.
  function reveal() {
    if (!("IntersectionObserver" in window) || calm.matches) return;
    var observer = new IntersectionObserver(function (entries) {
      var order = 0;
      entries.forEach(function (entry) {
        if (!entry.isIntersecting) return;
        var item = entry.target;
        item.style.setProperty("--delay", order++ * 0.12 + "s");
        item.classList.add("shown");
        observer.unobserve(item);
      });
    }, { threshold: 0.15 });
    document.querySelectorAll("section:not(.hero) h2, article, details, section > .note, footer").forEach(function (item) {
      item.classList.add("reveal");
      observer.observe(item);
    });
  }

  apply();
  document.addEventListener("DOMContentLoaded", function () {
    apply();
    reveal();
    document.getElementById("lang-toggle").onclick = function () {
      lang = lang === "en" ? "id" : "en"; write("lang", lang); fade();
    };
    document.getElementById("theme-toggle").onclick = function () {
      theme = theme === "dark" ? "light" : "dark"; write("theme", theme); apply();
    };
  });
})();
