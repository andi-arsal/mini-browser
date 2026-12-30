# Mini Browser

Browser mini yang ditulis dalam Rust. Halaman web ditampilkan oleh **Chromium** lewat
[WebView2](https://developer.microsoft.com/microsoft-edge/webview2/)
(runtime-nya sudah ada di Windows 11 dan Windows 10 yang rutin diperbarui). Tampilan
peramban (tab, toolbar, pengaturan) digambar dengan egui. Hasil build berupa **satu
berkas `.exe` (~8 MB)**. Versi lama berbasis CEF disimpan di `_backup_cef/` dan versi
Servo di `_backup_servo/`.

Pengembang: **Andi Arsal Nur**.

Penting: aplikasi ini sebelumnya bernama Ardev Browser. Data lama di `%APPDATA%\ArdevBrowser`
dipindahkan otomatis ke `%APPDATA%\MiniBrowser` saat pertama kali dijalankan, dan alamat
`ardev://...` lama tetap diterima.

## Build dan menjalankan

Prasyarat: Rust dan Visual Studio Build Tools (C++). Tidak perlu CMake atau Ninja.

    cargo build --release
    target\release\mini-browser.exe            # atau: ... example.com

Hasilnya satu berkas, `target\release\mini-browser.exe`. `.\pack.ps1` membangunnya dan
menyalinnya ke `dist\MiniBrowser.exe`. Pengguna butuh **WebView2 Runtime**; jika belum
ada, aplikasi menampilkan pesan dengan tautan pemasangannya.

## Installer

`dist\MiniBrowser-Setup.exe` (±4 MB) dibuat dengan `Installer\build-installer.ps1`
(membangun aplikasi, mengompres, lalu mengompilasi `Installer\Setup.cs` dengan Roslyn;
tanpa alat pihak ketiga). Tampilannya meniru installer LLArchiver, tetapi **tanpa
pemilihan lokasi**. Hanya ada pilihan cara pasang:

| Pilihan | Lokasi | Registry dan pintasan | Hak akses |
| --- | --- | --- | --- |
| **Hanya pengguna ini** (default) | `%APPDATA%\MiniBrowser` | HKCU, Start Menu dan Desktop milik pengguna | biasa |
| **Semua pengguna** | `Program Files\MiniBrowser` | HKLM, Start Menu dan Desktop bersama | administrator (UAC) |

Data aplikasi (pengaturan, bookmark, riwayat, cookie) selalu per pengguna di
`%APPDATA%\MiniBrowser`. Tugas tambahan: ikon Desktop, pintasan Start Menu, dan
**jadikan browser default**. Yang terakhir mendaftarkan Mini Browser untuk `http`/`https`
sehingga muncul di Pengaturan Windows → Aplikasi default; Windows tidak mengizinkan program
memilihnya sendiri, jadi di akhir pemasangan Pengaturan dibuka agar Anda memilihnya.
Terdaftar di Apps & features; uninstaller (`Uninstall.exe`) menutup aplikasi yang berjalan
dan hanya menghapus data pengguna bila Anda memilihnya.

Senyap: `MiniBrowser-Setup.exe /S` (opsi `/ALLUSERS`, `/NODESKTOP`, `/NOSTARTMENU`,
`/NODEFAULT`, `/lang=id|en`); `Uninstall.exe /uninstall /S`. Belum ada tanda tangan
digital, jadi SmartScreen bisa memperingatkan.

## Hemat RAM, CPU, dan GPU

- Tab kosong dan halaman internal (Pengaturan, Unduhan, ...) tidak punya proses Chromium.
- Tab yang lama tidak dipakai ditidurkan (browser ditutup, alamat dan judul disimpan,
  dimuat ulang saat dipilih). Atur menitnya di Pengaturan → Umum. Catatan: tab yang
- Mode kinerja (Pengaturan → Umum, berlaku setelah restart): **Seimbang**, **Hemat**
  (proses renderer dibatasi 4, mode perangkat low-end, JS hemat memori), **Cepat**.
- Tab tersembunyi tidak dirender. Tab yang sedang memutar audio dikenali dan tidak
  ditidurkan.
- Aplikasi tidur total saat tidak ada pekerjaan (tanpa pewaktu berkala).

Catatan: pengukuran RAM/CPU dari versi CEF sudah tidak berlaku dan belum diukur ulang
untuk WebView2. Proses mesinnya (`msedgewebview2.exe`) dikelola Windows dan sebagian
bisa dipakai bersama aplikasi lain yang memakai WebView2.

## Ikon dan title bar

Ikon aplikasi dan `.exe` diambil dari `icon.png`; latar putih di sekeliling logo
otomatis transparan. Tab menyatu dengan title bar: area kosongnya bisa dipakai
menggeser jendela, klik ganda untuk maximize, klik kanan untuk menu jendela, klik
tengah pada tab untuk menutupnya. Title bar buatan sendiri ini khusus Windows.

## Fitur

Tab, address bar (alamat atau kata pencarian), back, forward, reload, beranda, zoom,
menu ☰, popup yang dibuka sebagai tab, layar penuh HTML, DevTools (F12), cetak (Ctrl+P),
buka kembali tab yang ditutup (Ctrl+Shift+T).

Halaman **Pengaturan** (terbuka di tab sendiri) berisi halaman beranda, apa yang dibuka
saat dijalankan, isi tab baru, mesin pencari, zoom bawaan, kinerja, unduhan, riwayat,
dan penghapusan cookie serta cache. Data tersimpan di `%APPDATA%\MiniBrowser`.

**Bahasa antarmuka:** bawaannya bahasa Inggris; bahasa lain, atau mengikuti bahasa Windows, dipilih di Pengaturan → Tampilan.
19 bahasa (folder `lang/`; Bugis dan Makassar baru berisi sebagian kecil kalimat, sisanya masih berbahasa Indonesia); terjemahannya **belum diperiksa penutur asli**. Teks
pengaturan kinerja baru hanya diterjemahkan untuk Indonesia dan Melayu; bahasa lain
masih berbahasa Inggris. Teks Keamanan diterjemahkan untuk Indonesia, Inggris, Melayu,
Jawa, Sunda, Mandarin, Vietnam, Thai, dan Filipino; Bali dan Minang memakai teks
Indonesia, sisanya masih Inggris.

**Bookmark:** tombol ☆ atau Ctrl+D; bilah bookmark di bawah toolbar.

**Keamanan** (Pengaturan → Keamanan, semuanya bisa dihidupkan atau dimatikan):

- **Pemblokir iklan:** permintaan ke ±3.500 server iklan dan pelacak (daftar Peter Lowe)
  dijawab kosong. Hanya memblokir per-domain; tidak menyembunyikan elemen iklan di dalam
  halaman, jadi ruang kosong bisa tersisa.
- **Konten dewasa:** memblokir ±48.000 domain dewasa (daftar StevenBlack, porn-only) dan
  memaksa SafeSearch pada Google (`safe=active`), Bing (`adlt=strict`), dan DuckDuckGo
  (`kp=1`). Ini penyaring berbasis daftar, jadi situs baru atau yang tidak ada di daftar
  tetap bisa lolos. YouTube dan mesin pencari lain tidak dipaksa.
- **Akses situs:** bebas, **blokir** situs dalam daftar, atau **hanya izinkan** situs dalam
  daftar (subdomain ikut terhitung). Situs yang diizinkan eksplisit tidak kena filter
  dewasa. Hanya halaman utama yang diperiksa; gambar dan skrip dari domain lain tetap
  dimuat agar situs yang diizinkan tampil utuh.

- **VPN Cloudflare (Windows):** halaman web lewat Cloudflare WARP, memakai aplikasi WARP
  yang harus sudah terpasang. WARP dipindah ke mode proxy lokal (port 40000) selama browser
  terbuka dan dikembalikan saat ditutup; berlaku setelah aplikasi dibuka ulang. Permintaan
  milik aplikasi sendiri (mis. saran pencarian, speedtest) tidak lewat VPN. Logika ada di
  `src/vpn.rs`.

Semuanya default mati. Daftar domain tertanam di exe (`assets/ads.z`, `assets/adult.z`,
terkompresi zlib) dan tidak diperbarui otomatis. Logika ada di `src/filter.rs`.

**Cookie dan data situs** disimpan di `%APPDATA%\MiniBrowser\chromium-profile` (tidak
dienkripsi oleh aplikasi) agar tetap login; bisa dimatikan di Riwayat & privasi.
Jendela kedua yang dibuka bersamaan memakai profil sementara.

**Unduhan:** langsung ke folder Unduhan tanpa dialog; daftar dan popup-nya milik aplikasi.

**Video dan audio:** H.264/AAC (mp4) didukung, karena WebView2 memakai codec Windows.

**Gagal memuat:** layar khusus (halaman error bawaan mesin dimatikan) sesuai status
jaringan Windows: tidak ada internet, akses terbatas, situs tidak bisa diakses, atau
masalah sertifikat. Tab yang gagal karena jaringan dimuat ulang otomatis begitu
Windows melaporkan internet kembali.

| Tombol | Fungsi |
| --- | --- |
| Ctrl+T / Ctrl+W | Tab baru / tutup tab |
| Ctrl+Tab / Ctrl+Shift+Tab | Pindah tab |
| Ctrl+L | Fokus ke address bar |
| Ctrl+R atau F5 | Muat ulang |
| Alt+Kiri / Alt+Kanan | Mundur / maju |
| Ctrl +, Ctrl -, Ctrl 0 | Zoom |
| Alt+Home | Halaman beranda |
| Ctrl+J / Ctrl+H | Unduhan / riwayat |
| Ctrl+, | Pengaturan |
| Ctrl+D / Ctrl+Shift+O | Bookmark / daftar bookmark |
| F12 atau Ctrl+Shift+I | DevTools |

## Susunan kode

| File | Isi |
| --- | --- |
| `src/main.rs` | Jendela, event loop, shortcut |
| `src/engine.rs` | Pembungkus WebView2: environment, tab, event, unduhan, pemotongan region |
| `src/browser.rs` | Tab, penempatan jendela halaman, tab tidur |
| `src/glwin.rs` | Konteks OpenGL untuk egui |
| `src/ui.rs` | Toolbar dan area halaman (egui) |
| `src/titlebar_ui.rs`, `src/chrome.rs` | Tab di title bar dan pengambilalihan title bar |
| `src/pages.rs` | Halaman pengaturan, unduhan, riwayat |
| `src/settings.rs`, `src/history.rs`, `src/bookmarks.rs`, `src/profile.rs` | Data tersimpan |
| `src/downloads.rs` | Daftar unduhan |
| `src/neterror.rs`, `src/progress.rs` | Layar gagal memuat/diblokir, bar kemajuan |
| `src/filter.rs` | Pemblokir iklan, filter dewasa, aturan akses situs |
| `src/globe.rs` | Easter egg globe 3D di layar offline |
| `Installer/` | Installer (`Setup.cs`, gambar, `build-installer.ps1`) |
| `src/i18n.rs`, `lang/` | Terjemahan |

## Keterbatasan

- Belum ada: halaman cadangan saat WebView2 Runtime tidak terpasang selain pesan
  galat, dan lanjut-meski-sertifikat-bermasalah (halaman dihentikan dengan layar galat).
- Opsi baris perintah Chromium untuk mode kinerja dibatasi oleh WebView2
  (`AdditionalBrowserArguments`); sebagian mungkin diabaikan.
- Menu dan tooltip aplikasi yang tumpang tindih dengan halaman dipotong dengan region
  jendela; belum diuji di semua skala DPI.

## Kredit gambar

Citra Bumi di halaman awal (`assets/earth-day.jpg`, `assets/earth-data.jpg`) berasal dari
NASA (Blue Marble, Earth Observatory), diambil dari tekstur contoh [three.js](https://github.com/mrdoob/three.js).
