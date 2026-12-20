//! Fase 6: batch rename with a live preview. Pattern rules (prefix/suffix, find/replace,
//! sequence number, or a {name}/{ext}/{n} template) are planned by `fase6::plan_rename`;
//! conflicts are shown per row before anything moves, execution renames through temporary
//! names (swaps work), failures are reported honestly, and the whole batch is one Ctrl+Z.
#![allow(unsafe_op_in_unsafe_fn)]
use super::*;
use super::ui::{pal, sc, ui_face};
use std::cell::RefCell;
use windows_sys::Win32::{
    Graphics::Gdi::{CreateSolidBrush, DeleteObject, SetBkColor, SetTextColor},
    System::LibraryLoader::GetModuleHandleW,
    UI::Input::KeyboardAndMouse::EnableWindow,
};

const ID_TEMPLATE: usize = 101;
const ID_PREFIX: usize = 102;
const ID_SUFFIX: usize = 103;
const ID_FIND: usize = 104;
const ID_REPLACE: usize = 105;
const ID_START: usize = 106;
const ID_DIGITS: usize = 107;
const ID_NUMBER: usize = 108;
const ID_APPLY: usize = 109;
const ID_CANCEL: usize = 110;
const EN_CHANGE: usize = 0x0300;
const BN_CLICKED: usize = 0;
const BM_GETCHECK: u32 = 0x00F0;
const BST_CHECKED: isize = 1;

struct Batch {
    dir: PathBuf,
    items: Vec<(String, bool)>, // (name, is_dir) in selection order
    existing: std::collections::HashSet<String>,
    edits: [HWND; 7], // template, prefix, suffix, find, replace, start, digits
    number: HWND,
    preview: HWND,
    apply: HWND,
    font: isize,
    brush: isize,
    done: bool,
    applied: bool,
}

thread_local! { static BATCH: RefCell<Option<Batch>> = const { RefCell::new(None) }; }

fn text_of(edit: HWND) -> String {
    unsafe {
        let mut buf = vec![0u16; GetWindowTextLengthW(edit) as usize + 1];
        let n = GetWindowTextW(edit, buf.as_mut_ptr(), buf.len() as i32) as usize;
        String::from_utf16_lossy(&buf[..n])
    }
}

fn opts_of(b: &Batch) -> fase6::RenameOpts {
    fase6::RenameOpts {
        template: text_of(b.edits[0]),
        prefix: text_of(b.edits[1]),
        suffix: text_of(b.edits[2]),
        find: text_of(b.edits[3]),
        replace: text_of(b.edits[4]),
        start: text_of(b.edits[5]).trim().parse().unwrap_or(1),
        digits: text_of(b.edits[6]).trim().parse::<usize>().unwrap_or(3).clamp(1, 12),
        number: unsafe { SendMessageW(b.number, BM_GETCHECK, 0, 0) } == BST_CHECKED,
    }
}

fn issue_text(issue: fase6::RenameIssue) -> &'static str {
    match issue {
        fase6::RenameIssue::Invalid => t!("недопустимое имя", "invalid name", ja: "無効な名前", pt: "nome inválido", zh: "名称无效", es: "nombre no válido", de: "ungültiger Name", fr: "nom invalide", tr: "geçersiz ad", tw: "名稱無效", ko: "잘못된 이름"),
        fase6::RenameIssue::Duplicate => t!("два одинаковых имени", "duplicate name", ja: "名前が重複", pt: "nome duplicado", zh: "名称重复", es: "nombre duplicado", de: "doppelter Name", fr: "nom en double", tr: "yinelenen ad", tw: "名稱重複", ko: "중복된 이름"),
        fase6::RenameIssue::Exists => t!("имя уже занято", "name already taken", ja: "既に存在します", pt: "nome já usado", zh: "名称已被占用", es: "nombre ya usado", de: "Name bereits vergeben", fr: "nom déjà pris", tr: "ad zaten kullanılıyor", tw: "名稱已被使用", ko: "이미 사용 중인 이름"),
        fase6::RenameIssue::Unchanged => t!("без изменений", "unchanged", ja: "変更なし", pt: "sem alteração", zh: "无变化", es: "sin cambios", de: "unverändert", fr: "inchangé", tr: "değişiklik yok", tw: "無變化", ko: "변경 없음"),
    }
}

/// Recomputes the plan and shows it; Apply is enabled only when nothing blocks and
/// at least one name actually changes.
unsafe fn refresh_preview() {
    BATCH.with_borrow(|slot| {
        let Some(b) = slot.as_ref() else { return };
        let plan = fase6::plan_rename(&b.items, &b.existing, &opts_of(b));
        let mut lines = String::new();
        for p in &plan {
            lines.push_str(&p.old);
            lines.push_str("  ->  ");
            lines.push_str(&p.new);
            if let Some(issue) = p.issue {
                lines.push_str("   [");
                lines.push_str(issue_text(issue));
                lines.push(']');
            }
            lines.push_str("\r\n");
        }
        SetWindowTextW(b.preview, w(&lines).as_ptr());
        let ok = plan.iter().all(|p| !p.blocking()) && plan.iter().any(|p| p.issue != Some(fase6::RenameIssue::Unchanged));
        EnableWindow(b.apply, ok as i32);
    });
}

/// Executes the planned rename through temporary names, so swaps and cycles work.
/// Returns (done pairs, error lines). A failed step rolls its item back where it can.
fn execute(dir: &Path, plan: &[fase6::Planned]) -> (Vec<(PathBuf, PathBuf)>, Vec<String>) {
    let todo: Vec<&fase6::Planned> = plan.iter().filter(|p| p.issue != Some(fase6::RenameIssue::Unchanged)).collect();
    let mut temps: Vec<Option<PathBuf>> = vec![None; todo.len()];
    let mut errors = Vec::new();
    for (i, p) in todo.iter().enumerate() {
        let mut tmp = dir.join(format!(".winrust-rename-{}-{i}", std::process::id()));
        let mut k = 0;
        while tmp.exists() {
            k += 1;
            tmp = dir.join(format!(".winrust-rename-{}-{i}-{k}", std::process::id()));
        }
        match fs::rename(dir.join(&p.old), &tmp) {
            Ok(()) => temps[i] = Some(tmp),
            Err(e) => errors.push(format!("{}: {e}", p.old)),
        }
    }
    let mut done = Vec::new();
    for (i, p) in todo.iter().enumerate() {
        let Some(tmp) = temps[i].take() else { continue };
        let dest = dir.join(&p.new);
        match fs::rename(&tmp, &dest) {
            Ok(()) => done.push((dir.join(&p.old), dest)),
            Err(e) => {
                errors.push(format!("{} -> {}: {e}", p.old, p.new));
                let _ = fs::rename(&tmp, dir.join(&p.old)); // back where it was, if that name is still free
            }
        }
    }
    (done, errors)
}

unsafe extern "system" fn proc(win: HWND, msg: u32, wp: usize, lp: isize) -> LRESULT {
    match msg {
        WM_COMMAND => {
            let (id, code) = (wp & 0xFFFF, wp >> 16);
            match id {
                ID_APPLY if code == BN_CLICKED => {
                    BATCH.with_borrow_mut(|slot| {
                        if let Some(b) = slot.as_mut() {
                            b.applied = true;
                            b.done = true;
                        }
                    });
                }
                ID_CANCEL if code == BN_CLICKED => {
                    BATCH.with_borrow_mut(|slot| {
                        if let Some(b) = slot.as_mut() {
                            b.done = true;
                        }
                    });
                }
                ID_NUMBER if code == BN_CLICKED => refresh_preview(),
                _ if code == EN_CHANGE => refresh_preview(),
                _ => {}
            }
            0
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT => {
            let p = pal();
            SetBkColor(wp as _, ui::listbg());
            SetTextColor(wp as _, p.text);
            BATCH.with_borrow(|slot| slot.as_ref().map_or(0, |b| b.brush))
        }
        WM_CLOSE => {
            BATCH.with_borrow_mut(|slot| {
                if let Some(b) = slot.as_mut() {
                    b.done = true;
                }
            });
            0
        }
        _ => DefWindowProcW(win, msg, wp, lp),
    }
}

unsafe fn label(win: HWND, inst: windows_sys::Win32::Foundation::HINSTANCE, font: isize, text: &str, x: i32, y: i32, wdt: i32) {
    let c = CreateWindowExW(0, w("STATIC").as_ptr(), w(text).as_ptr(), WS_CHILD | WS_VISIBLE, x, y, wdt, sc(20), win, ptr::null_mut(), inst, ptr::null());
    SendMessageW(c, WM_SETFONT, font as usize, 1);
}

unsafe fn edit(win: HWND, inst: windows_sys::Win32::Foundation::HINSTANCE, font: isize, id: usize, x: i32, y: i32, wdt: i32, initial: &str) -> HWND {
    let c = CreateWindowExW(WS_EX_CLIENTEDGE, w("EDIT").as_ptr(), w(initial).as_ptr(), WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32, x, y, wdt, sc(26), win, id as _, inst, ptr::null());
    SendMessageW(c, WM_SETFONT, font as usize, 1);
    c
}

/// Opens the batch-rename dialog for `paths` (all in `dir`). Modal: the owner is disabled.
pub(super) unsafe fn open(h: HWND, dir: &Path, paths: &[PathBuf]) {
    if paths.is_empty() || desk() {
        return;
    }
    let items: Vec<(String, bool)> = paths
        .iter()
        .filter_map(|p| p.file_name().map(|n| (n.to_string_lossy().into_owned(), p.is_dir())))
        .collect();
    if items.is_empty() {
        return;
    }
    let existing: std::collections::HashSet<String> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_lowercase())
        .collect();
    let owner = GetAncestor(h, GA_ROOT);
    let inst = GetModuleHandleW(ptr::null());
    let class = w("RxBatchRename");
    RegisterClassW(&WNDCLASSW {
        lpfnWndProc: Some(proc),
        hInstance: inst,
        lpszClassName: class.as_ptr(),
        hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
        hbrBackground: CreateSolidBrush(ui::listbg()) as _,
        ..std::mem::zeroed()
    });
    let (style, ex) = (WS_POPUP | WS_CAPTION | WS_SYSMENU, WS_EX_DLGMODALFRAME);
    let mut r = RECT { left: 0, top: 0, right: sc(580), bottom: sc(620) };
    AdjustWindowRectEx(&mut r, style, 0, ex);
    let (ww, wh) = (r.right - r.left, r.bottom - r.top);
    let mut or: RECT = std::mem::zeroed();
    GetWindowRect(owner, &mut or);
    let (x, y) = ((or.left + or.right - ww) / 2, (or.top + or.bottom - wh) / 2);
    let title = tf!("Групповое переименование ({})", "Batch rename ({})", ja: "一括名前変更 ({})", pt: "Renomear em lote ({})", zh: "批量重命名 ({})", es: "Renombrar en lote ({})", de: "Stapel-Umbenennung ({})", fr: "Renommage par lot ({})", tr: "Toplu yeniden adlandırma ({})", tw: "批次重新命名 ({})", ko: "일괄 이름 바꾸기 ({})", items.len());
    let win = CreateWindowExW(ex, class.as_ptr(), w(&title).as_ptr(), style, x, y, ww, wh, owner, ptr::null_mut(), inst, ptr::null());
    if win.is_null() {
        return;
    }
    let font = ui::font(14, 400, ui_face());
    let (m, lw) = (sc(16), sc(150));
    let field_w = sc(580) - m * 2 - lw;
    let rows: [(usize, &str, &str); 7] = [
        (ID_TEMPLATE, t!("Шаблон", "Template", ja: "テンプレート", pt: "Modelo", zh: "模板", es: "Plantilla", de: "Vorlage", fr: "Modèle", tr: "Şablon", tw: "範本", ko: "템플릿"), ""),
        (ID_PREFIX, t!("Префикс", "Prefix", ja: "接頭辞", pt: "Prefixo", zh: "前缀", es: "Prefijo", de: "Präfix", fr: "Préfixe", tr: "Önek", tw: "前綴", ko: "접두사"), ""),
        (ID_SUFFIX, t!("Суффикс", "Suffix", ja: "接尾辞", pt: "Sufixo", zh: "后缀", es: "Sufijo", de: "Suffix", fr: "Suffixe", tr: "Sonek", tw: "後綴", ko: "접미사"), ""),
        (ID_FIND, t!("Найти", "Find", ja: "検索", pt: "Localizar", zh: "查找", es: "Buscar", de: "Suchen", fr: "Rechercher", tr: "Bul", tw: "尋找", ko: "찾기"), ""),
        (ID_REPLACE, t!("Заменить на", "Replace with", ja: "置換", pt: "Substituir por", zh: "替换为", es: "Reemplazar con", de: "Ersetzen durch", fr: "Remplacer par", tr: "Şununla değiştir", tw: "取代為", ko: "바꿀 내용"), ""),
        (ID_START, t!("Номер с", "Number from", ja: "開始番号", pt: "Número a partir de", zh: "起始编号", es: "Número desde", de: "Nummer ab", fr: "Numéro à partir de", tr: "Başlangıç numarası", tw: "起始編號", ko: "시작 번호"), "1"),
        (ID_DIGITS, t!("Цифр", "Digits", ja: "桁数", pt: "Dígitos", zh: "位数", es: "Dígitos", de: "Stellen", fr: "Chiffres", tr: "Basamak", tw: "位數", ko: "자릿수"), "3"),
    ];
    let mut edits = [ptr::null_mut(); 7];
    let mut y = m;
    for (i, (id, lbl, initial)) in rows.iter().enumerate() {
        label(win, inst, font, lbl, m, y + sc(3), lw);
        edits[i] = edit(win, inst, font, *id, m + lw, y, field_w, initial);
        y += sc(34);
    }
    label(win, inst, font, t!("{name} имя, {ext} расширение, {n} номер; пустой шаблон — правила ниже", "{name} name, {ext} extension, {n} number; an empty template uses the rules below", ja: "{name} 名前、{ext} 拡張子、{n} 番号。空なら下の規則", pt: "{name} nome, {ext} extensão, {n} número; modelo vazio usa as regras abaixo", zh: "{name} 名称，{ext} 扩展名，{n} 编号；模板为空时使用下方规则", es: "{name} nombre, {ext} extensión, {n} número; plantilla vacía usa las reglas de abajo", de: "{name} Name, {ext} Erweiterung, {n} Nummer; leere Vorlage nutzt die Regeln unten", fr: "{name} nom, {ext} extension, {n} numéro ; modèle vide = règles ci-dessous", tr: "{name} ad, {ext} uzantı, {n} numara; boş şablon aşağıdaki kuralları kullanır", tw: "{name} 名稱，{ext} 副檔名，{n} 編號；範本為空時使用下方規則", ko: "{name} 이름, {ext} 확장자, {n} 번호; 빈 템플릿은 아래 규칙 사용"), m, y, sc(580) - m * 2);
    y += sc(28);
    let number = CreateWindowExW(0, w("BUTTON").as_ptr(), w(t!("Добавлять номер", "Add sequence number", ja: "連番を付ける", pt: "Adicionar número sequencial", zh: "添加序号", es: "Añadir número secuencial", de: "Laufende Nummer hinzufügen", fr: "Ajouter un numéro", tr: "Sıra numarası ekle", tw: "添加序號", ko: "일련번호 추가")).as_ptr(), WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX as u32, m, y, sc(300), sc(24), win, ID_NUMBER as _, inst, ptr::null());
    SendMessageW(number, WM_SETFONT, font as usize, 1);
    y += sc(34);
    let preview = CreateWindowExW(
        WS_EX_CLIENTEDGE,
        w("EDIT").as_ptr(),
        ptr::null(),
        WS_CHILD | WS_VISIBLE | WS_VSCROLL | ES_MULTILINE as u32 | ES_READONLY as u32 | ES_AUTOVSCROLL as u32,
        m,
        y,
        sc(580) - m * 2,
        sc(620) - y - sc(64),
        win,
        ptr::null_mut(),
        inst,
        ptr::null(),
    );
    SendMessageW(preview, WM_SETFONT, font as usize, 1);
    let by = sc(620) - sc(48);
    let apply = CreateWindowExW(0, w("BUTTON").as_ptr(), w(t!("Переименовать", "Rename", ja: "名前を変更", pt: "Renomear", zh: "重命名", es: "Renombrar", de: "Umbenennen", fr: "Renommer", tr: "Yeniden adlandır", tw: "重新命名", ko: "이름 바꾸기")).as_ptr(), WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_DEFPUSHBUTTON as u32, sc(580) - m - sc(220), by, sc(110), sc(32), win, ID_APPLY as _, inst, ptr::null());
    SendMessageW(apply, WM_SETFONT, font as usize, 1);
    let cancel = CreateWindowExW(0, w("BUTTON").as_ptr(), w(t!("Отмена", "Cancel", ja: "キャンセル", pt: "Cancelar", zh: "取消", es: "Cancelar", de: "Abbrechen", fr: "Annuler", tr: "İptal", tw: "取消", ko: "취소")).as_ptr(), WS_CHILD | WS_VISIBLE | WS_TABSTOP, sc(580) - m - sc(100), by, sc(100), sc(32), win, ID_CANCEL as _, inst, ptr::null());
    SendMessageW(cancel, WM_SETFONT, font as usize, 1);
    BATCH.set(Some(Batch {
        dir: dir.to_path_buf(),
        items,
        existing,
        edits,
        number,
        preview,
        apply,
        font,
        brush: CreateSolidBrush(ui::listbg()) as isize,
        done: false,
        applied: false,
    }));
    ui::dark_title(win);
    refresh_preview();
    EnableWindow(owner, 0);
    ShowWindow(win, SW_SHOW);
    SetForegroundWindow(win);
    SetFocus(edits[0]);
    let mut msg: MSG = std::mem::zeroed();
    while !BATCH.with_borrow(|b| b.as_ref().is_none_or(|b| b.done)) {
        let got = GetMessageW(&mut msg, ptr::null_mut(), 0, 0);
        if got <= 0 {
            if got == 0 {
                PostQuitMessage(msg.wParam as i32);
            }
            break;
        }
        if IsDialogMessageW(win, &msg) == 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    // read the fields before the window (and its edits) go away
    let captured = BATCH.with_borrow(|slot| slot.as_ref().map(opts_of));
    EnableWindow(owner, 1);
    DestroyWindow(win);
    SetForegroundWindow(owner);
    let Some(b) = BATCH.take() else { return };
    let (applied, dir, items, existing) = (b.applied, b.dir.clone(), b.items.clone(), b.existing.clone());
    let Some(opts) = captured else { return };
    DeleteObject(b.brush as _);
    DeleteObject(b.font as _);
    if !applied {
        return;
    }
    let plan = fase6::plan_rename(&items, &existing, &opts);
    if plan.iter().any(|p| p.blocking()) {
        return; // the folder changed under the dialog: the preview no longer holds, do nothing
    }
    let (done, errors) = execute(&dir, &plan);
    if !done.is_empty() {
        record(UndoAction::Move(done.clone())); // one Ctrl+Z for the whole batch
    }
    reload(h);
    let new_paths: Vec<PathBuf> = done.iter().map(|(_, n)| n.clone()).collect();
    select_paths(&new_paths);
    if !errors.is_empty() {
        warn(h, &tf!("Не переименовано:\n{}", "Could not rename:\n{}", ja: "名前を変更できませんでした:\n{}", pt: "Não foi possível renomear:\n{}", zh: "无法重命名：\n{}", es: "No se pudo renombrar:\n{}", de: "Konnte nicht umbenennen:\n{}", fr: "Impossible de renommer :\n{}", tr: "Yeniden adlandırılamadı:\n{}", tw: "無法重新命名：\n{}", ko: "이름을 바꿀 수 없습니다:\n{}", errors.join("\n")));
    }
}
