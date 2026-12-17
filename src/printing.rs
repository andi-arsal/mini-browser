//! Dialog cetak pengganti milik Edge: pratinjau PDF di kiri, pilihan cetak di kanan.
//! Pratinjau dibuat dengan `PrintToPdf`; pencetakan ke printer lewat `Print`.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use serde_json::{Value, json};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{ExecuteScriptCompletedHandler, PrintCompletedHandler, PrintToPdfCompletedHandler};
use windows::core::{HSTRING, Interface};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Printing::{
    EnumPrintersW, GetDefaultPrinterW, PRINTER_ENUM_CONNECTIONS, PRINTER_ENUM_LOCAL, PRINTER_INFO_4W,
};
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetSaveFileNameW, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};

use crate::dialog;
use crate::i18n::t;
use crate::printer;
use crate::prompts::{embed, style};

/// Nama host virtual untuk berkas pratinjau.
const HOST: &str = "mini-print.invalid";

thread_local! {
    static OPEN: Cell<bool> = const { Cell::new(false) };
}

/// Membuka dialog cetak untuk `page`. `title` dipakai sebagai nama berkas PDF.
pub fn open(owner: HWND, page: ICoreWebView2, title: String) {
    if OPEN.replace(true) {
        return;
    }
    let folder = std::env::temp_dir().join(format!("MiniBrowser-print-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&folder);
    printer::forget();
    let (printers, default) = printers();
    let html = dialog::Html {
        page: document(&printers, &default),
        width: 920.0,
        height: 640.0,
        auto_height: false,
        folder: Some((HOST, folder.clone())),
    };
    let generation = Rc::new(Cell::new(0u32));
    let work = folder.clone();
    dialog::open(
        owner,
        html,
        move |window, view, message| {
            let settings = message["settings"].clone();
            match message["type"].as_str() {
                Some("preview") => preview(&page, view.clone(), &work, &generation, &settings),
                Some("print") => print(window, &page, view.clone(), &title, &settings),
                // Dialog driver bersifat modal, jadi dibuka di luar callback WebView2.
                Some("properties") => {
                    let view = view.clone();
                    dialog::later(move || {
                        let name = settings["printer"].as_str().unwrap_or_default();
                        match printer::properties(window, name, &settings) {
                            Ok(chosen) => script(&view, &format!("props({})", chosen.unwrap_or(Value::Null))),
                            Err(()) => script(&view, "unavailable()"),
                        }
                    });
                }
                _ => (),
            }
        },
        move |_| {
            OPEN.set(false);
            let _ = std::fs::remove_dir_all(&folder);
        },
    );
}

fn script(view: &ICoreWebView2, code: &str) {
    let done = ExecuteScriptCompletedHandler::create(Box::new(|_, _| Ok(())));
    // SAFETY: webview dialog milik thread UI ini.
    unsafe { let _ = view.ExecuteScript(&HSTRING::from(code), &done); }
}

fn failed(view: &ICoreWebView2) {
    script(view, "failed()");
}

/// Pengaturan cetak WebView2 dari pilihan di dialog.
fn print_settings(page: &ICoreWebView2, chosen: &Value) -> Option<ICoreWebView2PrintSettings2> {
    // SAFETY: objek COM milik thread UI ini.
    unsafe {
        let environment = page.cast::<ICoreWebView2_2>().ok()?.Environment().ok()?;
        let settings = environment.cast::<ICoreWebView2Environment6>().ok()?.CreatePrintSettings().ok()?;
        let settings = settings.cast::<ICoreWebView2PrintSettings2>().ok()?;
        let _ = settings.SetOrientation(if chosen["landscape"].as_bool() == Some(true) {
            COREWEBVIEW2_PRINT_ORIENTATION_LANDSCAPE
        } else {
            COREWEBVIEW2_PRINT_ORIENTATION_PORTRAIT
        });
        let scale = chosen["scale"].as_f64().unwrap_or(100.0).clamp(10.0, 200.0) / 100.0;
        let _ = settings.SetScaleFactor(scale);
        let _ = settings.SetShouldPrintBackgrounds(chosen["background"].as_bool() == Some(true));
        let _ = settings.SetShouldPrintHeaderAndFooter(chosen["headers"].as_bool() == Some(true));
        // Ukuran kertas dan margin dalam inci; lebar dan tinggi mengikuti orientasi tegak.
        if let (Some(width), Some(height)) = (chosen["paper"][0].as_f64(), chosen["paper"][1].as_f64()) {
            let _ = settings.SetMediaSize(COREWEBVIEW2_PRINT_MEDIA_SIZE_CUSTOM);
            let _ = settings.SetPageWidth(width / 25.4);
            let _ = settings.SetPageHeight(height / 25.4);
        }
        if let Some(margin) = chosen["margin"].as_f64() {
            let margin = margin.clamp(0.0, 50.0) / 25.4;
            let _ = settings.SetMarginTop(margin);
            let _ = settings.SetMarginBottom(margin);
            let _ = settings.SetMarginLeft(margin);
            let _ = settings.SetMarginRight(margin);
        }
        let _ = settings.SetColorMode(if chosen["color"].as_bool() == Some(false) {
            COREWEBVIEW2_PRINT_COLOR_MODE_GRAYSCALE
        } else {
            COREWEBVIEW2_PRINT_COLOR_MODE_COLOR
        });
        let ranges = chosen["ranges"].as_str().unwrap_or_default();
        if !ranges.is_empty() {
            let _ = settings.SetPageRanges(&HSTRING::from(ranges));
        }
        Some(settings)
    }
}

/// Menulis PDF lalu memanggil `done` dengan hasilnya.
fn to_pdf(page: &ICoreWebView2, path: &Path, chosen: &Value, done: impl FnOnce(bool) + 'static) {
    let (Ok(page7), Some(settings)) = (page.cast::<ICoreWebView2_7>(), print_settings(page, chosen)) else {
        done(false);
        return;
    };
    let done = Rc::new(Cell::new(Some(Box::new(done) as Box<dyn FnOnce(bool)>)));
    let reply = done.clone();
    let handler = PrintToPdfCompletedHandler::create(Box::new(move |error, success| {
        if let Some(done) = reply.take() {
            done(error.is_ok() && success);
        }
        Ok(())
    }));
    // SAFETY: objek COM milik thread UI ini.
    if unsafe { page7.PrintToPdf(&HSTRING::from(path.as_os_str()), &settings, &handler) }.is_err() {
        if let Some(done) = done.take() {
            done(false);
        }
    }
}

fn preview(page: &ICoreWebView2, view: ICoreWebView2, folder: &Path, generation: &Rc<Cell<u32>>, chosen: &Value) {
    let number = generation.get() + 1;
    generation.set(number);
    // Nama baru setiap kali agar penampil PDF tidak memakai hasil lama.
    let name = format!("pratinjau{number}.pdf");
    let latest = generation.clone();
    to_pdf(page, &folder.join(&name), chosen, move |ok| {
        // Pilihan sudah berubah lagi selagi PDF ini dibuat.
        if latest.get() != number {
            return;
        }
        if ok {
            script(&view, &format!("show('https://{HOST}/{name}')"));
        } else {
            failed(&view);
        }
    });
}

fn print(window: HWND, page: &ICoreWebView2, view: ICoreWebView2, title: &str, chosen: &Value) {
    let printer = chosen["printer"].as_str().unwrap_or_default();
    if printer.is_empty() {
        let Some(path) = save_path(window, title) else {
            script(&view, "idle()");
            return;
        };
        to_pdf(page, &path, chosen, move |ok| {
            if ok { dialog::close(window, None) } else { failed(&view) }
        });
        return;
    }
    let (Ok(page16), Some(settings)) = (page.cast::<ICoreWebView2_16>(), print_settings(page, chosen)) else {
        failed(&view);
        return;
    };
    // SAFETY: objek COM milik thread UI ini.
    unsafe {
        let _ = settings.SetPrinterName(&HSTRING::from(printer));
        let copies = chosen["copies"].as_i64().unwrap_or(1).clamp(1, 999) as i32;
        let _ = settings.SetCopies(copies);
        let sheets = chosen["per_sheet"].as_i64().unwrap_or(1) as i32;
        let _ = settings.SetPagesPerSide(sheets);
        let _ = settings.SetCollation(COREWEBVIEW2_PRINT_COLLATION_COLLATED);
        let _ = settings.SetDuplex(if chosen["duplex"].as_bool() == Some(true) {
            if printer::short_edge(printer) {
                COREWEBVIEW2_PRINT_DUPLEX_TWO_SIDED_SHORT_EDGE
            } else {
                COREWEBVIEW2_PRINT_DUPLEX_TWO_SIDED_LONG_EDGE
            }
        } else {
            COREWEBVIEW2_PRINT_DUPLEX_ONE_SIDED
        });
        // Properti driver berlaku sampai pekerjaan cetak selesai dikirim.
        let mut restore = printer::apply(printer);
        let reply = view.clone();
        let handler = PrintCompletedHandler::create(Box::new(move |error, status| {
            drop(restore.take());
            if error.is_ok() && status == COREWEBVIEW2_PRINT_STATUS_SUCCEEDED {
                dialog::close(window, None);
            } else {
                failed(&reply);
            }
            Ok(())
        }));
        if page16.Print(&settings, &handler).is_err() {
            failed(&view);
        }
    }
}

/// Dialog "Simpan sebagai" Windows untuk berkas PDF.
fn save_path(owner: HWND, title: &str) -> Option<PathBuf> {
    let name: String = title
        .chars()
        .map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c })
        .take(100)
        .collect();
    let name = if name.trim().is_empty() { "halaman".to_owned() } else { name };
    let mut file = [0u16; 600];
    for (slot, unit) in file.iter_mut().zip(format!("{}.pdf", name.trim()).encode_utf16()) {
        *slot = unit;
    }
    let filter: Vec<u16> = "PDF (*.pdf)\0*.pdf\0\0".encode_utf16().collect();
    let extension: Vec<u16> = "pdf\0".encode_utf16().collect();
    // SAFETY: semua penunjuk menunjuk buffer yang hidup selama dialog tampil.
    unsafe {
        let mut request: OPENFILENAMEW = std::mem::zeroed();
        request.lStructSize = size_of::<OPENFILENAMEW>() as u32;
        request.hwndOwner = owner;
        request.lpstrFilter = filter.as_ptr();
        request.lpstrFile = file.as_mut_ptr();
        request.nMaxFile = file.len() as u32;
        request.lpstrDefExt = extension.as_ptr();
        request.Flags = OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
        if GetSaveFileNameW(&mut request) == 0 {
            return None;
        }
    }
    let length = file.iter().position(|&unit| unit == 0).unwrap_or(file.len());
    Some(PathBuf::from(String::from_utf16_lossy(&file[..length])))
}

/// Daftar printer terpasang dan printer bawaan.
fn printers() -> (Vec<String>, String) {
    // SAFETY: panjang buffer diminta lebih dulu; `u64` menjamin perataan strukturnya.
    unsafe {
        let text = |mut pointer: *const u16| {
            let mut units = Vec::new();
            while !pointer.is_null() && *pointer != 0 {
                units.push(*pointer);
                pointer = pointer.add(1);
            }
            String::from_utf16_lossy(&units)
        };
        let flags = PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS;
        let (mut needed, mut count) = (0, 0);
        EnumPrintersW(flags, std::ptr::null(), 4, std::ptr::null_mut(), 0, &mut needed, &mut count);
        let mut buffer = vec![0u64; (needed as usize).div_ceil(8)];
        let mut names = Vec::new();
        if needed > 0
            && EnumPrintersW(flags, std::ptr::null(), 4, buffer.as_mut_ptr().cast(), needed, &mut needed, &mut count) != 0
        {
            let entries = std::slice::from_raw_parts(buffer.as_ptr().cast::<PRINTER_INFO_4W>(), count as usize);
            names = entries.iter().map(|entry| text(entry.pPrinterName)).collect();
        }
        let mut default = [0u16; 512];
        let mut length = default.len() as u32;
        let default = if GetDefaultPrinterW(default.as_mut_ptr(), &mut length) != 0 {
            text(default.as_ptr())
        } else {
            String::new()
        };
        (names, default)
    }
}

fn document(printers: &[String], default: &str) -> String {
    const CSS: &str = "body{display:flex;height:100vh}\
#view{flex:1;position:relative;background:var(--bar);border-right:1px solid var(--border)}\
#view iframe{width:100%;height:100%;border:0}\
#wait{position:absolute;inset:0;display:flex;align-items:center;justify-content:center;background:var(--bar);color:var(--sub)}\
aside{width:350px;display:flex;flex-direction:column;padding:18px 20px;gap:12px}\
#options{flex:1;overflow:auto;display:grid;grid-template-columns:1fr 1fr;align-content:start;gap:12px;padding:2px}\
.wide{grid-column:1/-1}\
label small{font-size:11px}\
label{display:flex;flex-direction:column;gap:5px;color:var(--sub);font-size:13px}\
label input,label select{color:var(--text);font-size:14px;width:100%}\
label.check{flex-direction:row;align-items:center;gap:8px;color:var(--text);font-size:14px}\
label.check input{width:auto}\
#error{display:none;color:var(--danger);font-size:13px}";
    const BODY: &str = "<div id=view><iframe id=frame></iframe><div id=wait></div></div>\
<aside><h1 data-t=title></h1><div id=options>\
<label class=wide><span data-t=destination></span><select id=printer></select></label>\
<button class=wide id=props data-t=properties></button>\
<label id=copiesrow><span data-t=copies></span><input id=copies type=number min=1 max=999 value=1></label>\
<label><span data-t=color></span><select id=color><option value=1 data-t=color_on></option><option value=0 data-t=color_off></option></select></label>\
<label><span data-t=paper></span><select id=paper></select></label>\
<label><span data-t=orientation></span><select id=orientation><option value=p data-t=portrait></option><option value=l data-t=landscape></option></select></label>\
<label><span data-t=margins></span><select id=margins><option value='' data-t=margin_default></option><option value=0 data-t=margin_none></option>\
<option value=5 data-t=margin_min></option><option value=x data-t=margin_custom></option></select></label>\
<label><span data-t=scale></span><input id=scale type=number min=10 max=200 value=100></label>\
<label class=wide id=custom style='display:none'><span data-t=margin_mm></span><input id=mm type=number min=0 max=50 value=15></label>\
<label class=wide><span data-t=pages></span><select id=which><option value=all data-t=all></option><option value=range data-t=margin_custom></option></select></label>\
<input id=ranges class=wide style='display:none'>\
<label class=wide id=sheetrow><span data-t=per_sheet></span><select id=sheets><option>1</option><option>2</option><option>4</option><option>6</option><option>9</option><option>16</option></select></label>\
<label class='check wide' id=duplexrow><input id=duplex type=checkbox><span data-t=duplex></span></label>\
<label class='check wide'><input id=headers type=checkbox><span data-t=headers></span></label>\
<label class='check wide'><input id=background type=checkbox><span data-t=background></span></label>\
</div><div id=error></div>\
<div class=buttons><button id=ok class=primary></button><button id=no data-t=cancel></button></div></aside>";
    const SCRIPT: &str = "const $=id=>document.getElementById(id),send=o=>chrome.webview.postMessage(JSON.stringify(o));\
document.querySelectorAll('[data-t]').forEach(e=>e.textContent=D.t[e.dataset.t]);\
$('ranges').placeholder=D.t.range;\
const PAPER=[['',D.t.margin_default],['210x297','A4'],['215x330','F4 / Folio'],['215.9x279.4','Letter'],\
['215.9x355.6','Legal'],['297x420','A3'],['148x210','A5'],['176x250','B5'],['105x148','A6']];\
PAPER.forEach(([v,n])=>{const o=document.createElement('option');o.value=v;o.textContent=n;$('paper').append(o)});\
const add=(v,n)=>{const o=document.createElement('option');o.value=v;o.textContent=n;$('printer').append(o)};\
D.printers.forEach(p=>add(p,p));add('',D.t.save_pdf);\
$('printer').value=D.printers.includes(D.default)?D.default:(D.printers[0]||'');\
const chosen=()=>({printer:$('printer').value,copies:+$('copies').value||1,\
ranges:$('which').value==='range'?$('ranges').value.replace(/\\s/g,''):'',\
landscape:$('orientation').value==='l',color:$('color').value==='1',scale:+$('scale').value||100,\
duplex:$('duplex').checked,background:$('background').checked,headers:$('headers').checked,\
paper:$('paper').value?$('paper').value.split('x').map(Number):null,\
margin:$('margins').value===''?null:$('margins').value==='x'?+$('mm').value:+$('margins').value,\
per_sheet:+$('sheets').value});\
const gray=()=>$('frame').style.filter=$('color').value==='1'?'none':'grayscale(1)';\
let timer,busy=false;\
const refresh=()=>{clearTimeout(timer);timer=setTimeout(()=>{$('error').style.display='none';\
$('wait').textContent=D.t.preparing;$('wait').style.display='flex';send({type:'preview',settings:chosen()})},350)};\
const destination=()=>{const pdf=$('printer').value==='';$('copiesrow').style.display=pdf?'none':'flex';\
$('duplexrow').style.display=pdf?'none':'flex';$('sheetrow').style.display=pdf?'none':'flex';$('props').style.display=pdf?'none':'block';$('ok').textContent=pdf?D.t.save:D.t.print};\
$('printer').onchange=destination;destination();\
$('which').onchange=()=>{$('ranges').style.display=$('which').value==='range'?'block':'none';refresh()};\
['orientation','background','headers','paper'].forEach(i=>$(i).onchange=refresh);\
$('color').onchange=()=>{gray();refresh()};\
$('margins').onchange=()=>{$('custom').style.display=$('margins').value==='x'?'flex':'none';refresh()};\
['ranges','scale','mm'].forEach(i=>$(i).oninput=refresh);\
window.show=u=>{$('frame').src=u+'#toolbar=0&navpanes=0&view=FitH';setTimeout(()=>$('wait').style.display='none',250)};\
window.idle=()=>{busy=false;$('ok').disabled=false};\
const warn=m=>{idle();$('wait').style.display='none';$('error').textContent=m;$('error').style.display='block'};\
window.failed=()=>warn(D.t.failed);window.unavailable=()=>warn(D.t.properties_failed);\
$('ok').onclick=()=>{if(busy)return;busy=true;$('ok').disabled=true;$('error').style.display='none';send({type:'print',settings:chosen()})};\
$('props').onclick=()=>{if(busy)return;busy=true;$('error').style.display='none';$('ok').disabled=true;send({type:'properties',settings:chosen()})};\
window.props=p=>{idle();if(!p)return;$('orientation').value=p.landscape?'l':'p';$('color').value=p.color?'1':'0';\
$('duplex').checked=p.duplex;$('copies').value=p.copies;$('paper').value=p.paper;gray();refresh()};\
$('no').onclick=()=>send({type:'result'});\
addEventListener('keydown',e=>{if(e.key==='Escape')send({type:'result'});\
else if(e.key==='Enter'&&e.target.tagName!=='BUTTON')$('ok').click()});\
setTimeout(()=>{send({type:'ready'});refresh();setTimeout(()=>$('ok').focus(),60)},0);";
    let data = json!({
        "printers": printers,
        "default": default,
        "t": {
            "title": t("print.title"),
            "destination": t("print.destination"),
            "save_pdf": t("print.save_pdf"),
            "copies": t("print.copies"),
            "pages": t("print.pages"),
            "all": t("print.all"),
            "range": t("print.range"),
            "orientation": t("print.orientation"),
            "portrait": t("print.portrait"),
            "landscape": t("print.landscape"),
            "color": t("print.color"),
            "color_on": t("print.color_on"),
            "color_off": t("print.color_off"),
            "duplex": t("print.duplex"),
            "background": t("print.background"),
            "scale": t("print.scale"),
            "paper": t("print.paper"),
            "margins": t("print.margins"),
            "margin_default": t("print.margin_default"),
            "margin_none": t("print.margin_none"),
            "margin_min": t("print.margin_min"),
            "margin_custom": t("print.margin_custom"),
            "margin_mm": t("print.margin_mm"),
            "per_sheet": t("print.per_sheet"),
            "headers": t("print.headers"),
            "properties": t("print.properties"),
            "properties_failed": t("print.properties_failed"),
            "print": t("print.print"),
            "save": t("print.save"),
            "preparing": t("print.preparing"),
            "failed": t("print.failed"),
            "cancel": t("dialog.cancel"),
        },
    });
    format!(
        "<!DOCTYPE html><meta charset=utf-8><style>{}{CSS}</style>{BODY}<script>const D={};{SCRIPT}</script>",
        style(),
        embed(&data)
    )
}
