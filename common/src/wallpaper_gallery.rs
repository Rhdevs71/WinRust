//! The real-photo wallpaper gallery: 24 curated nature/city/animal
//! photographs from Wikimedia Commons (CC0 / CC BY / CC BY-SA, read from
//! each file's extmetadata at curation time, 2026-12-25), independent of
//! any theme. A theme is only a recommendation printed on the card;
//! picking a photo is a manual choice the caller pins user-owned, so no
//! theme or profile apply overwrites it, and picking a photo never
//! changes the theme.
//!
//! The full pictures are an optional package, not installer weight: the
//! 480 px thumbnails ship in the binary (`data/wallpaper-thumbs/`, a
//! resize of the same files, credited like them) so the gallery is alive
//! offline before anything is downloaded, and each 1920 px picture is
//! fetched on demand from Wikimedia into
//! `%APPDATA%\WinRust\wallpapers\photos\`, verified against the
//! manifest's byte count and SHA-256 before it may become the wallpaper.
//! Once verified on disk it works fully offline; a file whose hash no
//! longer matches is treated as not downloaded, never applied.
//! `manifest.txt` beside the pictures carries every credit, licence and
//! source link for offline reading.
use std::{
    io,
    path::{Path, PathBuf},
};

/// One curated photograph and everything its licence asks us to carry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Photo {
    pub id: &'static str,
    /// Indonesian title (the gallery's first language) and English.
    pub title: &'static str,
    pub title_en: &'static str,
    pub category: &'static str,
    pub category_en: &'static str,
    /// The theme this photo sits well with. A recommendation only.
    pub theme: &'static str,
    pub artist: &'static str,
    pub license: &'static str,
    pub license_url: &'static str,
    /// The Commons file page: the source a credit points at.
    pub source: &'static str,
    /// The 1920 px picture on Wikimedia's thumb server.
    pub url: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
}

/// The 24: twelve Indonesia, twelve the world. Originals are all at
/// least 2528 px wide; the package fetches the 1920 px rendition
/// (Wikimedia serves no 2560 px thumb), 15.6 MB for the whole set.
pub const PHOTOS: [Photo; 24] = [
    Photo { id: "bromo", title: "Bromo saat matahari terbit", title_en: "Mount Bromo at sunrise", category: "Indonesia", category_en: "Indonesia", theme: "Senja Oren", artist: "Thomas Fuhrmann", license: "CC BY-SA 4.0", license_url: "https://creativecommons.org/licenses/by-sa/4.0", source: "https://commons.wikimedia.org/wiki/File:Gunung_Bromo_sunrise_-_Indonesia.jpg", url: "https://thumb.wikimedia.org/wikipedia/commons/thumb/d/d0/Gunung_Bromo_sunrise_-_Indonesia.jpg/1920px-Gunung_Bromo_sunrise_-_Indonesia.jpg", bytes: 316685, sha256: "349e34d69536a8d42d67d3f0697c2c351fdb07c18978729380848715175ec741" },
    Photo { id: "padar", title: "Pulau Padar, Komodo", title_en: "Padar Island, Komodo", category: "Indonesia", category_en: "Indonesia", theme: "Glass", artist: "Jakub Hałun", license: "CC BY 4.0", license_url: "https://creativecommons.org/licenses/by/4.0", source: "https://commons.wikimedia.org/wiki/File:Padar_Island,_Komodo_National_Park,_Indonesia,_20250822_0911_2638.jpg", url: "https://thumb.wikimedia.org/wikipedia/commons/thumb/0/0f/Padar_Island%2C_Komodo_National_Park%2C_Indonesia%2C_20250822_0911_2638.jpg/1920px-Padar_Island%2C_Komodo_National_Park%2C_Indonesia%2C_20250822_0911_2638.jpg", bytes: 876434, sha256: "a6965c56f1e9dba5ffb733d708b802ba886ba916903149906cf7911fea078705" },
    Photo { id: "raja-ampat", title: "Piaynemo, Raja Ampat", title_en: "Piaynemo, Raja Ampat", category: "Laut", category_en: "Sea", theme: "Glass", artist: "Irma Ade", license: "CC BY-SA 4.0", license_url: "https://creativecommons.org/licenses/by-sa/4.0", source: "https://commons.wikimedia.org/wiki/File:Piaynemo_Island,_Raja_Ampat,_West_Papua,_Indonesia.jpg", url: "https://thumb.wikimedia.org/wikipedia/commons/thumb/3/3b/Piaynemo_Island%2C_Raja_Ampat%2C_West_Papua%2C_Indonesia.jpg/1920px-Piaynemo_Island%2C_Raja_Ampat%2C_West_Papua%2C_Indonesia.jpg", bytes: 728261, sha256: "5d7442c2ffb0cd619fbe2e1f09696d3eb86e50f6eb89a9e542c5ee47927a31e8" },
    Photo { id: "komodo", title: "Komodo asli", title_en: "Komodo dragon", category: "Hewan", category_en: "Animals", theme: "Gerimis Cokelat", artist: "Jakub Hałun", license: "CC BY 4.0", license_url: "https://creativecommons.org/licenses/by/4.0", source: "https://commons.wikimedia.org/wiki/File:Komodo_dragon,_Varanus_komodoensis,_Komodo_Island,_Indonesia,_20250822_1319_2752.jpg", url: "https://thumb.wikimedia.org/wikipedia/commons/thumb/e/e4/Komodo_dragon%2C_Varanus_komodoensis%2C_Komodo_Island%2C_Indonesia%2C_20250822_1319_2752.jpg/1920px-Komodo_dragon%2C_Varanus_komodoensis%2C_Komodo_Island%2C_Indonesia%2C_20250822_1319_2752.jpg", bytes: 1216831, sha256: "829433144f23c66949b2de10d0d295738146ce901bb19c8d857176c4da75d651" },
    Photo { id: "borobudur", title: "Stupa Borobudur", title_en: "Borobudur stupas", category: "Indonesia", category_en: "Indonesia", theme: "Sakura Pagi", artist: "CEphoto, Uwe Aranas", license: "CC BY-SA 3.0", license_url: "https://creativecommons.org/licenses/by-sa/3.0", source: "https://commons.wikimedia.org/wiki/File:Borobudur-Temple-Park_Indonesia_Stupas-of-Borobudur-11.jpg", url: "https://thumb.wikimedia.org/wikipedia/commons/thumb/6/62/Borobudur-Temple-Park_Indonesia_Stupas-of-Borobudur-11.jpg/1920px-Borobudur-Temple-Park_Indonesia_Stupas-of-Borobudur-11.jpg", bytes: 393899, sha256: "cd183197f20f9ada476f6b25b991d0672410b8ff6b2fe5039b01df2920a594b5" },
    Photo { id: "tegallalang", title: "Sawah terasering Tegallalang", title_en: "Tegallalang rice terraces", category: "Indonesia", category_en: "Indonesia", theme: "Glass", artist: "Stefan Fussan", license: "CC BY-SA 4.0", license_url: "https://creativecommons.org/licenses/by-sa/4.0", source: "https://commons.wikimedia.org/wiki/File:Tegallalang_rice_terraces_SF0001.jpg", url: "https://thumb.wikimedia.org/wikipedia/commons/thumb/c/c5/Tegallalang_rice_terraces_SF0001.jpg/1920px-Tegallalang_rice_terraces_SF0001.jpg", bytes: 880056, sha256: "6d6d0870e9aebbc9cb57f5374f9ab750b8dfa68afa6f45a12b8f1b1f0ae17af8" },
    Photo { id: "toba", title: "Danau Toba dari Tongging", title_en: "Lake Toba from Tongging", category: "Indonesia", category_en: "Indonesia", theme: "Aurora Malam", artist: "Kenrick95", license: "CC BY-SA 3.0", license_url: "https://creativecommons.org/licenses/by-sa/3.0", source: "https://commons.wikimedia.org/wiki/File:Sunrise_over_Tongging,_Lake_Toba_(2).jpg", url: "https://thumb.wikimedia.org/wikipedia/commons/thumb/e/e5/Sunrise_over_Tongging%2C_Lake_Toba_%282%29.jpg/1920px-Sunrise_over_Tongging%2C_Lake_Toba_%282%29.jpg", bytes: 160776, sha256: "12db82e21476f289507a27e9053852849b22a2c95686e5b54cd5d53ced6f00ad" },
    Photo { id: "rinjani", title: "Rinjani dan Segara Anak", title_en: "Rinjani and Segara Anak", category: "Pegunungan", category_en: "Mountains", theme: "Glass", artist: "Arimasfiras", license: "CC BY-SA 4.0", license_url: "https://creativecommons.org/licenses/by-sa/4.0", source: "https://commons.wikimedia.org/wiki/File:Rinjani_Mountain_Segara_Anak_Lake.jpg", url: "https://thumb.wikimedia.org/wikipedia/commons/thumb/0/0d/Rinjani_Mountain_Segara_Anak_Lake.jpg/1920px-Rinjani_Mountain_Segara_Anak_Lake.jpg", bytes: 1015000, sha256: "32b3b1ef17be97f9013b8990dcd335c65390f30ecc9f1891fb6077a015d574d2" },
    Photo { id: "ijen", title: "Kawah Ijen", title_en: "Ijen crater", category: "Pegunungan", category_en: "Mountains", theme: "Glass", artist: "Oakenchips", license: "CC BY-SA 4.0", license_url: "https://creativecommons.org/licenses/by-sa/4.0", source: "https://commons.wikimedia.org/wiki/File:Kawah_Ijen_crater.jpg", url: "https://thumb.wikimedia.org/wikipedia/commons/thumb/2/2e/Kawah_Ijen_crater.jpg/1920px-Kawah_Ijen_crater.jpg", bytes: 733905, sha256: "53ab0e298a19eda633ac9a1c6084ba1549a214bd6459ead73cbd28f9c36e334f" },
    Photo { id: "kelimutu", title: "Danau Kelimutu", title_en: "Kelimutu lake", category: "Indonesia", category_en: "Indonesia", theme: "Glass", artist: "Neil", license: "CC BY 2.0", license_url: "https://creativecommons.org/licenses/by/2.0", source: "https://commons.wikimedia.org/wiki/File:Kelimutu_2008-08-08.jpg", url: "https://thumb.wikimedia.org/wikipedia/commons/thumb/8/83/Kelimutu_2008-08-08.jpg/1920px-Kelimutu_2008-08-08.jpg", bytes: 540836, sha256: "7a7eee93111b79c1ac6bc2cd5ca069d20ff9e6c9bef2bf5a0df8714dfad91b43" },
    Photo { id: "orangutan", title: "Orangutan Kalimantan", title_en: "Bornean orangutan", category: "Hewan", category_en: "Animals", theme: "Gerimis Cokelat", artist: "Thomas Fuhrmann", license: "CC BY-SA 4.0", license_url: "https://creativecommons.org/licenses/by-sa/4.0", source: "https://commons.wikimedia.org/wiki/File:Bornean_orangutan_(Pongo_pygmaeus),_Tanjung_Putting_National_Park_01.jpg", url: "https://thumb.wikimedia.org/wikipedia/commons/thumb/2/26/Bornean_orangutan_%28Pongo_pygmaeus%29%2C_Tanjung_Putting_National_Park_01.jpg/1920px-Bornean_orangutan_%28Pongo_pygmaeus%29%2C_Tanjung_Putting_National_Park_01.jpg", bytes: 640124, sha256: "81b1d34f75a1f013dc02fff64a636b230814e8ebec5f7e2e0a3266243ac01a9d" },
    Photo { id: "batur", title: "Danau Batur dan Gunung Abang", title_en: "Lake Batur and Mount Abang", category: "Indonesia", category_en: "Indonesia", theme: "Glass", artist: "Dmitry Baranovskiy", license: "CC BY 2.0", license_url: "https://creativecommons.org/licenses/by/2.0", source: "https://commons.wikimedia.org/wiki/File:Lake_Batur_%26_Mount_Abang_2013-11-10_(10849153196).jpg", url: "https://thumb.wikimedia.org/wikipedia/commons/thumb/3/34/Lake_Batur_%26_Mount_Abang_2013-11-10_%2810849153196%29.jpg/1920px-Lake_Batur_%26_Mount_Abang_2013-11-10_%2810849153196%29.jpg", bytes: 597812, sha256: "486f5f8487a8639b215fc1d7fae961df65d13229564f0428e86c09caaa87e5a5" },
    Photo { id: "gosaikunda", title: "Danau Gosaikunda", title_en: "Lake Gosaikunda", category: "Pegunungan", category_en: "Mountains", theme: "Glass", artist: "Sergey Pesterev", license: "CC BY-SA 4.0", license_url: "https://creativecommons.org/licenses/by-sa/4.0", source: "https://commons.wikimedia.org/wiki/File:Lake_Gosaikunda.jpg", url: "https://thumb.wikimedia.org/wikipedia/commons/thumb/0/03/Lake_Gosaikunda.jpg/1920px-Lake_Gosaikunda.jpg", bytes: 929303, sha256: "69046c314a97960bdd08cc021286dba18935081e11a279dd13f3b7ceda9abd47" },
    Photo { id: "jokulsarlon", title: "Jokulsarlon, Islandia", title_en: "Jokulsarlon, Iceland", category: "Laut", category_en: "Sea", theme: "Aurora Malam", artist: "Jakub Hałun", license: "CC BY 4.0", license_url: "https://creativecommons.org/licenses/by/4.0", source: "https://commons.wikimedia.org/wiki/File:J%C3%B6kuls%C3%A1rl%C3%B3n,_Iceland,_20240719_1142_2543.jpg", url: "https://thumb.wikimedia.org/wikipedia/commons/thumb/b/ba/J%C3%B6kuls%C3%A1rl%C3%B3n%2C_Iceland%2C_20240719_1142_2543.jpg/1920px-J%C3%B6kuls%C3%A1rl%C3%B3n%2C_Iceland%2C_20240719_1142_2543.jpg", bytes: 553055, sha256: "8ef7e087d3d7370c9450eabcb751b5383834794055ef29ce78e94523c3d58a46" },
    Photo { id: "iguazu", title: "Air Terjun Iguazu", title_en: "Iguazu Falls", category: "Alam", category_en: "Nature", theme: "Glass", artist: "Murray Foubister", license: "CC BY-SA 2.0", license_url: "https://creativecommons.org/licenses/by-sa/2.0", source: "https://commons.wikimedia.org/wiki/File:Iguassu_Falls,_Brazil-Argentina_-_(24474573719).jpg", url: "https://thumb.wikimedia.org/wikipedia/commons/thumb/2/2c/Iguassu_Falls%2C_Brazil-Argentina_-_%2824474573719%29.jpg/1920px-Iguassu_Falls%2C_Brazil-Argentina_-_%2824474573719%29.jpg", bytes: 942661, sha256: "d7773ed65396232e0d1511eef0d8ea59e1488949b87fd6b69a086c4601378a82" },
    Photo { id: "dune45", title: "Dune 45, Namib", title_en: "Dune 45, Namib", category: "Gurun", category_en: "Desert", theme: "Senja Oren", artist: "Giles Laurent", license: "CC BY-SA 4.0", license_url: "https://creativecommons.org/licenses/by-sa/4.0", source: "https://commons.wikimedia.org/wiki/File:006_Dune_45_in_Sossusvlei_at_sunrise_Photo_by_Giles_Laurent.jpg", url: "https://thumb.wikimedia.org/wikipedia/commons/thumb/2/2e/006_Dune_45_in_Sossusvlei_at_sunrise_Photo_by_Giles_Laurent.jpg/1920px-006_Dune_45_in_Sossusvlei_at_sunrise_Photo_by_Giles_Laurent.jpg", bytes: 419583, sha256: "6e9458a66bf0430f2753c323c83c3b41aaf3531405cf234c9401c09c24bac27b" },
    Photo { id: "arashiyama", title: "Hutan Bambu Arashiyama", title_en: "Arashiyama bamboo forest", category: "Hutan", category_en: "Forest", theme: "Glass", artist: "Basile Morin", license: "CC BY-SA 4.0", license_url: "https://creativecommons.org/licenses/by-sa/4.0", source: "https://commons.wikimedia.org/wiki/File:Bamboo_Forest,_Arashiyama,_Kyoto,_Japan.jpg", url: "https://thumb.wikimedia.org/wikipedia/commons/thumb/4/4a/Bamboo_Forest%2C_Arashiyama%2C_Kyoto%2C_Japan.jpg/1920px-Bamboo_Forest%2C_Arashiyama%2C_Kyoto%2C_Japan.jpg", bytes: 1010922, sha256: "eb2bde91cea033ee8022c2bc1dbe73110e123638640af544e8c7570e1db945ab" },
    Photo { id: "aurora", title: "Aurora di Myvatn", title_en: "Aurora over Myvatn", category: "Malam", category_en: "Night", theme: "Aurora Malam", artist: "Giles Laurent", license: "CC BY-SA 4.0", license_url: "https://creativecommons.org/licenses/by-sa/4.0", source: "https://commons.wikimedia.org/wiki/File:039_Northern_lights_over_M%C3%BDvatn_(Iceland)_Photo_by_Giles_Laurent.jpg", url: "https://thumb.wikimedia.org/wikipedia/commons/thumb/9/99/039_Northern_lights_over_M%C3%BDvatn_%28Iceland%29_Photo_by_Giles_Laurent.jpg/1920px-039_Northern_lights_over_M%C3%BDvatn_%28Iceland%29_Photo_by_Giles_Laurent.jpg", bytes: 664692, sha256: "bef3a67771c6dd0b693ea52764445799771161e6376184110313f1cad2dbb0d4" },
    Photo { id: "grand-canyon", title: "Grand Canyon saat senja", title_en: "Grand Canyon at sunset", category: "Alam", category_en: "Nature", theme: "Senja Oren", artist: "Kaldari", license: "CC0", license_url: "http://creativecommons.org/publicdomain/zero/1.0/deed.en", source: "https://commons.wikimedia.org/wiki/File:Grand_Canyon_sunset_2009.jpg", url: "https://thumb.wikimedia.org/wikipedia/commons/thumb/9/99/Grand_Canyon_sunset_2009.jpg/1920px-Grand_Canyon_sunset_2009.jpg", bytes: 196051, sha256: "9cc80be90cd0c20d2fe8078195c6500455596b9a0fc338b30352d6247213157d" },
    Photo { id: "retriever", title: "Anak Labrador cokelat", title_en: "Chocolate Labrador puppy", category: "Hewan", category_en: "Animals", theme: "Senja Oren", artist: "Rob Hanson", license: "CC BY 2.0", license_url: "https://creativecommons.org/licenses/by/2.0", source: "https://commons.wikimedia.org/wiki/File:12-week-old_Choclolate_Labrador_Retriever_Puppy.jpg", url: "https://thumb.wikimedia.org/wikipedia/commons/thumb/2/2d/12-week-old_Choclolate_Labrador_Retriever_Puppy.jpg/1920px-12-week-old_Choclolate_Labrador_Retriever_Puppy.jpg", bytes: 440764, sha256: "15b0f4b7b5cae3da4853d2eeeae65d0ae60b5edf394ef32524b15d91aeb58c5a" },
    Photo { id: "matterhorn", title: "Matterhorn dari Stellisee", title_en: "Matterhorn from Stellisee", category: "Pegunungan", category_en: "Mountains", theme: "Glass", artist: "Ka23 13", license: "CC BY-SA 4.0", license_url: "https://creativecommons.org/licenses/by-sa/4.0", source: "https://commons.wikimedia.org/wiki/File:Stellisee_20190716_094443.jpg", url: "https://thumb.wikimedia.org/wikipedia/commons/thumb/b/ba/Stellisee_20190716_094443.jpg/1920px-Stellisee_20190716_094443.jpg", bytes: 436333, sha256: "12d05357a64a1f460959c5546d3ce4afb6347f62d5533a4ef9551caf5e899861" },
    Photo { id: "moraine", title: "Danau Moraine, Banff", title_en: "Moraine Lake, Banff", category: "Pegunungan", category_en: "Mountains", theme: "Glass", artist: "David Zhang", license: "CC BY-SA 2.0", license_url: "https://creativecommons.org/licenses/by-sa/2.0", source: "https://commons.wikimedia.org/wiki/File:Moraine_Lake_Sunrise2.jpg", url: "https://thumb.wikimedia.org/wikipedia/commons/thumb/f/fd/Moraine_Lake_Sunrise2.jpg/1920px-Moraine_Lake_Sunrise2.jpg", bytes: 764889, sha256: "107a7f9c102b37da5c1c687cf259b26eab1ef182776942bebe72541ff4e04c3e" },
    Photo { id: "skogafoss", title: "Air Terjun Skogafoss", title_en: "Skogafoss waterfall", category: "Alam", category_en: "Nature", theme: "Glass", artist: "Martin Falbisoner", license: "CC BY-SA 4.0", license_url: "https://creativecommons.org/licenses/by-sa/4.0", source: "https://commons.wikimedia.org/wiki/File:Sk%C3%B3gafoss_July_2014.JPG", url: "https://thumb.wikimedia.org/wikipedia/commons/thumb/9/98/Sk%C3%B3gafoss_July_2014.JPG/1920px-Sk%C3%B3gafoss_July_2014.JPG", bytes: 422028, sha256: "04038c3043ec7ba9b89b0803590cba99991d002bfa5113bf2c01139e59b46289" },
    Photo { id: "kyoto", title: "Jalan Yasaka, Kyoto", title_en: "Yasaka street, Kyoto", category: "Kota", category_en: "City", theme: "Sakura Pagi", artist: "Basile Morin", license: "CC BY-SA 4.0", license_url: "https://creativecommons.org/licenses/by-sa/4.0", source: "https://commons.wikimedia.org/wiki/File:Yasaka-dori_early_morning_with_street_lanterns_and_the_Tower_of_Yasaka_(Hokan-ji_Temple),_Kyoto,_Japan.jpg", url: "https://thumb.wikimedia.org/wikipedia/commons/thumb/e/ed/Yasaka-dori_early_morning_with_street_lanterns_and_the_Tower_of_Yasaka_%28Hokan-ji_Temple%29%2C_Kyoto%2C_Japan.jpg/1920px-Yasaka-dori_early_morning_with_street_lanterns_and_the_Tower_of_Yasaka_%28Hokan-ji_Temple%29%2C_Kyoto%2C_Japan.jpg", bytes: 672909, sha256: "9e73d268ba512cb8294b1dd3a1a49fe289a74702920f1403f984140546f334d6" },
];

/// The filter chips of the mockup, in order. "Koleksiku" is not a
/// category of a photo: it is the ones already downloaded (offline).
pub const CATEGORIES: [&str; 10] = ["Semua", "Indonesia", "Alam", "Pegunungan", "Laut", "Hutan", "Gurun", "Malam", "Hewan", "Kota"];
pub const CATEGORIES_EN: [&str; 10] = ["All", "Indonesia", "Nature", "Mountains", "Sea", "Forest", "Desert", "Night", "Animals", "City"];

pub fn photo(id: &str) -> Option<&'static Photo> {
    PHOTOS.iter().find(|p| p.id == id)
}

/// The whole optional package, bytes.
pub fn package_bytes() -> u64 {
    PHOTOS.iter().map(|p| p.bytes).sum()
}

fn appdata() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(PathBuf::from)
}

/// Where downloaded pictures (and the credit manifest) live.
pub fn dir() -> Option<PathBuf> {
    appdata().map(|a| a.join(r"WinRust\wallpapers\photos"))
}

pub fn path(p: &Photo) -> Option<PathBuf> {
    dir().map(|d| d.join(format!("{}.jpg", p.id)))
}

/// The bundled 480 px thumbnail's bytes (offline gallery, before and
/// after the package is downloaded).
pub fn thumb_bytes(p: &Photo) -> &'static [u8] {
    macro_rules! thumb {
        ($id:literal) => {
            include_bytes!(concat!("../data/wallpaper-thumbs/", $id, ".jpg"))
        };
    }
    match p.id {
        "bromo" => thumb!("bromo"),
        "padar" => thumb!("padar"),
        "raja-ampat" => thumb!("raja-ampat"),
        "komodo" => thumb!("komodo"),
        "borobudur" => thumb!("borobudur"),
        "tegallalang" => thumb!("tegallalang"),
        "toba" => thumb!("toba"),
        "rinjani" => thumb!("rinjani"),
        "ijen" => thumb!("ijen"),
        "kelimutu" => thumb!("kelimutu"),
        "orangutan" => thumb!("orangutan"),
        "batur" => thumb!("batur"),
        "gosaikunda" => thumb!("gosaikunda"),
        "jokulsarlon" => thumb!("jokulsarlon"),
        "iguazu" => thumb!("iguazu"),
        "dune45" => thumb!("dune45"),
        "arashiyama" => thumb!("arashiyama"),
        "aurora" => thumb!("aurora"),
        "grand-canyon" => thumb!("grand-canyon"),
        "retriever" => thumb!("retriever"),
        "matterhorn" => thumb!("matterhorn"),
        "moraine" => thumb!("moraine"),
        "skogafoss" => thumb!("skogafoss"),
        _ => thumb!("kyoto"),
    }
}

/// Writes the bundled thumbnails where the Settings picture cache can
/// read them (`%APPDATA%\WinRust\wallpapers\thumbs\`), once per file.
/// Called from a background read, never from paint.
pub fn ensure_thumbs() -> Vec<Option<PathBuf>> {
    let Some(d) = appdata().map(|a| a.join(r"WinRust\wallpapers\thumbs")) else {
        return PHOTOS.iter().map(|_| None).collect();
    };
    let _ = std::fs::create_dir_all(&d);
    PHOTOS
        .iter()
        .map(|p| {
            let f = d.join(format!("{}.jpg", p.id));
            let bytes = thumb_bytes(p);
            let fresh = std::fs::read(&f).is_ok_and(|old| old == bytes);
            if !fresh && std::fs::write(&f, bytes).is_err() {
                return None;
            }
            Some(f)
        })
        .collect()
}

/// The credit manifest as text: one block per photo, for the folder and
/// for anyone auditing the licences offline.
pub fn manifest_text() -> String {
    let mut s = String::from(
        "Wallpaper foto asli - kredit dan lisensi\n\
         Sumber: Wikimedia Commons. Foto diunduh sebagai rendisi 1920 px;\n\
         thumbnail 480 px di aplikasi adalah hasil resize foto yang sama\n\
         (untuk CC BY-SA, resize itu berlisensi CC BY-SA yang sama).\n\n",
    );
    for p in &PHOTOS {
        s.push_str(&format!(
            "{}\n  {} - {}\n  Fotografer: {}\n  Lisensi: {} ({})\n  Sumber: {}\n  Berkas: {}.jpg, {} byte, SHA-256 {}\n\n",
            p.title, p.category, p.title_en, p.artist, p.license, p.license_url, p.source, p.id, p.bytes, p.sha256
        ));
    }
    s
}

/// Writes `manifest.txt` next to the pictures (idempotent).
pub fn ensure_manifest() -> Option<PathBuf> {
    let d = dir()?;
    std::fs::create_dir_all(&d).ok()?;
    let f = d.join("manifest.txt");
    let text = manifest_text();
    if std::fs::read_to_string(&f).ok().as_deref() != Some(text.as_str()) {
        std::fs::write(&f, text).ok()?;
    }
    Some(f)
}

/// True when the picture is on disk and is exactly the manifest's file
/// (size and SHA-256). This is the offline test: no network involved.
pub fn verified(p: &Photo) -> bool {
    path(p).is_some_and(|f| verify_file(p, &f))
}

fn verify_file(p: &Photo, f: &Path) -> bool {
    match std::fs::read(f) {
        Ok(data) => data.len() as u64 == p.bytes && crate::island_tabs::sha256_hex(&data) == p.sha256,
        Err(_) => false,
    }
}

/// How many of the 24 are verified on disk (the offline collection).
pub fn downloaded() -> usize {
    PHOTOS.iter().filter(|p| verified(p)).count()
}

/// Downloads one picture with the curl.exe that ships with Windows
/// (HTTPS only, Wikimedia's thumb server) into a `.part` file, verifies
/// size and SHA-256, and only then moves it into place. A mismatch or a
/// dead network leaves nothing half-applied behind; an already verified
/// file is returned without touching the network.
pub fn download(p: &Photo) -> io::Result<PathBuf> {
    let dst = path(p).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no APPDATA"))?;
    if verify_file(p, &dst) {
        return Ok(dst);
    }
    let d = dst.parent().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no folder"))?;
    std::fs::create_dir_all(d)?;
    let part = d.join(format!("{}.jpg.part", p.id));
    let _ = std::fs::remove_file(&part);
    fetch(p.url, &part)?;
    if !verify_file(p, &part) {
        let _ = std::fs::remove_file(&part);
        return Err(io::Error::new(io::ErrorKind::InvalidData, "downloaded photo failed its SHA-256 check"));
    }
    std::fs::rename(&part, &dst)?;
    let _ = ensure_manifest();
    Ok(dst)
}

fn fetch(url: &str, dst: &Path) -> io::Result<()> {
    use std::os::windows::process::CommandExt;
    if !url.starts_with("https://thumb.wikimedia.org/") {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "photo URL is not Wikimedia's thumb server"));
    }
    let curl = PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into())).join(r"System32\curl.exe");
    let out = std::process::Command::new(curl)
        .args(["-fsSL", "--proto", "=https", "--max-time", "120", "--max-filesize", "8388608", "-o"])
        .arg(dst)
        .arg(url)
        .creation_flags(0x0800_0000)
        .output()?;
    if out.status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("download failed ({})", out.status)))
    }
}

/// Downloads whatever of the package is missing, in order, reporting
/// `(done, total)` after each. Stops at the first failure with the
/// count that did land, so a dropped connection keeps its progress.
pub fn download_all(mut progress: impl FnMut(usize, usize)) -> io::Result<usize> {
    let mut done = 0;
    for p in &PHOTOS {
        download(p)?;
        done += 1;
        progress(done, PHOTOS.len());
    }
    Ok(done)
}

/// Puts a verified picture on the desktop (every display, fill). The
/// caller pins it as the user's manual choice; this only paints it.
/// Refuses a file that is not the manifest's picture.
pub fn apply(p: &Photo) -> io::Result<PathBuf> {
    let f = path(p).filter(|f| verify_file(p, f)).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "photo is not downloaded yet"))?;
    let _ = crate::wallpaper::set_fit(crate::wallpaper::Fit::Fill);
    if crate::wallpaper::set_for_monitor(None, &f) || crate::wallpaper::set_system(&f) {
        Ok(f)
    } else {
        Err(io::Error::new(io::ErrorKind::PermissionDenied, "Windows refused the wallpaper change"))
    }
}

/// The photos a filter chip shows: `None` is Semua, `Some("Koleksiku")`
/// the downloaded ones, anything else that category.
pub fn filtered(category: Option<&str>) -> Vec<&'static Photo> {
    match category {
        None => PHOTOS.iter().collect(),
        Some("Koleksiku") => PHOTOS.iter().filter(|p| verified(p)).collect(),
        Some(c) => PHOTOS.iter().filter(|p| p.category == c).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_is_complete_and_honest() {
        assert_eq!(PHOTOS.len(), 24);
        let mut ids: Vec<&str> = PHOTOS.iter().map(|p| p.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 24, "ids are unique");
        for p in &PHOTOS {
            assert!(CATEGORIES.contains(&p.category), "{} category", p.id);
            assert!(!p.artist.is_empty() && !p.theme.is_empty(), "{} credit/theme", p.id);
            assert!(
                p.license == "CC0" || p.license.starts_with("CC BY ") || p.license.starts_with("CC BY-SA "),
                "{} licence {}",
                p.id,
                p.license
            );
            assert!(!p.license.contains("NC") && !p.license.contains("ND"), "{} licence terms", p.id);
            assert!(p.source.starts_with("https://commons.wikimedia.org/wiki/File:"), "{} source", p.id);
            assert!(p.url.starts_with("https://thumb.wikimedia.org/"), "{} url", p.id);
            assert!(p.bytes > 50_000 && p.bytes < 8_388_608, "{} bytes", p.id);
            assert_eq!(p.sha256.len(), 64, "{} hash", p.id);
            assert!(p.sha256.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()), "{} hash hex", p.id);
            // the bundled thumbnail is a real JPEG, small enough to ship
            let t = thumb_bytes(p);
            assert_eq!(&t[..2], b"\xFF\xD8", "{} thumbnail jpeg", p.id);
            assert!(t.len() < 120_000, "{} thumbnail {} bytes", p.id, t.len());
        }
        // twelve Indonesia, twelve the world; the package stays optional-sized
        assert_eq!(PHOTOS.iter().filter(|p| p.category == "Indonesia").count(), 7);
        assert!(package_bytes() > 10_000_000 && package_bytes() < 25_000_000, "package {} bytes", package_bytes());
        let text = manifest_text();
        for p in &PHOTOS {
            assert!(text.contains(p.artist) && text.contains(p.license) && text.contains(p.source), "{} in manifest", p.id);
        }
    }

    #[test]
    fn filters_and_verify() {
        assert_eq!(filtered(None).len(), 24);
        assert_eq!(filtered(Some("Hewan")).len(), 3);
        assert_eq!(filtered(Some("Gurun")).len(), 1);
        assert!(filtered(Some("TidakAda")).is_empty());
        // a file that is not the manifest's picture never verifies
        let p = &PHOTOS[0];
        let f = std::env::temp_dir().join(format!("winrust-gallery-verify-{}.jpg", std::process::id()));
        std::fs::write(&f, b"not the photo").unwrap();
        assert!(!verify_file(p, &f));
        let _ = std::fs::remove_file(f);
    }
}
