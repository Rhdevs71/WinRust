//! Personalization: the WinRust look (a gallery of styles, own colours, the bar) over the files in %ProgramData%\WinRust
//! that every WinRust program reads. The bar creates most of them elevated; it lets users write them (topbar/src/shared.rs),
//! an older bar does not, and then a change is refused with a note.
use super::*;
use winrust_common::style::{self as st, ALL, AUTOHIDES, ICON_SIZES, OPACITIES, PALS, SIDES};
use winrust_common::{live_wallpaper::Slideshow, theme_file, wallpaper};

/// The gallery: GALLERY_COLS cards a line, each line two rows tall.
pub(super) const GALLERY_COLS: usize = 4;
pub(super) const GALLERY_SLOTS: u8 = (ALL.len().div_ceil(GALLERY_COLS) * 2) as u8;
pub(super) const SWATCHES: usize = 7;

pub(super) fn write_denied_note() {
    note(t!("Этот параметр пока закрыт для записи: обновите и перезапустите панель задач WinRust.", "This setting cannot be written yet: update and restart the WinRust taskbar.", ja: "この設定はまだ書き込めません。WinRust タスクバーを更新して再起動してください。", pt: "Ainda não é possível gravar: atualize e reinicie a barra WinRust.", zh: "暂时无法写入：请更新并重启 WinRust 任务栏。", es: "Aún no se puede guardar: actualiza y reinicia la barra de WinRust.", de: "Noch nicht beschreibbar: WinRust-Taskleiste aktualisieren und neu starten.", fr: "Écriture impossible : mettez à jour et relancez la barre WinRust.", tr: "Henüz yazılamıyor: WinRust çubuğunu güncelleyip yeniden başlatın.", tw: "暫時無法寫入：請更新並重新啟動 WinRust 工作列。", ko: "아직 쓸 수 없습니다. WinRust 작업 표시줄을 업데이트하고 다시 시작하세요.").to_string());
}

/// The icons' variant and the rows of the bar's settings, `Op::Look(N)`.
pub(super) fn bar_rows() -> Vec<Row> {
    fn row(label: &str, value: fn() -> String, id: u8) -> Row {
        Row::Cycle(label.into(), value(), Op::Look(id))
    }
    vec![
        row(t!("Значки программ", "App icons", ja: "アプリのアイコン", pt: "Ícones dos aplicativos", zh: "应用图标", es: "Iconos de las apps", de: "App-Symbole", fr: "Icônes des applications", tr: "Uygulama simgeleri", tw: "應用程式圖示", ko: "앱 아이콘"), value::<7>, 7),
        Row::Header(t!("Панель задач WinRust", "WinRust taskbar", ja: "WinRust タスクバー", pt: "Barra de tarefas WinRust", zh: "WinRust 任务栏", es: "Barra de WinRust", de: "WinRust-Taskleiste", fr: "Barre WinRust", tr: "WinRust görev çubuğu", tw: "WinRust 工作列", ko: "WinRust 작업 표시줄").into()),
        row(t!("Положение", "Position", ja: "位置", pt: "Posição", zh: "位置", es: "Posición", tr: "Konum", tw: "位置", ko: "위치"), value::<0>, 0),
        row(t!("Прятать панель, пока она не нужна", "Hide the bar until needed", ja: "必要なときだけバーを表示", pt: "Esconder a barra até ser necessária", zh: "不用时隐藏任务栏", es: "Ocultar la barra hasta que haga falta", de: "Leiste ausblenden, bis sie gebraucht wird", fr: "Masquer la barre jusqu’à ce qu’elle soit nécessaire", tr: "Gerekene kadar çubuğu gizle", tw: "不使用時自動隱藏工作列", ko: "필요할 때까지 작업 표시줄 숨기기"), value::<1>, 1),
        row(t!("Размер панели", "Bar size", ja: "バーのサイズ", pt: "Tamanho da barra", zh: "任务栏大小", es: "Tamaño de la barra", de: "Größe der Leiste", fr: "Taille de la barre", tr: "Çubuk boyutu", tw: "工作列大小", ko: "작업 표시줄 크기"), value::<2>, 2),
        row(t!("Размер значков", "Icon size", ja: "アイコンのサイズ", pt: "Tamanho dos ícones", zh: "图标大小", es: "Tamaño de los iconos", de: "Symbolgröße", fr: "Taille des icônes", tr: "Simge boyutu", tw: "圖示大小", ko: "아이콘 크기"), value::<3>, 3),
        row(t!("Непрозрачность панели", "Bar opacity", ja: "バーの不透明度", pt: "Opacidade da barra", zh: "任务栏不透明度", es: "Opacidad de la barra", de: "Deckkraft der Leiste", fr: "Opacité de la barre", tr: "Çubuk opaklığı", tw: "工作列不透明度", ko: "작업 표시줄 불투명도"), value::<4>, 4),
        row(t!("Кнопки программ", "App buttons", ja: "アプリのボタン", pt: "Botões dos aplicativos", zh: "应用按钮", es: "Botones de las apps", de: "App-Schaltflächen", fr: "Boutons des applications", tr: "Uygulama düğmeleri", tw: "應用程式按鈕", ko: "앱 버튼"), value::<5>, 5),
        row(t!("Кнопка Пуск", "Start button", ja: "スタート ボタン", pt: "Botão Iniciar", zh: "开始按钮", es: "Botón Inicio", de: "Start-Schaltfläche", fr: "Bouton Démarrer", tr: "Başlat düğmesi", tw: "「開始」按鈕", ko: "시작 버튼"), value::<6>, 6),
    ]
}

fn value<const N: u8>() -> String {
    let (mut list, cur) = choices(N);
    cur.filter(|&i| i < list.len()).map(|i| list.swap_remove(i)).unwrap_or_default()
}

/// The values of bar setting `id` and the current one.
pub(super) fn choices(id: u8) -> (Vec<String>, Option<usize>) {
    let off = || t!("Нет", "Off", ja: "オフ", pt: "Não", zh: "关闭", es: "No", de: "Aus", fr: "Non", tr: "Kapalı", tw: "關閉", ko: "끔").to_string();
    let always = || t!("Всегда", "Always", ja: "常に", pt: "Sempre", zh: "始终", es: "Siempre", de: "Immer", fr: "Toujours", tr: "Her zaman", tw: "一律", ko: "항상").to_string();
    let pct = |v: &[u8]| v.iter().map(|v| format!("{v} %")).collect::<Vec<_>>();
    match id {
        0 => (vec![
            t!("Снизу", "Bottom", ja: "下", pt: "Embaixo", zh: "底部", es: "Abajo", de: "Unten", fr: "Bas", tr: "Alt", tw: "底部", ko: "아래").into(),
            t!("Сверху", "Top", ja: "上", pt: "Em cima", zh: "顶部", es: "Arriba", de: "Oben", fr: "Haut", tr: "Üst", tw: "頂端", ko: "위").into(),
            t!("Слева", "Left", ja: "左", pt: "Esquerda", zh: "左侧", es: "Izquierda", de: "Links", fr: "Gauche", tr: "Sol", tw: "左側", ko: "왼쪽").into(),
            t!("Справа", "Right", ja: "右", pt: "Direita", zh: "右侧", es: "Derecha", de: "Rechts", fr: "Droite", tr: "Sağ", tw: "右側", ko: "오른쪽").into(),
        ], SIDES.iter().position(|&s| s == st::side())),
        1 => (vec![off(), t!("Под окном", "Under windows", ja: "重なる時", pt: "Sob janelas", zh: "被遮挡时", es: "Bajo ventanas", de: "Bei Fenstern", fr: "Sous fenêtre", tr: "Pencerede", tw: "被遮擋時", ko: "창에 가릴 때").into(), always()], AUTOHIDES.iter().position(|&h| h == st::autohide_mode())),
        2 => (vec![
            t!("Маленькая", "Small", ja: "小", pt: "Pequena", zh: "小", es: "Pequeña", de: "Klein", fr: "Petit", tr: "Küçük", tw: "小", ko: "작게").into(),
            t!("Обычная", "Normal", ja: "通常", pt: "Normal", zh: "正常", tw: "標準", ko: "보통").into(),
            t!("Большая", "Large", ja: "大", pt: "Grande", zh: "大", es: "Grande", de: "Groß", fr: "Grand", tr: "Büyük", tw: "大", ko: "크게").into(),
        ], Some(st::bar_size() as usize)),
        3 => (pct(&ICON_SIZES), ICON_SIZES.iter().position(|&v| v == st::icon_size())),
        4 => (pct(&OPACITIES), OPACITIES.iter().position(|&v| v == st::bar_opacity())),
        5 => (vec![t!("По центру", "Centered", ja: "中央", pt: "No centro", zh: "居中", es: "Al centro", de: "Zentriert", fr: "Au centre", tr: "Ortada", tw: "置中", ko: "가운데").into(), t!("Слева", "Left", ja: "左", pt: "Esquerda", zh: "左侧", es: "Izquierda", de: "Links", fr: "Gauche", tr: "Sol", tw: "左側", ko: "왼쪽").into()], Some(st::align_left() as usize)),
        7 => (vec![
            t!("Плоские", "Flat", ja: "フラット", pt: "Planos", zh: "扁平", es: "Planos", de: "Flach", fr: "Plats", tr: "Düz", tw: "扁平", ko: "플랫").into(),
            t!("Стекло", "Glass", ja: "ガラス", pt: "Vidro", zh: "玻璃", es: "Cristal", de: "Glas", fr: "Verre", tr: "Cam", tw: "玻璃", ko: "유리").into(),
            t!("Грани", "Bevel", ja: "面取り", pt: "Chanfro", zh: "斜角", es: "Bisel", de: "Fase", fr: "Biseau", tr: "Pah", tw: "斜角", ko: "베벨").into(),
        ], Some(winrust_common::icons::variant() as usize)),
        8 => theme_choices(),
        9 => (RADII.iter().map(|v| format!("{v} px")).collect(), RADII.iter().position(|&v| v == st::corner_radius())),
        11 => (vec![
            t!("Заполнение", "Fill", ja: "画面に合わせる", pt: "Preencher", zh: "填充", tw: "填滿", ko: "채우기").into(),
            t!("Целиком", "Fit", ja: "全体を表示", pt: "Ajustar", zh: "适应", tw: "符合", ko: "맞춤").into(),
            t!("Растянуть", "Stretch", ja: "引き伸ばす", pt: "Esticar", zh: "拉伸", tw: "延展", ko: "늘이기").into(),
            t!("Замостить", "Tile", ja: "並べて表示", pt: "Lado a lado", zh: "平铺", tw: "並排", ko: "바둑판식").into(),
            t!("По центру", "Center", ja: "中央", pt: "No centro", zh: "居中", tw: "置中", ko: "가운데").into(),
            t!("На все экраны", "Span", ja: "全画面に広げる", pt: "Expandir", zh: "跨屏", tw: "跨螢幕", ko: "스팬").into(),
        ], wallpaper::FITS.iter().position(|&f| f == wallpaper::fit())),
        12 => {
            let n = monitor_count();
            let mut names = vec![t!("Все экраны", "All displays", ja: "すべてのディスプレイ", pt: "Todas as telas", zh: "所有显示器", tw: "所有顯示器", ko: "모든 디스플레이").to_string()];
            names.extend((1..=n).map(|i| i.to_string()));
            (names, Some(WP_SCREEN.with(|c| c.get()).min(n)))
        }
        13 => (winrust_common::live_wallpaper::SLIDESHOW_INTERVALS.iter().map(|s| interval_text(*s)).collect(),
               winrust_common::live_wallpaper::SLIDESHOW_INTERVALS.iter().position(|&s| s == slideshow_interval())),
        _ => (vec![t!("Вместе с программами", "With the apps", ja: "アプリと一緒", pt: "Com os aplicativos", zh: "与应用在一起", es: "Con las apps", de: "Bei den Apps", fr: "Avec les applications", tr: "Uygulamalarla", tw: "與應用程式一起", ko: "앱과 함께").into(), t!("В самом углу", "In the corner", ja: "隅に配置", pt: "No canto", zh: "放在角落", es: "En la esquina", de: "In der Ecke", fr: "Dans le coin", tr: "Köşede", tw: "放在角落", ko: "모서리").into()], Some(st::start_left() as usize)),
    }
}

pub(super) fn choose(id: u8, i: usize) {
    let res = match id {
        0 => SIDES.get(i).copied().map_or(Ok(()), st::try_set_side),
        1 => AUTOHIDES.get(i).copied().map_or(Ok(()), st::try_set_autohide_mode),
        2 => if i < 3 { st::try_set_bar_size(i as u8) } else { Ok(()) },
        3 => ICON_SIZES.get(i).copied().map_or(Ok(()), st::try_set_icon_size),
        4 => OPACITIES.get(i).copied().map_or(Ok(()), st::try_set_bar_opacity),
        5 => if i < 2 { st::try_set_align_left(i == 1) } else { Ok(()) },
        6 => if i < 2 { st::try_set_start_left(i == 1) } else { Ok(()) },
        7 => if i < 3 { winrust_common::icons::try_set_variant(i as u8) } else { Ok(()) },
        8 => choose_theme(i),
        9 => RADII.get(i).copied().map_or(Ok(()), set_radius),
        11 => wallpaper::FITS.get(i).copied().map_or(Ok(()), |f| if set_fit_isolated(f) { Ok(()) } else { Err(std::io::ErrorKind::PermissionDenied.into()) }),
        12 => { WP_SCREEN.with(|c| c.set(i)); Ok(()) }
        13 => winrust_common::live_wallpaper::SLIDESHOW_INTERVALS.get(i).copied().map_or(Ok(()), set_slideshow_interval),
        _ => return,
    };
    // read back: a write Windows accepted but did not keep (write-only ACL,
    // a racing topbar) must not flip the row as if it saved
    let kept = res.is_ok() && (id == 12 || choices(id).1 == Some(i));
    if !kept {
        write_denied_note();
    } else {
        refresh_snapshot();
        st::broadcast();
    }
}

/// The column of `n` under `x` in a band from `left` to `right`.
pub(super) fn column(x: i32, left: i32, right: i32, n: usize) -> Option<usize> {
    (x >= left && x < right).then(|| ((x - left) as i64 * n as i64 / (right - left) as i64) as usize)
}

/// A click on the gallery's row `slot`.
pub(super) fn pick_style(x: i32, left: i32, right: i32, slot: u8) {
    let card = column(x, left, right, GALLERY_COLS).map(|c| slot as usize / 2 * GALLERY_COLS + c);
    if let Some(&s) = card.and_then(|i| ALL.get(i)) {
        if st::try_set_style(s).is_err() || st::style() != s {
            write_denied_note();
        } else {
            refresh_snapshot();
        }
    }
}

/// A click on a colour circle: Windows' colour dialog, starting at the colour shown.
pub(super) unsafe fn pick_color(hwnd: HWND, x: i32, left: i32, right: i32) {
    use windows_sys::Win32::UI::Controls::Dialogs::{CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW, ChooseColorW};
    let Some(i) = column(x, left, right, SWATCHES) else { return };
    if !st::is_writable("colors.txt") {
        write_denied_note();
        return;
    }
    let mut own = [0x00FF_FFFFu32; 16];
    let mut cc: CHOOSECOLORW = unsafe { std::mem::zeroed() };
    cc.lStructSize = size_of::<CHOOSECOLORW>() as u32;
    cc.hwndOwner = hwnd;
    cc.rgbResult = shown().get(i).copied().unwrap_or(0);
    cc.lpCustColors = own.as_mut_ptr();
    cc.Flags = CC_RGBINIT | CC_FULLOPEN;
    if unsafe { ChooseColorW(&mut cc) } != 0 {
        if st::try_set_custom_color(i, Some(cc.rgbResult)).is_err() || st::custom_colors().and_then(|c| c.get(i).copied()) != Some(cc.rgbResult) {
            write_denied_note();
        } else {
            refresh_snapshot();
        }
    }
}

pub(super) fn reset_colors() {
    if st::try_reset_custom().is_err() || st::custom_colors().is_some() || st::bar_opacity() != 100 {
        write_denied_note();
    } else {
        refresh_snapshot();
    }
}

fn shown() -> [u32; SWATCHES] {
    let p = st::pal();
    [p.bg, p.line, p.hover, p.active, p.accent, p.text, p.dim]
}

fn color_name(i: usize) -> &'static str {
    match i {
        0 => t!("Фон", "Background", ja: "背景", pt: "Fundo", zh: "背景", es: "Fondo", de: "Hintergrund", fr: "Arrière-plan", tr: "Arka plan", tw: "背景", ko: "배경"),
        1 => t!("Линии", "Lines", ja: "線", pt: "Linhas", zh: "线条", es: "Líneas", de: "Linien", fr: "Lignes", tr: "Çizgiler", tw: "線條", ko: "선"),
        2 => t!("Наведение", "Hover", ja: "ホバー", pt: "Passar o mouse", zh: "悬停", es: "Al pasar", fr: "Survol", tr: "Üzerinde", tw: "懸停", ko: "마우스 오버"),
        3 => t!("Нажатие", "Pressed", ja: "押下", pt: "Pressionado", zh: "按下", es: "Presionado", de: "Gedrückt", fr: "Enfoncé", tr: "Basılı", tw: "按下", ko: "눌림"),
        4 => t!("Акцент", "Accent", ja: "アクセント", pt: "Destaque", zh: "强调色", es: "Énfasis", de: "Akzent", fr: "Accent", tr: "Vurgu", tw: "強調色", ko: "강조색"),
        5 => t!("Текст", "Text", ja: "テキスト", pt: "Texto", zh: "文本", es: "Texto", fr: "Texte", tr: "Metin", tw: "文字", ko: "텍스트"),
        _ => t!("Подписи", "Captions", ja: "補助テキスト", pt: "Legendas", zh: "次要文本", es: "Secundario", de: "Nebentext", fr: "Secondaire", tr: "İkincil", tw: "次要文字", ko: "보조 텍스트"),
    }
}

/// One card of the gallery in `r`: a little screen in the style's own colours, its name under it, a ring around the current one.
pub(super) unsafe fn card(dc: HDC, r: RECT, i: usize, font: isize, t: &Theme, dpi: i32) {
    let Some(&s) = ALL.get(i) else { return };
    let Some(pal) = PALS.get(i) else { return };
    let current = snapshot().map(|snap| snap.style);
    let p = |v: i32| (v as f64 * (dpi as f64 / 96.0)) as i32;
    let corner = |v: i32| if s.square() { 0 } else { p(v) * 2 };
    let inset = |r: RECT, d: i32| RECT { left: r.left + d, top: r.top + d, right: r.right - d, bottom: r.bottom - d };
    let view = RECT { left: r.left + p(8), top: r.top + p(8), right: r.right - p(8), bottom: r.top + p(76) };
    unsafe {
        if current == Some(s) {
            draw::shape(dc, inset(view, -p(3)), t.accent, corner(11));
            draw::shape(dc, inset(view, -p(1)), t.card, corner(9));
        }
        draw::shape(dc, view, pal.bg, corner(8));
        let line = |top: i32, w: i32, h: i32, c: u32| draw::shape(dc, RECT { left: view.left + p(10), top: view.top + p(top), right: view.left + p(10) + w, bottom: view.top + p(top + h) }, c, corner(2));
        let w = view.right - view.left - p(20);
        line(10, w * 2 / 3, 6, pal.text);
        line(22, w / 2, 4, pal.dim);
        line(33, w, 8, pal.hover);
        // the bar at the bottom with its buttons
        let bar = RECT { left: view.left + p(5), top: view.bottom - p(17), right: view.right - p(5), bottom: view.bottom - p(5) };
        draw::shape(dc, bar, pal.active, corner(5));
        for (k, c) in [pal.accent, pal.text, pal.dim, pal.line].into_iter().enumerate() {
            let x = (bar.left + bar.right) / 2 - p(22) + p(12) * k as i32;
            draw::shape(dc, RECT { left: x, top: bar.top + p(3), right: x + p(7), bottom: bar.bottom - p(2) }, c, corner(3));
        }
        let name = RECT { left: r.left, top: view.bottom + p(4), right: r.right, bottom: r.bottom };
        draw::text(dc, font, s.title(), name, if current == Some(s) { t.fg } else { t.dim }, DT_CENTER);
    }
}

/// The colour circles, a ring around the user's own ones.
pub(super) unsafe fn swatches(dc: HDC, r: RECT, font: isize, t: &Theme, dpi: i32) {
    let p = |v: i32| (v as f64 * (dpi as f64 / 96.0)) as i32;
    let snap = snapshot();
    let mine = snap.as_ref().map_or([u32::MAX; SWATCHES], |snap| snap.custom);
    let colors = snap.as_ref().map_or([t.bg, t.sep, t.hover, t.accent, t.accent, t.fg, t.dim], |snap| snap.shown);
    let step = (r.right - r.left) / SWATCHES as i32;
    for (i, c) in colors.into_iter().enumerate() {
        let cx = r.left + step * i as i32 + step / 2;
        let dot = |d: i32| RECT { left: cx - p(d), top: r.top + p(36 - d), right: cx + p(d), bottom: r.top + p(36 + d) };
        unsafe {
            draw::shape(dc, dot(21), if mine[i] != u32::MAX { t.accent } else { t.sep }, p(42));
            draw::shape(dc, dot(19), t.card, p(38));
            draw::shape(dc, dot(16), c, p(32));
            draw::text(dc, font, color_name(i), RECT { left: cx - step / 2, top: r.top + p(64), right: cx + step / 2, bottom: r.top + p(90) }, t.dim, DT_CENTER);
        }
    }
}

pub(super) const RADII: [u8; 7] = [0, 4, 8, 12, 16, 20, 24];

thread_local! { static WP_SCREEN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) } } // 0 = every display

// Row values are read on every paint; the theme list, the display count and the slideshow file are not:
// they are cached for a second and dropped at once when this window changes them.
thread_local! {
    static THEME_CACHE: std::cell::RefCell<Option<(u64, Vec<String>, usize)>> = const { std::cell::RefCell::new(None) };
    static SLIDESHOW_CACHE: std::cell::Cell<(u64, u32)> = const { std::cell::Cell::new((0, 0)) };
}

/// Everything paint needs from disk for this page, read outside paint and
/// only looked up inside it: the theme gallery, the colour circles, the
/// editor preview and which style is current. A hover animation repaints at
/// the display's rate; none of these may touch a file, a folder or COM there.
pub(super) struct Snapshot {
    themes: Vec<(String, theme_file::ThemeFile)>,
    active_id: Option<String>,
    custom: [u32; SWATCHES],
    shown: [u32; SWATCHES],
    style: st::Style,
    pal: st::Pal,
    preview_name: String,
    radius: u8,
    opacity: u8,
}

thread_local! {
    static SNAPSHOT: std::cell::RefCell<Option<std::rc::Rc<Snapshot>>> = const { std::cell::RefCell::new(None) };
}

fn snapshot() -> Option<std::rc::Rc<Snapshot>> {
    SNAPSHOT.with_borrow(|snap| snap.clone())
}

/// Reads the snapshot from disk. The Personalization background read calls
/// this and posts the result with its stage; the window only installs it.
pub(super) fn build_snapshot() -> Snapshot {
    let themes: Vec<_> = theme_file::all_themes().into_iter().take(512).collect();
    Snapshot {
        active_id: theme_file::active_id(),
        custom: st::custom_colors().unwrap_or([u32::MAX; SWATCHES]),
        shown: shown(),
        style: st::style(),
        pal: *st::pal(),
        preview_name: theme_file::active().map_or_else(|| st::style().title().to_string(), |th| th.name),
        radius: st::corner_radius(),
        opacity: st::bar_opacity(),
        themes,
    }
}

pub(super) fn install_snapshot(snap: Snapshot) {
    SNAPSHOT.with_borrow_mut(|slot| *slot = Some(std::rc::Rc::new(snap)));
}

/// Re-reads the snapshot after this window changes the look itself (a click,
/// never paint and never a stage landing: stages carry theirs).
pub(super) fn refresh_snapshot() {
    install_snapshot(build_snapshot());
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn theme_choices() -> (Vec<String>, Option<usize>) {
    THEME_CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if c.as_ref().is_none_or(|(at, _, _)| now_ms().saturating_sub(*at) > 1000) {
            let mut names = vec![t!("Без темы (только стиль)", "No theme (style only)", ja: "テーマなし（スタイルのみ）", pt: "Sem tema (só o estilo)", zh: "无主题（仅样式）", tw: "無佈景主題（僅樣式）", ko: "테마 없음(스타일만)").to_string()];
            let themes = theme_file::all_themes();
            names.extend(themes.iter().take(512).map(|(_, t)| if t.author.is_empty() { t.name.clone() } else { format!("{} · {}", t.name, t.author) }));
            let cur = theme_file::active_id().and_then(|id| themes.iter().position(|(i, _)| *i == id)).map_or(0, |i| i + 1);
            *c = Some((now_ms(), names, cur));
        }
        match c.as_ref() {
            Some((_, names, cur)) => (names.clone(), Some(*cur)),
            None => (Vec::new(), None),
        }
    })
}

fn forget_theme_cache() {
    THEME_CACHE.with(|c| *c.borrow_mut() = None);
}

/// The chosen picture display, for the background read of the page (see live.rs).
pub(super) fn wp_screen_index() -> usize {
    WP_SCREEN.with(|c| c.get())
}

pub(super) fn set_wp_screen_index(n: usize) {
    WP_SCREEN.with(|c| c.set(n));
}

/// Every short-lived cache of this module, dropped: the background read starts
/// from what is on disk now, not from a second ago on another thread. The
/// monitor ids keep their own age: they come from a helper (below), and
/// dropping them on every read would leave the row count at zero until the
/// next helper answer lands.
pub(super) fn forget_caches() {
    forget_theme_cache();
    SLIDESHOW_CACHE.with(|c| c.set((0, 0)));
}

/// The IDesktopWallpaper monitor ids, read by a helper copy of this exe
/// (`--wallpaper monitors`), never in this process: the shell's wallpaper
/// object faulting here took the whole Settings window with it while the
/// Personalization page was reading (run107, the same access violation on
/// every open). A helper that hangs or faults costs the per-display choice
/// until the next read, nothing else. The ids are cached; a stale cache
/// answers at once and refreshes behind it, and a changed answer re-reads
/// the page so the display row gains its choices.
static MONITOR_IDS: std::sync::Mutex<Option<(u64, Vec<String>)>> = std::sync::Mutex::new(None);
static MONITOR_BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn monitor_ids() -> Vec<String> {
    use std::sync::atomic::Ordering::Relaxed;
    let (ids, stale) = match MONITOR_IDS.lock() {
        Ok(c) => match c.as_ref() {
            Some((at, ids)) => (ids.clone(), now_ms().saturating_sub(*at) > 5000),
            None => (Vec::new(), true),
        },
        Err(_) => (Vec::new(), false),
    };
    if stale && !MONITOR_BUSY.swap(true, Relaxed) {
        let spawned = std::thread::Builder::new().name("wallpaper-monitors".into()).spawn(move || {
            if let Some(text) = wallpaper_helper(&["monitors"]) {
                let fresh: Vec<String> = text.lines().filter(|l| !l.is_empty()).take(64).map(str::to_string).collect();
                let changed = MONITOR_IDS.lock().map(|mut c| {
                    let changed = c.as_ref().is_none_or(|(_, old)| *old != fresh);
                    *c = Some((now_ms(), fresh));
                    changed
                }).unwrap_or(false);
                if changed {
                    let hwnd = MAIN.load(Relaxed) as HWND;
                    if !hwnd.is_null() {
                        unsafe { PostMessageW(hwnd, WM_REFRESH, 0, 0) };
                    }
                }
            }
            MONITOR_BUSY.store(false, Relaxed);
        });
        if spawned.is_err() {
            MONITOR_BUSY.store(false, Relaxed);
        }
    }
    ids
}

/// One helper run (`rust-settings.exe --wallpaper …`): its stdout, or None
/// when it hung (killed at 3 s), faulted in the shell object, or never
/// started. Every IDesktopWallpaper call this page needs goes through
/// here, so none of them can take the window down.
fn wallpaper_helper(args: &[&str]) -> Option<String> {
    use std::os::windows::process::CommandExt;
    let exe = std::env::current_exe().ok()?;
    let mut child = std::process::Command::new(exe)
        .arg("--wallpaper")
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .spawn()
        .ok()?;
    let mut out = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        use std::io::Read;
        let mut text = String::new();
        let _ = out.by_ref().take(64 * 1024).read_to_string(&mut text);
        let _ = tx.send(text);
    });
    match rx.recv_timeout(std::time::Duration::from_secs(3)) {
        Ok(text) => {
            let ok = child.wait().is_ok_and(|s| s.success());
            ok.then_some(text)
        }
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            None
        }
    }
}

/// The helper itself: the only place this page touches IDesktopWallpaper.
/// `monitors` prints one monitor id a line; `fit <name>` sets the picture
/// mode; `set <monitor|-> <path>` sets one display's picture (or every
/// display's for `-`). Exit 0 only when the shell object agreed.
pub(super) fn run_wallpaper_helper(args: &[String]) -> i32 {
    match args {
        [cmd] if cmd == "monitors" => {
            for id in wallpaper::monitor_ids() {
                println!("{id}");
            }
            0
        }
        [cmd, name] if cmd == "fit" => wallpaper::set_fit(wallpaper::Fit::parse(name)) as i32 ^ 1,
        [cmd, monitor, path] if cmd == "set" => {
            let monitor = (monitor != "-").then_some(monitor.as_str());
            wallpaper::set_for_monitor(monitor, std::path::Path::new(path)) as i32 ^ 1
        }
        _ => 2,
    }
}

/// The picture mode, set through the helper (registry + shell object there).
pub(super) fn set_fit_isolated(f: wallpaper::Fit) -> bool {
    wallpaper_helper(&["fit", f.name()]).is_some()
}

/// One display's picture through the helper; false when it refused or died.
pub(super) fn set_for_monitor_isolated(monitor: Option<&str>, path: &str) -> bool {
    wallpaper_helper(&["set", monitor.unwrap_or("-"), path]).is_some()
}

fn monitor_count() -> usize {
    monitor_ids().len()
}

fn slideshow_interval() -> u32 {
    let (at, v) = SLIDESHOW_CACHE.with(|c| c.get());
    if at == 0 || now_ms().saturating_sub(at) > 1000 {
        let v = Slideshow::load().interval_secs;
        SLIDESHOW_CACHE.with(|c| c.set((now_ms(), v)));
        v
    } else {
        v
    }
}

/// The display the wallpaper rows act on (None = all), as an IDesktopWallpaper monitor id.
pub(super) fn wallpaper_monitor() -> Option<String> {
    let n = WP_SCREEN.with(|c| c.get());
    if n == 0 { None } else { monitor_ids().into_iter().nth(n - 1) }
}

fn interval_text(secs: u32) -> String {
    match secs {
        s if s < 3600 => format!("{} min", s / 60),
        86400 => "1 day".into(),
        s => format!("{} h", s / 3600),
    }
}

/// Cards the gallery shows at most; the list under it reaches the rest.
pub(super) const THEME_GALLERY_MAX: usize = 24;

/// One theme card: a little screen in the theme's own colours, its name under it, a ring
/// around the active one. Card 0 is "no theme" (the plain style).
pub(super) unsafe fn theme_card(dc: HDC, r: RECT, i: usize, font: isize, t: &Theme, dpi: i32) {
    let p = |v: i32| (v as f64 * (dpi as f64 / 96.0)) as i32;
    // paint only looks in the snapshot; before the first stage lands the
    // skeleton shows a plain empty card, never a folder read
    let Some(snap) = snapshot() else {
        if i < THEME_GALLERY_MAX {
            let view = RECT { left: r.left + p(8), top: r.top + p(8), right: r.right - p(8), bottom: r.top + p(76) };
            unsafe { draw::shape(dc, view, t.card, p(16)) };
        }
        return;
    };
    if i > snap.themes.len() || i >= THEME_GALLERY_MAX {
        return;
    }
    let (pal, name, active) = if i == 0 {
        (snap.pal, t!("Без темы", "No theme", ja: "テーマなし", pt: "Sem tema", zh: "无主题", cs: "Bez motivu", es: "Sin tema", de: "Kein Design", fr: "Aucun thème", tr: "Tema yok", tw: "無佈景主題", ko: "테마 없음").to_string(), snap.active_id.is_none())
    } else {
        let Some((id, th)) = snap.themes.get(i - 1) else { return };
        let base = st::PALS[th.bar_style as usize % st::PALS.len()];
        (th.pal(&base), th.name.clone(), snap.active_id.as_deref() == Some(id.as_str()))
    };
    let inset = |r: RECT, d: i32| RECT { left: r.left + d, top: r.top + d, right: r.right - d, bottom: r.bottom - d };
    let view = RECT { left: r.left + p(8), top: r.top + p(8), right: r.right - p(8), bottom: r.top + p(76) };
    unsafe {
        if active {
            draw::shape(dc, inset(view, -p(3)), t.accent, p(22));
            draw::shape(dc, inset(view, -p(1)), t.card, p(18));
        }
        draw::shape(dc, view, pal.bg, p(16));
        let line = |top: i32, w: i32, h: i32, c: u32| draw::shape(dc, RECT { left: view.left + p(10), top: view.top + p(top), right: view.left + p(10) + w, bottom: view.top + p(top + h) }, c, p(4));
        let w = view.right - view.left - p(20);
        line(10, w * 2 / 3, 6, pal.text);
        line(22, w / 2, 4, pal.dim);
        line(33, w, 8, pal.hover);
        let bar = RECT { left: view.left + p(5), top: view.bottom - p(17), right: view.right - p(5), bottom: view.bottom - p(5) };
        draw::shape(dc, bar, pal.active, p(10));
        for (k, c) in [pal.accent, pal.text, pal.dim, pal.line].into_iter().enumerate() {
            let x = (bar.left + bar.right) / 2 - p(22) + p(12) * k as i32;
            draw::shape(dc, RECT { left: x, top: bar.top + p(3), right: x + p(7), bottom: bar.bottom - p(2) }, c, p(6));
        }
        let name_r = RECT { left: r.left, top: view.bottom + p(4), right: r.right, bottom: r.bottom };
        draw::text(dc, font, &name, name_r, if active { t.fg } else { t.dim }, DT_CENTER);
    }
}

/// A click on the theme gallery's row `slot`: apply that theme at once (card 0 clears it).
pub(super) fn pick_theme(x: i32, left: i32, right: i32, slot: u8) {
    let card = column(x, left, right, GALLERY_COLS).map(|c| slot as usize / 2 * GALLERY_COLS + c);
    let Some(i) = card.filter(|&i| i < THEME_GALLERY_MAX) else { return };
    forget_theme_cache();
    let res = if i == 0 {
        theme_file::clear_active()
    } else {
        match theme_file::all_themes().get(i - 1) {
            Some((id, t)) => theme_file::apply(id, t),
            None => return,
        }
    };
    let kept = res.is_ok() && if i == 0 { theme_file::active_id().is_none() } else { theme_file::active_id().is_some() };
    if !kept {
        write_denied_note();
    } else {
        refresh_snapshot();
    }
}

/// One-click export into Downloads; the note says the exact file, so it can be shared at once.
pub(super) fn export_theme_downloads() {
    let t = theme_file::active().unwrap_or_else(|| theme_file::current("My theme"));
    match theme_file::export_to_downloads(&t) {
        Ok(path) => note(tf!("Тема сохранена: {}", "Theme saved: {}", ja: "テーマを保存しました：{}", pt: "Tema salvo: {}", zh: "主题已保存：{}", cs: "Motiv uložen: {}", es: "Tema guardado: {}", de: "Design gespeichert: {}", fr: "Thème enregistré : {}", tr: "Tema kaydedildi: {}", tw: "佈景主題已儲存：{}", ko: "테마 저장됨: {}", path.display())),
        Err(_) => write_denied_note(),
    }
}

/// The theme section of Personalization: pick a theme, preview it, tune it, keep it.
pub(super) fn theme_rows() -> Vec<Row> {
    fn cycle(label: &str, id: u8) -> Row {
        // the value is read live through choices(), like the bar rows
        Row::Cycle(label.into(), match id { 8 => value::<8>(), 9 => value::<9>(), _ => value::<4>() }, Op::Look(id))
    }
    // the gallery: one card per theme (plus "no theme"), a click applies it at once; the list
    // below stays for a long user collection the cards would flood
    let cards = (theme_file::all_themes().len().min(512) + 1).min(THEME_GALLERY_MAX);
    let mut rows = vec![
        Row::Header(t!("Темы", "Themes", ja: "テーマ", pt: "Temas", zh: "主题", cs: "Motivy", es: "Temas", de: "Designs", fr: "Thèmes", tr: "Temalar", tw: "佈景主題", ko: "테마").into()),
    ];
    rows.extend((0..(cards.div_ceil(GALLERY_COLS) * 2) as u8).map(Row::Themes));
    rows.extend([
        cycle(t!("Тема", "Theme", ja: "テーマ", pt: "Tema", zh: "主题", tw: "佈景主題", ko: "테마"), 8),
        Row::ThemePreview(0),
        Row::ThemePreview(1),
        cycle(t!("Скругление углов", "Corner rounding", ja: "角の丸み", pt: "Arredondamento dos cantos", zh: "圆角", cs: "Zaoblení rohů", es: "Redondeo de esquinas", de: "Eckenrundung", fr: "Arrondi des coins", tr: "Köşe yuvarlaklığı", tw: "圓角", ko: "모서리 둥글기"), 9),
        cycle(t!("Непрозрачность панели", "Bar opacity", ja: "バーの不透明度", pt: "Opacidade da barra", zh: "任务栏不透明度", cs: "Neprůhlednost panelu", es: "Opacidad de la barra", de: "Deckkraft der Leiste", fr: "Opacité de la barre", tr: "Çubuk opaklığı", tw: "工作列不透明度", ko: "작업 표시줄 불투명도"), 4),
        Row::Item(t!("Сохранить как свою тему…", "Save as my theme…", ja: "自分のテーマとして保存…", pt: "Salvar como meu tema…", zh: "另存为我的主题…", cs: "Uložit jako můj motiv…", es: "Guardar como mi tema…", de: "Als eigenes Design speichern …", fr: "Enregistrer comme mon thème…", tr: "Kendi temam olarak kaydet…", tw: "另存為我的佈景主題…", ko: "내 테마로 저장…").into(), String::new(), Cmd::SaveTheme),
        Row::Item(t!("Экспортировать в «Загрузки»", "Export to Downloads", ja: "ダウンロードにエクスポート", pt: "Exportar para Downloads", zh: "导出到下载", cs: "Exportovat do Stažených", es: "Exportar a Descargas", de: "In Downloads exportieren", fr: "Exporter dans Téléchargements", tr: "İndirilenler klasörüne aktar", tw: "匯出到下載", ko: "다운로드로 내보내기").into(), ".wrtheme".into(), Cmd::ExportThemeDownloads),
        Row::Item(t!("Экспортировать тему…", "Export theme…", ja: "テーマをエクスポート…", pt: "Exportar tema…", zh: "导出主题…", cs: "Exportovat motiv…", es: "Exportar tema…", de: "Design exportieren …", fr: "Exporter le thème…", tr: "Temayı aktar…", tw: "匯出佈景主題…", ko: "테마 내보내기…").into(), String::new(), Cmd::ExportTheme),
        Row::Item(t!("Импортировать тему…", "Import theme…", ja: "テーマをインポート…", pt: "Importar tema…", zh: "导入主题…", cs: "Importovat motiv…", es: "Importar tema…", de: "Design importieren …", fr: "Importer un thème…", tr: "Tema aktar…", tw: "匯入佈景主題…", ko: "테마 가져오기…").into(), String::new(), Cmd::ImportTheme),
        Row::Item(t!("Сбросить тему", "Reset theme", ja: "テーマをリセット", pt: "Redefinir tema", zh: "重置主题", cs: "Obnovit motiv", es: "Restablecer tema", de: "Design zurücksetzen", fr: "Réinitialiser le thème", tr: "Temayı sıfırla", tw: "重設佈景主題", ko: "테마 초기화").into(), String::new(), Cmd::ResetTheme),
    ]);
    rows
}

/// The wallpaper rows under the picture: mode, display, slideshow.
pub(super) fn wallpaper_rows() -> Vec<Row> {
    let sh = Slideshow::load();
    vec![
        Row::Cycle(t!("Размещение картинки", "Picture fit", ja: "画像の表示方法", pt: "Ajuste da imagem", zh: "图片契合度", tw: "圖片顯示方式", ko: "사진 맞춤").into(), value::<11>(), Op::Look(11)),
        Row::Cycle(t!("Экран картинки", "Picture display", ja: "画像のディスプレイ", pt: "Tela da imagem", zh: "图片显示器", tw: "圖片顯示器", ko: "사진 디스플레이").into(), value::<12>(), Op::Look(12)),
        Row::Item(t!("Слайд-шоу из папки…", "Slideshow from a folder…", ja: "フォルダーからスライドショー…", pt: "Apresentação de uma pasta…", zh: "从文件夹放映幻灯片…", tw: "從資料夾放映投影片…", ko: "폴더에서 슬라이드 쇼…").into(),
                  if sh.active() { sh.folder.clone() } else { String::new() }, Cmd::SlideshowFolder),
        Row::Cycle(t!("Интервал слайд-шоу", "Slideshow interval", ja: "スライドショーの間隔", pt: "Intervalo da apresentação", zh: "幻灯片间隔", tw: "投影片間隔", ko: "슬라이드 쇼 간격").into(), value::<13>(), Op::Look(13)),
        Row::Item(t!("Выключить слайд-шоу", "Turn slideshow off", ja: "スライドショーを停止", pt: "Desativar apresentação", zh: "关闭幻灯片", tw: "關閉投影片放映", ko: "슬라이드 쇼 끄기").into(), String::new(), Cmd::SlideshowOff),
    ]
}

fn choose_theme(i: usize) -> std::io::Result<()> {
    forget_theme_cache();
    if i == 0 {
        return theme_file::clear_active();
    }
    let themes = theme_file::all_themes();
    match themes.get(i - 1) {
        Some((id, t)) => theme_file::apply(id, t),
        None => Ok(()),
    }
}

/// The radius slider's step: written into the active user theme, else radius.txt.
fn set_radius(v: u8) -> std::io::Result<()> {
    if let (Some(id), Some(mut t)) = (theme_file::active_id(), theme_file::active()) {
        if let Some(stem) = id.strip_prefix("user:") {
            t.radius = v;
            theme_file::save_user(&t, Some(stem))?;
            return theme_file::apply(&id, &t);
        }
    }
    st::try_set_corner_radius(v)
}

pub(super) fn save_current_theme(name: &str) -> bool {
    forget_theme_cache();
    let t = theme_file::current(name);
    match theme_file::save_user(&t, None).and_then(|id| theme_file::apply(&id, &t)) {
        Ok(()) => true,
        Err(_) => { write_denied_note(); false }
    }
}

pub(super) fn reset_theme() {
    forget_theme_cache();
    if theme_file::clear_active().is_err() || st::try_reset_custom().is_err() {
        write_denied_note();
    } else {
        refresh_snapshot();
    }
}

/// Writes the active theme (or what is on screen) to a .wrtheme file the user picks.
pub(super) fn export_theme(hwnd: HWND) {
    use windows_sys::Win32::UI::Controls::Dialogs::{GetSaveFileNameW, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW};
    let t = theme_file::active().unwrap_or_else(|| theme_file::current("My theme"));
    let mut file = [0u16; 1024];
    let name: Vec<u16> = format!("{}.wrtheme", theme_file::slug(&t.name)).encode_utf16().take(file.len() - 1).collect();
    file[..name.len()].copy_from_slice(&name);
    let filter: Vec<u16> = "WinRust theme\0*.wrtheme\0\0".encode_utf16().collect();
    let ext: Vec<u16> = "wrtheme\0".encode_utf16().collect();
    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = size_of::<OPENFILENAMEW>() as u32;
    ofn.hwndOwner = hwnd;
    ofn.lpstrFilter = filter.as_ptr();
    ofn.lpstrFile = file.as_mut_ptr();
    ofn.nMaxFile = file.len() as u32;
    ofn.lpstrDefExt = ext.as_ptr();
    ofn.Flags = OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST;
    if unsafe { GetSaveFileNameW(&mut ofn) } != 0 {
        let path = String::from_utf16_lossy(&file[..file.iter().position(|&c| c == 0).unwrap_or(0)]);
        if theme_file::export_file(&t, std::path::Path::new(&path)).is_err() {
            write_denied_note();
        }
    }
}

/// Imports a .wrtheme file into the user's themes and applies it. True when the page must be read again.
pub(super) fn import_theme(hwnd: HWND) -> bool {
    forget_theme_cache();
    let Some(file) = sys::pick_file(hwnd, "WinRust theme\0*.wrtheme") else { return false };
    match theme_file::import_file(std::path::Path::new(&file)).and_then(|(id, t)| theme_file::apply(&id, &t)) {
        Ok(()) => true,
        Err(_) => { write_denied_note(); false }
    }
}

/// Starts (or moves) the folder slideshow and puts the picture that is due now on screen.
pub(super) fn set_slideshow_folder(folder: &str) {
    let mut sh = Slideshow::load();
    sh.folder = folder.into();
    if sh.save().is_err() || Slideshow::load().folder != folder {
        write_denied_note();
        return;
    }
    apply_slideshow_async(sh, true);
}

/// Enumerating the folder and setting the picture (COM, a settings
/// broadcast) happen off the window thread: the folder is the user's, and
/// can be a whole drive or a network share.
fn apply_slideshow_async(sh: Slideshow, stop_live: bool) {
    let screen = wp_screen_index();
    let spawned = std::thread::Builder::new().name("slideshow".into()).spawn(move || {
        set_wp_screen_index(screen);
        apply_slideshow(&sh);
        if stop_live {
            winrust_common::live_wallpaper::off(); // a still slideshow must not hide behind a video
        }
    });
    if spawned.is_err() {
        // no thread: the saved slideshow still starts at the next sign-in
        // through the player; the window does not freeze enumerating here
    }
}

pub(super) fn slideshow_off() {
    let mut sh = Slideshow::load();
    sh.folder.clear();
    if sh.save().is_err() || Slideshow::load().active() {
        write_denied_note();
    }
}

fn set_slideshow_interval(secs: u32) -> std::io::Result<()> {
    let mut sh = Slideshow::load();
    sh.interval_secs = secs;
    sh.save()?;
    SLIDESHOW_CACHE.with(|c| c.set((0, 0)));
    if sh.active() {
        apply_slideshow_async(sh, false);
    }
    Ok(())
}

fn apply_slideshow(sh: &Slideshow) {
    let mut images = winrust_common::live_wallpaper::slideshow_images(std::path::Path::new(&sh.folder));
    images.truncate(2000);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    if let Some(p) = sh.pick(&images, now) {
        let _ = sys::set_wallpaper_file(&p.to_string_lossy(), wallpaper_monitor().as_deref());
    }
}

/// The editor's mini preview: a little Start panel and bar in the colours on screen, with the theme's
/// corner radius and bar opacity, so a colour/radius/opacity change is visible before it is saved.
pub(super) unsafe fn theme_preview(dc: HDC, r: RECT, font: isize, t: &Theme, dpi: i32) {
    let p = |v: i32| (v as f64 * (dpi as f64 / 96.0)) as i32;
    let snap = snapshot();
    let pal = snap.as_ref().map_or(st::Pal { bg: t.bg, line: t.sep, hover: t.hover, active: t.accent, accent: t.accent, text: t.fg, dim: t.dim }, |snap| snap.pal);
    let rad = p(snap.as_ref().map_or(8, |snap| snap.radius) as i32) * 2;
    let view = RECT { left: r.left + p(16), top: r.top + p(8), right: r.right - p(16), bottom: r.top + p(96) };
    unsafe {
        draw::shape(dc, view, draw::mix(pal.bg, t.card, 0.35), rad.max(p(4)));
        // Start panel
        let panel = RECT { left: view.left + p(14), top: view.top + p(10), right: view.left + p(190), bottom: view.bottom - p(30) };
        draw::shape(dc, panel, pal.bg, rad);
        draw::shape(dc, RECT { left: panel.left + p(12), top: panel.top + p(10), right: panel.left + p(90), bottom: panel.top + p(16) }, pal.text, p(3));
        draw::shape(dc, RECT { left: panel.left + p(12), top: panel.top + p(22), right: panel.left + p(64), bottom: panel.top + p(27) }, pal.dim, p(3));
        for k in 0..4 {
            let x = panel.left + p(12) + p(26) * k;
            draw::shape(dc, RECT { left: x, top: panel.bottom - p(24), right: x + p(18), bottom: panel.bottom - p(8) }, if k == 0 { pal.accent } else { pal.hover }, rad.min(p(8)));
        }
        // the bar, at its opacity over the backdrop
        let bar_bg = draw::mix(t.card, pal.active, snap.as_ref().map_or(100, |snap| snap.opacity) as f32 / 100.0);
        let bar = RECT { left: view.left + p(10), top: view.bottom - p(24), right: view.right - p(10), bottom: view.bottom - p(8) };
        draw::shape(dc, bar, bar_bg, rad);
        for (k, c) in [pal.accent, pal.text, pal.dim].into_iter().enumerate() {
            let x = (bar.left + bar.right) / 2 - p(24) + p(18) * k as i32;
            draw::shape(dc, RECT { left: x, top: bar.top + p(3), right: x + p(11), bottom: bar.bottom - p(3) }, c, rad.min(p(6)));
        }
        let name = snap.as_ref().map_or_else(String::new, |snap| snap.preview_name.clone());
        draw::text(dc, font, &name, RECT { left: panel.right + p(16), top: view.top + p(12), right: view.right - p(12), bottom: view.top + p(34) }, t.fg, DT_LEFT);
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_and_gallery() {
        assert_eq!(column(0, 0, 400, 4), Some(0));
        assert_eq!(column(399, 0, 400, 4), Some(3));
        assert_eq!(column(400, 0, 400, 4), None);
        assert!(GALLERY_SLOTS as usize / 2 * GALLERY_COLS >= ALL.len());
        const { assert!(PALS.len() == ALL.len()) };
    }
}
