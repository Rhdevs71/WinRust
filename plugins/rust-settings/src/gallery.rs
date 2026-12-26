//! The one wallpaper gallery on the Wallpaper page: 24 curated
//! Wikimedia Commons photographs (`winrust_common::wallpaper_gallery`)
//! interleaved with the eight pet scenes, all as thumbnail cards and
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

/// Filter chip: 0 = Semua, 1..=9 a photo category, 10 = Peliharaan,
/// 11 = Koleksiku (downloaded photos plus the offline pet scenes).
static FILTER: AtomicUsize = AtomicUsize::new(0);
/// One download (single photo or the whole package) at a time.
static BUSY: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Default)]
struct Snap {
    thumbs: Vec<Option<std::path::PathBuf>>,
    pet_thumbs: Vec<Option<std::path::PathBuf>>,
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
    v.push(t!("Питомцы", "Pets", ja: "ペット", pt: "Animais", zh: "宠物", cs: "Mazlíčci", es: "Mascotas", de: "Haustiere", fr: "Animaux", tr: "Evcil hayvanlar", tw: "寵物", ko: "반려동물", id: "Peliharaan").into());
    v.push(t!("Моя коллекция", "My collection", ja: "マイコレクション", pt: "Minha coleção", zh: "我的收藏", cs: "Moje kolekce", es: "Mi colección", de: "Meine Sammlung", fr: "Ma collection", tr: "Koleksiyonum", tw: "我的收藏", ko: "내 컬렉션", id: "Koleksiku").into());
    v
}

pub(super) fn choices() -> (Vec<String>, Option<usize>) {
    (chips(), Some(FILTER.load(Relaxed).min(11)))
}

pub(super) fn choose(i: usize) {
    FILTER.store(i.min(11), Relaxed);
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Item {
    Photo(usize),
    Pet(usize),
}

/// The cards the current chip shows. Semua interleaves one pet scene
/// after every three photographs, so the pet wallpapers live in the
/// same thumbnail gallery instead of a separate text-toggle list.
fn shown(snap: &Snap) -> Vec<Item> {
    match FILTER.load(Relaxed) {
        0 => {
            let mut items = Vec::with_capacity(wg::PHOTOS.len() + personal::pet_wallpaper_count());
            let mut pet = 0;
            for (i, _) in wg::PHOTOS.iter().enumerate() {
                items.push(Item::Photo(i));
                if (i + 1) % 3 == 0 && pet < personal::pet_wallpaper_count() {
                    items.push(Item::Pet(pet));
                    pet += 1;
                }
            }
            items.extend((pet..personal::pet_wallpaper_count()).map(Item::Pet));
            items
        }
        10 => (0..personal::pet_wallpaper_count()).map(Item::Pet).collect(),
        11 => (0..wg::PHOTOS.len())
            .filter(|&i| snap.have.get(i).copied().unwrap_or(false))
            .map(Item::Photo)
            .chain((0..personal::pet_wallpaper_count()).map(Item::Pet))
            .collect(),
        n => {
            let cat = wg::CATEGORIES[n.min(9)];
            (0..wg::PHOTOS.len()).filter(|&i| wg::PHOTOS[i].category == cat).map(Item::Photo).collect()
        }
    }
}

/// Materialises the eight pet-scene thumbnails (480x270 PNGs rendered
/// by the same vector painter as the full wallpaper) beside the photo
/// thumbnails. Background stage only, never paint.
fn ensure_pet_thumbs() -> Vec<Option<std::path::PathBuf>> {
    let Some(dir) = std::env::var_os("APPDATA").map(|a| std::path::PathBuf::from(a).join(r"WinRust\wallpapers\thumbs")) else {
        return vec![None; personal::pet_wallpaper_count()];
    };
    let _ = std::fs::create_dir_all(&dir);
    personal::pet_wallpaper_cards()
        .into_iter()
        .map(|(theme, variant)| {
            let file = dir.join(format!("pet-{}-{}.png", theme.id, variant.id));
            let bytes = winrust_common::cartoon_wallpaper::png_bytes(variant, theme, 480, 270);
            let fresh = std::fs::read(&file).is_ok_and(|old| old == bytes);
            if !fresh && std::fs::write(&file, &bytes).is_err() {
                return None;
            }
            Some(file)
        })
        .collect()
}

/// The gallery rows for the Wallpaper page. Built in the background
/// stage: thumbnails are materialised, the downloaded set is verified
/// by hash and the current wallpaper is read, all here, never in paint.
pub(super) fn rows() -> Vec<Row> {
    let snap = Snap {
        thumbs: wg::ensure_thumbs(),
        pet_thumbs: ensure_pet_thumbs(),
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
        Row::Header(t!("Обои", "Wallpapers", ja: "写真の壁紙", pt: "Papéis de parede com fotos", zh: "照片壁纸", cs: "Fotografické tapety", es: "Fondos con fotos", de: "Foto-Hintergründe", fr: "Fonds photo", tr: "Fotoğraf duvar kağıtları", tw: "照片桌布", ko: "사진 배경 화면", id: "Gallery wallpaper").into()),
        Row::Note(t!("Фотографии природы и сцены с питомцами в одной галерее, отдельно от тем: тема на карточке — только совет. Выбор вручную тема и профиль не перезапишут.", "Nature photographs and pet scenes in one gallery, apart from themes: the theme on a card is only a suggestion. No theme or profile will overwrite a hand-picked wallpaper.", id: "Foto alam asli dan wallpaper peliharaan dalam satu gallery, mandiri di luar tema: tema di kartu hanya rekomendasi. Pilihan manual tidak ditimpa tema atau profil.").into()),
        Row::Cycle(
            t!("Категория", "Category", ja: "カテゴリ", pt: "Categoria", zh: "类别", cs: "Kategorie", es: "Categoría", de: "Kategorie", fr: "Catégorie", tr: "Kategori", tw: "類別", ko: "범주", id: "Kategori").into(),
            chips()[FILTER.load(Relaxed).min(11)].clone(),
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
    let Some(&item) = shown(&snap).get(slot) else { return };
    let px = |v: i32| (v as f64 * (dpi as f64 / 96.0)) as i32;
    let view = RECT { left: r.left + px(8), top: r.top + px(8), right: r.right - px(8), bottom: r.top + px(68) };
    let (thumb, name, sub, current, have) = match item {
        Item::Photo(i) => {
            let p = &wg::PHOTOS[i];
            let have = snap.have.get(i).copied().unwrap_or(false);
            let current = wg::path(p).is_some_and(|f| f.to_string_lossy().to_lowercase() == snap.current);
            let sub = if have {
                format!("{} · {} · {}", p.artist, p.license, p.theme)
            } else {
                format!("{} · {} · {:.1} MB", p.artist, p.license, p.bytes as f64 / 1_000_000.0)
            };
            (snap.thumbs.get(i).cloned().flatten(), title(p).to_string(), sub, current, have)
        }
        Item::Pet(i) => {
            let cards = personal::pet_wallpaper_cards();
            let Some(&(theme, variant)) = cards.get(i) else { return };
            let current = winrust_common::cartoon_wallpaper::variant_path(theme, variant)
                .is_some_and(|f| f.to_string_lossy().to_lowercase() == snap.current);
            let theme_name = if theme.id == "senja-oren" { "Senja Oren" } else { "Gerimis Cokelat" };
            let kind = t!("Питомец", "Pet", ja: "ペット", pt: "Animal", zh: "宠物", cs: "Mazlíček", es: "Mascota", de: "Haustier", fr: "Animal", tr: "Evcil hayvan", tw: "寵物", ko: "반려동물", id: "Peliharaan");
            (
                snap.pet_thumbs.get(i).cloned().flatten(),
                variant.title.to_string(),
                format!("{theme_name} · {kind}"),
                current,
                true,
            )
        }
    };
    unsafe {
        if current {
            draw::shape(dc, RECT { left: view.left - px(3), top: view.top - px(3), right: view.right + px(3), bottom: view.bottom + px(3) }, t.accent, px(22));
        }
        draw::picture(dc, view, px(16), (thumb, None));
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
        let name_r = RECT { left: r.left + px(8), top: view.bottom + px(3), right: r.right - px(8), bottom: view.bottom + px(19) };
        draw::text(dc, font, &name, name_r, if current { t.fg } else { t.dim }, DT_LEFT);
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
    let Some(&item) = look::column(x, left, right, look::GALLERY_COLS).and_then(|c| list.get(slot as usize / 2 * look::GALLERY_COLS + c)) else {
        return;
    };
    if let Item::Pet(i) = item {
        if BUSY.swap(true, Relaxed) {
            note(t!("Уже скачивается…", "Already downloading…", id: "Sedang mengunduh…").into());
            return;
        }
        let spawned = std::thread::Builder::new().name("pet-wallpaper".into()).spawn(move || {
            let ok = personal::pick_pet_wallpaper(i);
            BUSY.store(false, Relaxed);
            if ok {
                let cards = personal::pet_wallpaper_cards();
                if let Some((_, variant)) = cards.get(i) {
                    note(tf!("Обои «{}» установлены", "Wallpaper \"{}\" set", id: "Wallpaper \"{}\" terpasang", variant.title));
                }
            } else {
                note(t!("Не удалось установить обои", "Could not set the wallpaper", id: "Gagal memasang wallpaper").into());
            }
            ping();
        });
        if spawned.is_err() {
            BUSY.store(false, Relaxed);
            note(t!("Не удалось начать установку", "Could not start setting it", id: "Gagal memulai pemasangan").into());
        }
        return;
    }
    let Item::Photo(i) = item else { return };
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


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semua_merges_pet_cards_into_the_thumbnail_gallery() {
        let snap = Snap::default();
        FILTER.store(0, Relaxed);
        let all = shown(&snap);
        assert_eq!(all.len(), wg::PHOTOS.len() + 8);
        assert_eq!(all.iter().filter(|i| matches!(i, Item::Pet(_))).count(), 8);
        assert!(matches!(all[3], Item::Pet(0)), "first pet card is in Semua, not a separate list");
        FILTER.store(10, Relaxed);
        assert_eq!(shown(&snap), (0..8).map(Item::Pet).collect::<Vec<_>>());
        FILTER.store(11, Relaxed);
        assert_eq!(shown(&snap).len(), 8, "pet scenes are offline in Koleksiku");
        FILTER.store(0, Relaxed);
    }
}
