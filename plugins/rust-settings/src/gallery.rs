//! The real-photo wallpaper gallery on the Wallpaper page: 24 curated
//! Wikimedia Commons photographs (`winrust_common::wallpaper_gallery`),
//! independent of any theme. The theme printed on a card is a
//! recommendation only; a click downloads that one picture if needed
//! (hash-verified), paints it and pins it as the user's manual choice,
//! so no theme/profile apply overwrites it and no theme changes with it.
//!
//! Paint reads only the snapshot `rows()` built in the background stage
//! (thumbnail paths, which pictures are verified on disk, which one is
//! on the desktop): hashing 15 MB or touching the network in paint
//! would stall every hover frame.
use super::*;
use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
};
use winrust_common::wallpaper_gallery as wg;

/// Filter chip: 0 = Semua, 1..=9 a category, 10 = Koleksiku (downloaded).
static FILTER: AtomicUsize = AtomicUsize::new(0);
/// One download (single photo or the whole package) at a time.
static BUSY: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Default)]
struct Snap {
    thumbs: Vec<Option<std::path::PathBuf>>,
    /// Verified on disk, per PHOTOS index (the offline collection).
    have: Vec<bool>,
    /// The picture on the desktop now, lower-case path.
    current: String,
}

static SNAP: Mutex<Option<Snap>> = Mutex::new(None);

fn id_lang() -> bool {
    winrust_common::lang!() == winrust_common::Lang::Id
}

fn title(p: &wg::Photo) -> &'static str {
    if id_lang() { p.title } else { p.title_en }
}

fn chips() -> Vec<String> {
    let mut v: Vec<String> = if id_lang() {
        wg::CATEGORIES.iter().map(|s| s.to_string()).collect()
    } else {
        wg::CATEGORIES_EN.iter().map(|s| s.to_string()).collect()
    };
    v.push(t!("Моя коллекция", "My collection", ja: "マイコレクション", pt: "Minha coleção", zh: "我的收藏", cs: "Moje kolekce", es: "Mi colección", de: "Meine Sammlung", fr: "Ma collection", tr: "Koleksiyonum", tw: "我的收藏", ko: "내 컬렉션", id: "Koleksiku").into());
    v
}

pub(super) fn choices() -> (Vec<String>, Option<usize>) {
    (chips(), Some(FILTER.load(Relaxed).min(10)))
}

pub(super) fn choose(i: usize) {
    FILTER.store(i.min(10), Relaxed);
}

/// The photos the current chip shows, as PHOTOS indices.
fn shown(snap: &Snap) -> Vec<usize> {
    match FILTER.load(Relaxed) {
        0 => (0..wg::PHOTOS.len()).collect(),
        10 => (0..wg::PHOTOS.len()).filter(|&i| snap.have.get(i).copied().unwrap_or(false)).collect(),
        n => {
            let cat = wg::CATEGORIES[n.min(9)];
            (0..wg::PHOTOS.len()).filter(|&i| wg::PHOTOS[i].category == cat).collect()
        }
    }
}

/// The gallery rows for the Wallpaper page. Built in the background
/// stage: thumbnails are materialised, the downloaded set is verified
/// by hash and the current wallpaper is read, all here, never in paint.
pub(super) fn rows() -> Vec<Row> {
    let snap = Snap {
        thumbs: wg::ensure_thumbs(),
        have: wg::PHOTOS.iter().map(wg::verified).collect(),
        current: winrust_common::wallpaper::stamp().0.map(|p| p.to_string_lossy().to_lowercase()).unwrap_or_default(),
    };
    let have = snap.have.iter().filter(|&&h| h).count();
    let list = shown(&snap);
    if let Ok(mut s) = SNAP.lock() {
        *s = Some(snap);
    }
    let mb = wg::package_bytes() as f64 / 1_000_000.0;
    let mut rows = vec![
        Row::Header(t!("Фото-обои", "Photo wallpapers", ja: "写真の壁紙", pt: "Papéis de parede com fotos", zh: "照片壁纸", cs: "Fotografické tapety", es: "Fondos con fotos", de: "Foto-Hintergründe", fr: "Fonds photo", tr: "Fotoğraf duvar kağıtları", tw: "照片桌布", ko: "사진 배경 화면", id: "Wallpaper foto asli").into()),
        Row::Note(t!("Настоящие фотографии природы и мест с Wikimedia Commons, отдельно от тем: тема на карточке — только совет. Щёлкните фото, чтобы скачать его (проверка SHA-256) и поставить; выбор вручную тема и профиль не перезапишут. Скачанное работает без сети.", "Real photographs of nature and places from Wikimedia Commons, apart from themes: the theme on a card is only a suggestion. Click a photo to download it (SHA-256 checked) and set it; no theme or profile will overwrite a hand-picked wallpaper. Downloaded photos work offline.", id: "Foto alam dan lingkungan asli dari Wikimedia Commons, mandiri di luar tema: tema di kartu hanya rekomendasi. Klik foto untuk mengunduhnya (terverifikasi SHA-256) lalu memasangnya; pilihan manual tidak ditimpa tema atau profil. Yang sudah terunduh jalan offline.").into()),
        Row::Cycle(
            t!("Категория", "Category", ja: "カテゴリ", pt: "Categoria", zh: "类别", cs: "Kategorie", es: "Categoría", de: "Kategorie", fr: "Catégorie", tr: "Kategori", tw: "類別", ko: "범주", id: "Kategori").into(),
            chips()[FILTER.load(Relaxed).min(10)].clone(),
            Op::PhotoCat,
        ),
    ];
    if list.is_empty() {
        rows.push(Row::Note(t!("Пока пусто: скачайте фото, и оно появится здесь для работы без сети.", "Empty for now: download a photo and it will appear here for offline use.", id: "Masih kosong: unduh foto dulu, nanti muncul di sini untuk dipakai offline.").into()));
    }
    // one band of cards per two rows, like the template gallery
    rows.extend((0..(list.len().div_ceil(look::GALLERY_COLS) * 2) as u8).map(Row::Photos));
    rows.push(Row::Item(
        t!("Скачать все 24 фото", "Download all 24 photos", ja: "24 枚すべてをダウンロード", pt: "Baixar as 24 fotos", zh: "下载全部 24 张照片", cs: "Stáhnout všech 24 fotek", es: "Descargar las 24 fotos", de: "Alle 24 Fotos herunterladen", fr: "Télécharger les 24 photos", tr: "24 fotoğrafın tümünü indir", tw: "下載全部 24 張照片", ko: "사진 24장 모두 다운로드", id: "Unduh paket 24 foto").into(),
        tf!("{} из 24 · {:.1} МБ", "{} of 24 · {:.1} MB", id: "{} dari 24 terunduh · {:.1} MB", have, mb),
        Cmd::PhotoPack,
    ));
    rows.push(Row::Item(
        t!("Кредиты и лицензии фото", "Photo credits and licences", ja: "写真のクレジットとライセンス", pt: "Créditos e licenças das fotos", zh: "照片署名与许可", cs: "Kredity a licence fotek", es: "Créditos y licencias de las fotos", de: "Foto-Credits und Lizenzen", fr: "Crédits et licences des photos", tr: "Fotoğraf kredileri ve lisanslar", tw: "照片署名與授權", ko: "사진 크레딧 및 라이선스", id: "Kredit dan lisensi foto").into(),
        "Wikimedia Commons · CC0 / CC BY / CC BY-SA".into(),
        Cmd::PhotoCredits,
    ));
    rows
}

/// One card of the gallery, for paint: the bundled thumbnail, the title,
/// the credit and licence, and its state (on the desktop, downloaded
/// for offline, or still to download with its size).
pub(super) unsafe fn card(dc: HDC, r: RECT, slot: usize, font: isize, t: &Theme, dpi: i32) {
    let snap = SNAP.lock().ok().and_then(|s| s.clone()).unwrap_or_default();
    let Some(&i) = shown(&snap).get(slot) else { return };
    let p = &wg::PHOTOS[i];
    let px = |v: i32| (v as f64 * (dpi as f64 / 96.0)) as i32;
    let view = RECT { left: r.left + px(8), top: r.top + px(8), right: r.right - px(8), bottom: r.top + px(68) };
    let have = snap.have.get(i).copied().unwrap_or(false);
    let current = wg::path(p).is_some_and(|f| f.to_string_lossy().to_lowercase() == snap.current);
    unsafe {
        if current {
            draw::shape(dc, RECT { left: view.left - px(3), top: view.top - px(3), right: view.right + px(3), bottom: view.bottom + px(3) }, t.accent, px(22));
        }
        draw::picture(dc, view, px(16), (snap.thumbs.get(i).cloned().flatten(), None));
        // state badge on the picture, like the mockup's "Terpasang"
        let badge = if current {
            Some(t!("Установлено", "Installed", ja: "設定済み", pt: "Instalado", zh: "已设置", cs: "Nastaveno", es: "Instalado", de: "Gesetzt", fr: "Installé", tr: "Kurulu", tw: "已設定", ko: "설정됨", id: "Terpasang"))
        } else if have {
            Some(t!("Без сети", "Offline", ja: "オフライン", pt: "Offline", zh: "离线", cs: "Offline", es: "Sin conexión", de: "Offline", fr: "Hors ligne", tr: "Çevrimdışı", tw: "離線", ko: "오프라인", id: "Offline"))
        } else {
            None
        };
        if let Some(b) = badge {
            let w = draw::text_width(dc, font, b) + px(16);
            let br = RECT { left: view.left + px(6), top: view.top + px(6), right: view.left + px(6) + w, bottom: view.top + px(24) };
            draw::shape(dc, br, t.card, px(18));
            draw::text(dc, font, b, br, t.accent, DT_CENTER);
        }
        let name = RECT { left: r.left + px(8), top: view.bottom + px(3), right: r.right - px(8), bottom: view.bottom + px(19) };
        draw::text(dc, font, title(p), name, if current { t.fg } else { t.dim }, DT_LEFT);
        let sub = if have {
            format!("{} · {} · {}", p.artist, p.license, p.theme)
        } else {
            format!("{} · {} · {:.1} MB", p.artist, p.license, p.bytes as f64 / 1_000_000.0)
        };
        let sub_r = RECT { left: r.left + px(8), top: view.bottom + px(18), right: r.right - px(8), bottom: r.bottom };
        draw::text(dc, font, &sub, sub_r, t.dim, DT_LEFT);
    }
}

/// A click on the gallery's row `slot`: download (verified) if needed,
/// paint it, pin it manual. Off the window thread; the result is said
/// in the bottom bar and the page re-reads itself.
pub(super) fn pick(x: i32, left: i32, right: i32, slot: u8) {
    let snap = SNAP.lock().ok().and_then(|s| s.clone()).unwrap_or_default();
    let list = shown(&snap);
    let Some(&i) = look::column(x, left, right, look::GALLERY_COLS).and_then(|c| list.get(slot as usize / 2 * look::GALLERY_COLS + c)) else {
        return;
    };
    if BUSY.swap(true, Relaxed) {
        note(t!("Уже скачивается…", "Already downloading…", id: "Sedang mengunduh…").into());
        return;
    }
    let p = &wg::PHOTOS[i];
    note(tf!("Скачиваем «{}»…", "Downloading \"{}\"…", id: "Mengunduh \"{}\"…", title(p)));
    let spawned = std::thread::Builder::new().name("photo-wallpaper".into()).spawn(move || {
        let result = wg::download(p).and_then(|_| wg::apply(p));
        BUSY.store(false, Relaxed);
        match result {
            Ok(_) => {
                // a hand pick stays the user's: pin it in both ledgers
                // (Settings `@wallpaper` and the cartoon pack's), turn
                // any slideshow/live layer off, change no theme
                let mut sh = winrust_common::live_wallpaper::Slideshow::load();
                if sh.active() {
                    sh.folder.clear();
                    let _ = sh.save();
                }
                winrust_common::live_wallpaper::off();
                personal::note_manual_wallpaper();
                note(tf!("Обои «{}» установлены · {} · {}", "Wallpaper \"{}\" set · {} · {}", id: "Wallpaper \"{}\" terpasang · {} · {}", title(p), p.artist, p.license));
            }
            Err(e) => note(tf!("Не удалось: {}", "Could not set it: {}", id: "Gagal memasang: {}", e)),
        }
        ping();
    });
    if spawned.is_err() {
        BUSY.store(false, Relaxed);
        note(t!("Не удалось начать скачивание", "Could not start the download", id: "Gagal memulai unduhan").into());
    }
}

/// "Download all 24": the optional package, verified photo by photo.
/// Progress lands in the bottom bar; a failure keeps what arrived.
pub(super) fn download_pack() {
    if BUSY.swap(true, Relaxed) {
        note(t!("Уже скачивается…", "Already downloading…", id: "Sedang mengunduh…").into());
        return;
    }
    note(t!("Скачиваем пакет фото…", "Downloading the photo package…", id: "Mengunduh paket foto…").into());
    let spawned = std::thread::Builder::new().name("photo-package".into()).spawn(move || {
        let result = wg::download_all(|done, total| {
            if done == total / 2 {
                note(tf!("Скачано {} из {} фото", "Downloaded {} of {} photos", id: "Terunduh {} dari {} foto", done, total));
            }
        });
        BUSY.store(false, Relaxed);
        match result {
            Ok(n) => note(tf!("Пакет готов: {} фото, дальше без сети", "Package ready: {} photos, offline from here", id: "Paket selesai: {} foto, selanjutnya offline", n)),
            Err(e) => note(tf!("Скачивание остановилось: {} (готовые фото сохранены)", "Download stopped: {} (finished photos are kept)", id: "Unduhan berhenti: {} (foto yang selesai tetap tersimpan)", e)),
        }
        ping();
    });
    if spawned.is_err() {
        BUSY.store(false, Relaxed);
        note(t!("Не удалось начать скачивание", "Could not start the download", id: "Gagal memulai unduhan").into());
    }
}

/// Opens the credit manifest (written first if the folder is new).
pub(super) fn open_credits() {
    match wg::ensure_manifest() {
        Some(f) => {
            use std::os::windows::process::CommandExt;
            let _ = std::process::Command::new("notepad.exe").arg(f).creation_flags(0x0800_0000).spawn();
        }
        None => note(t!("Не удалось записать файл кредитов", "Could not write the credits file", id: "Gagal menulis berkas kredit").into()),
    }
}
