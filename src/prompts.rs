//! Isi dialog modal: pesan situs (`alert`, `confirm`, `prompt`, tinggalkan halaman) dan
//! permintaan izin. Tampilannya HTML bertema aplikasi di dalam jendela dari `dialog.rs`.

use std::cell::RefCell;
use std::collections::HashMap;

use serde_json::{Value, json};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::take_pwstr;
use windows::core::{HSTRING, Interface, PWSTR};
use windows_sys::Win32::Foundation::HWND;

use crate::dialog;
use crate::engine::BrowserId;
use crate::i18n::{t, tf};

/// Gaya bersama seluruh dialog, mengikuti palet tema yang aktif.
pub fn style() -> String {
    let p = crate::theme::current();
    let hex = |c: egui::Color32| format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b());
    format!(
        ":root{{--bar:{};--surface:{};--field:{};--hover:{};--border:{};--text:{};--sub:{};\
         --accent:{};--on:{};--danger:{};color-scheme:{}}}{}",
        hex(p.bar),
        hex(p.surface),
        hex(p.field),
        hex(p.hover),
        hex(p.border),
        hex(p.text),
        hex(p.subtext),
        hex(p.accent),
        hex(p.on_accent),
        hex(p.danger),
        if p.light { "light" } else { "dark" },
        "*{box-sizing:border-box;margin:0;padding:0}\
         body{font:14px Ubuntu,'Segoe UI',sans-serif;background:var(--surface);color:var(--text);\
         user-select:none;overflow:hidden}\
         h1{font-size:15px;font-weight:600;overflow-wrap:anywhere}\
         button,input,select{font:inherit;color:inherit;border:1px solid var(--border);border-radius:6px;\
         background:var(--field);padding:6px 10px;outline:none}\
         button{min-width:88px;background:var(--bar);cursor:pointer}\
         button:hover{background:var(--hover)}\
         button.primary{background:var(--accent);border-color:var(--accent);color:var(--on)}\
         button.primary:hover{filter:brightness(1.12)}\
         button:focus-visible,input:focus,select:focus{box-shadow:0 0 0 2px var(--accent)}\
         input[type=checkbox]{accent-color:var(--accent)}\
         .buttons{display:flex;justify-content:flex-end;gap:8px}",
    )
}

/// JSON yang aman disisipkan di dalam `<script>`.
pub fn embed(value: &Value) -> String {
    value.to_string().replace('<', "\\u003c")
}

fn host(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .unwrap_or_else(|| "Mini Browser".to_owned())
}

/// Kartu pesan: judul, teks, kolom isian opsional, centang opsional, dan dua tombol.
fn card(data: &Value) -> String {
    const BODY: &str = "<div id=card style='padding:18px 20px'><h1 id=title></h1>\
<div id=text style='margin-top:10px;max-height:240px;overflow:auto;white-space:pre-wrap;\
overflow-wrap:anywhere;user-select:text'></div>\
<input id=input style='display:none;width:100%;margin-top:12px'>\
<label id=again style='display:none;margin-top:12px;gap:8px;align-items:center;color:var(--sub)'>\
<input type=checkbox id=mute><span id=mutetext></span></label>\
<div class=buttons style='margin-top:18px'><button id=ok class=primary></button><button id=no></button></div></div>";
    const SCRIPT: &str = "const $=id=>document.getElementById(id),send=o=>chrome.webview.postMessage(JSON.stringify(o));\
$('title').textContent=D.title;$('text').textContent=D.text;if(!D.text)$('text').style.display='none';\
$('ok').textContent=D.ok;if(D.no===null)$('no').remove();else $('no').textContent=D.no;\
if(D.input!==null){$('input').style.display='block';$('input').value=D.input}\
if(D.again){$('again').style.display='flex';$('mutetext').textContent=D.again}\
const answer=ok=>send({type:'result',ok,text:$('input').value,mute:$('mute').checked});\
$('ok').onclick=()=>answer(true);if($('no'))$('no').onclick=()=>answer(false);\
addEventListener('keydown',e=>{if(e.key==='Escape')answer(false);\
else if(e.key==='Enter'&&e.target.tagName!=='BUTTON')answer(true)});\
setTimeout(()=>{send({type:'ready',height:Math.ceil($('card').getBoundingClientRect().height)});\
setTimeout(()=>{if(D.input!==null){$('input').focus();$('input').select()}else (D.safe&&$('no')||$('ok')).focus()},60)},0);";
    format!(
        "<!DOCTYPE html><meta charset=utf-8><style>{}</style>{BODY}<script>const D={};{SCRIPT}</script>",
        style(),
        embed(data)
    )
}

pub fn message_box(data: &Value, owner: HWND, finish: impl FnOnce(Option<Value>) + 'static) {
    let html = dialog::Html { page: card(data), width: 440.0, height: 180.0, auto_height: true, folder: None };
    dialog::open(owner, html, |_, _, _| (), finish);
}

thread_local! {
    /// Per tab: berapa dialog sudah tampil di halaman ini, dan apakah diblokir pengguna.
    static SHOWN: RefCell<HashMap<BrowserId, (u32, bool)>> = RefCell::default();
}

/// Halaman baru: hitungan dan blokir dialog dimulai dari awal.
pub fn reset(id: BrowserId) {
    SHOWN.with(|all| all.borrow_mut().remove(&id));
}

fn take(get: impl FnOnce(*mut PWSTR) -> windows::core::Result<()>) -> String {
    let mut raw = PWSTR::null();
    if get(&mut raw).is_ok() { take_pwstr(raw) } else { String::new() }
}

/// Menggantikan `alert`, `confirm`, `prompt`, dan `beforeunload` bawaan Edge.
///
/// # Safety
/// `args` harus berasal dari callback `ScriptDialogOpening` yang sedang berjalan.
pub unsafe fn script_dialog(
    id: BrowserId,
    owner: HWND,
    controller: ICoreWebView2Controller,
    args: ICoreWebView2ScriptDialogOpeningEventArgs,
) {
    // SAFETY: objek COM milik callback ini, di thread UI.
    unsafe {
        let (count, muted) = SHOWN.with(|all| *all.borrow().get(&id).unwrap_or(&(0, false)));
        // Tanpa `Accept`, halaman menerima jawaban "batal".
        if muted {
            return;
        }
        let Ok(deferral) = args.GetDeferral() else { return };
        let mut kind = COREWEBVIEW2_SCRIPT_DIALOG_KIND(0);
        let _ = args.Kind(&mut kind);
        let url = take(|out| args.Uri(out));
        let message = take(|out| args.Message(out));
        let default = take(|out| args.DefaultText(out));
        let leaving = kind == COREWEBVIEW2_SCRIPT_DIALOG_KIND_BEFOREUNLOAD;
        let alert = kind == COREWEBVIEW2_SCRIPT_DIALOG_KIND_ALERT;
        let data = json!({
            "title": if leaving { t("dialog.leave_title").to_owned() } else { tf("dialog.says", &host(&url)) },
            "text": if leaving { t("dialog.leave_text").to_owned() } else { message },
            "ok": if leaving { t("dialog.leave") } else { t("dialog.ok") },
            "no": if alert { Value::Null } else { json!(if leaving { t("dialog.stay") } else { t("dialog.cancel") }) },
            "input": if kind == COREWEBVIEW2_SCRIPT_DIALOG_KIND_PROMPT { json!(default) } else { Value::Null },
            "again": if count > 0 && !leaving { json!(t("dialog.suppress")) } else { Value::Null },
            "safe": leaving,
        });
        SHOWN.with(|all| all.borrow_mut().entry(id).or_default().0 += 1);
        message_box(&data, owner, move |answer| {
            let answer = answer.unwrap_or_default();
            if answer["mute"].as_bool() == Some(true) {
                SHOWN.with(|all| all.borrow_mut().entry(id).or_default().1 = true);
            }
            if answer["ok"].as_bool() == Some(true) {
                if let Some(text) = answer["text"].as_str() {
                    let _ = args.SetResultText(&HSTRING::from(text));
                }
                let _ = args.Accept();
            }
            let _ = deferral.Complete();
            let _ = controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
        });
    }
}

/// Menggantikan gelembung izin bawaan Edge.
///
/// # Safety
/// `args` harus berasal dari callback `PermissionRequested` yang sedang berjalan.
pub unsafe fn permission(
    owner: HWND,
    controller: ICoreWebView2Controller,
    args: ICoreWebView2PermissionRequestedEventArgs,
) {
    // SAFETY: objek COM milik callback ini, di thread UI.
    unsafe {
        let Ok(deferral) = args.GetDeferral() else { return };
        let mut kind = COREWEBVIEW2_PERMISSION_KIND(0);
        let _ = args.PermissionKind(&mut kind);
        let url = take(|out| args.Uri(out));
        let name = match kind {
            COREWEBVIEW2_PERMISSION_KIND_MICROPHONE => t("perm.microphone"),
            COREWEBVIEW2_PERMISSION_KIND_CAMERA => t("perm.camera"),
            COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION => t("perm.location"),
            COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS => t("perm.notifications"),
            COREWEBVIEW2_PERMISSION_KIND_OTHER_SENSORS => t("perm.sensors"),
            COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ => t("perm.clipboard"),
            _ => t("perm.other"),
        };
        let data = json!({
            "title": tf("perm.title", &host(&url)),
            "text": name,
            "ok": t("perm.allow"),
            "no": t("perm.block"),
            "input": Value::Null,
            "again": Value::Null,
            "safe": true,
        });
        message_box(&data, owner, move |answer| {
            match answer.and_then(|answer| answer["ok"].as_bool()) {
                Some(true) => { let _ = args.SetState(COREWEBVIEW2_PERMISSION_STATE_ALLOW); },
                Some(false) => { let _ = args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY); },
                // Ditutup tanpa memilih: ditolak sekali ini saja, tidak disimpan.
                None => {
                    if let Ok(args3) = args.cast::<ICoreWebView2PermissionRequestedEventArgs3>() {
                        let _ = args3.SetSavesInProfile(false);
                    }
                    let _ = args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY);
                },
            }
            let _ = deferral.Complete();
            let _ = controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
        });
    }
}
