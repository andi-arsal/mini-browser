/**
 * Penghitung kunjungan dan klik unduh situs Mini Browser. Datanya di Google Spreadsheet.
 *
 * Cara memasang:
 *  1. Buat spreadsheet baru di https://sheets.new, lalu buka Ekstensi > Apps Script.
 *  2. Ganti isi Code.gs dengan berkas ini, lalu simpan.
 *  3. Deploy > Deployment baru > jenis "Aplikasi web".
 *     Jalankan sebagai: Saya. Yang memiliki akses: Siapa saja.
 *  4. Salin URL yang berakhiran /exec ke COUNTER_URL di website/site.js.
 *
 * Setelah kode ini diubah: Deploy > Kelola deployment > Edit > Versi baru (URL tetap).
 *
 * Sheet "Total" berisi jumlahnya, sheet "Log" satu baris per kejadian. Keduanya dibuat
 * sendiri. Tidak ada data pengunjung yang disimpan.
 */

/** Hanya nama ini yang dicatat, supaya kiriman sembarangan tidak masuk spreadsheet. */
var FILES = [
  "MiniBrowser-Setup.exe",
  "MiniBrowser.exe",
  "MiniBrowser-Setup-Full.exe",
  "mini-browser_0.1.0_amd64.deb",
];

/** Membaca jumlah tanpa menambah. */
function doGet() {
  return reply(totals(sheet("Total", ["Nama", "Jumlah"])));
}

/** Menerima {"event":"visit"} atau {"event":"download","file":"..."}. */
function doPost(e) {
  var data;
  try {
    data = JSON.parse(e.postData.contents);
  } catch (error) {
    return reply({ error: "bad request" });
  }
  var file = data && data.event === "download" && FILES.indexOf(data.file) >= 0 ? data.file : "";
  if (!data || (data.event !== "visit" && !file)) return reply({ error: "bad request" });

  // Dikunci agar dua pengunjung bersamaan tidak menimpa hitungan satu sama lain.
  var lock = LockService.getScriptLock();
  lock.waitLock(20000);
  try {
    var total = sheet("Total", ["Nama", "Jumlah"]);
    add(total, data.event);
    if (file) add(total, file);
    sheet("Log", ["Waktu", "Kejadian", "Berkas"]).appendRow([new Date(), data.event, file]);
    SpreadsheetApp.flush();
    return reply(totals(total));
  } finally {
    lock.releaseLock();
  }
}

function sheet(name, header) {
  var book = SpreadsheetApp.getActiveSpreadsheet();
  var found = book.getSheetByName(name);
  if (found) return found;
  found = book.insertSheet(name);
  found.appendRow(header);
  found.setFrozenRows(1);
  return found;
}

function add(total, name) {
  var rows = total.getDataRange().getValues();
  for (var i = 1; i < rows.length; i++) {
    if (rows[i][0] === name) {
      total.getRange(i + 1, 2).setValue(Number(rows[i][1]) + 1);
      return;
    }
  }
  total.appendRow([name, 1]);
}

function totals(total) {
  var result = { visits: 0, downloads: 0 };
  total.getDataRange().getValues().forEach(function (row) {
    if (row[0] === "visit") result.visits = Number(row[1]);
    if (row[0] === "download") result.downloads = Number(row[1]);
  });
  return result;
}

function reply(value) {
  return ContentService.createTextOutput(JSON.stringify(value)).setMimeType(ContentService.MimeType.JSON);
}
