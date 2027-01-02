# Security Policy

*Bahasa Indonesia ada di bawah.*

## Supported versions

Only the latest release receives security fixes. Please update before reporting.

| Version | Supported          |
| ------- | ------------------ |
| 0.1.4   | :white_check_mark: |
| < 0.1.4 | :x:                |

## Reporting a vulnerability

**Please do not describe a vulnerability in a public issue, pull request or discussion.**

1. Open the repository's [Security tab](https://github.com/andi-arsal/mini-browser/security) and choose **Report a vulnerability**. The report is visible only to you and the maintainer.
2. If that button is not there, open an [issue](https://github.com/andi-arsal/mini-browser/issues) that only asks for a private contact, without any details.

Please include:

- the Mini Browser version and your operating system,
- the steps to reproduce the problem,
- what an attacker could do with it,
- a proof of concept or screenshot, if you have one.

This project is maintained by one person. You can expect a first reply within 7 days. If the report is accepted, you will be told when a fixed release is out and credited in the release notes if you wish. If it is declined, you will be told why. Please allow up to 90 days for a fix before publishing details.

## Web engine

Web pages are rendered by Chromium. On Windows this is the Microsoft Edge WebView2 Runtime, which is updated by Microsoft; the full installer bundles a copy that only changes with a new Mini Browser release. On Linux the engine (CEF) is part of the package. Flaws in Chromium itself should be reported to the [Chromium project](https://www.chromium.org/Home/chromium-security/reporting-security-bugs/) or, for WebView2, to [Microsoft](https://msrc.microsoft.com/).

---

## Versi yang didukung

Hanya rilis terbaru (**0.1.4**) yang mendapat perbaikan keamanan. Perbarui dulu sebelum melapor.

## Melaporkan celah keamanan

**Jangan menjelaskan celah di issue, pull request, atau diskusi publik.**

1. Buka [tab Security](https://github.com/andi-arsal/mini-browser/security) di repositori, lalu pilih **Report a vulnerability**. Laporan hanya terlihat oleh Anda dan pengelola.
2. Kalau tombol itu tidak ada, buat [issue](https://github.com/andi-arsal/mini-browser/issues) yang hanya meminta kontak pribadi, tanpa rincian apa pun.

Sertakan versi Mini Browser dan sistem operasi, langkah untuk mengulang masalahnya, dampak yang mungkin, serta bukti atau tangkapan layar bila ada.

Proyek ini dikelola satu orang. Balasan pertama diusahakan dalam 7 hari. Bila laporan diterima, Anda diberi tahu saat rilis perbaikannya keluar dan disebut di catatan rilis bila mau; bila ditolak, alasannya dijelaskan. Beri waktu hingga 90 hari untuk perbaikan sebelum rinciannya dipublikasikan.
