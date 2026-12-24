//! The help guide's brain: a catalog of the shell's features in everyday
//! words (Indonesian and English), a search that understands how people
//! actually ask ("azan", "jam tebal", "kucing di layar", "copy paste
//! hilang"), and the guided-demo model that walks a feature step by step
//! with a springing spotlight.
//!
//! Pure and standalone (`rustc --test help_guide.rs` works): no window, no
//! file, no clock. The UI (Settings help page, island Help tab, Start
//! search) renders `search` hits and drives `DemoSession`; wiring those
//! surfaces is a hook, noted at the bottom of this file. Texts are carried
//! as plain EN/ID pairs here because the catalog is data, not `t!` call
//! sites; other UI languages fall back to English, as elsewhere.
//!
//! Motion follows the Tepi direction: surfaces morph, they do not pop.
//! The demo spotlight is a spring toward the target rectangle, and the
//! explanation card is placed beside it without leaving the work area.

/// Where a feature lives / where a demo step points. The UI turns this
/// into a real window or rectangle; the model only names the place.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Target {
    Island,
    /// An island tab key (`music`, `prayer`, `today`, `timer`, `tools`,
    /// `control`, `system` — see `island_tabs::Tab::key`).
    IslandTab(&'static str),
    /// A rust-settings page slug (see `settings_nav::PAGES`).
    Settings(&'static str),
    Desktop,
    Dock,
    Bar,
    Start,
    Tray,
    Wallpaper,
    None,
}

/// What ends a demo step. `Next` is always available to the user (nobody
/// is trapped in a tour); the other events auto-advance only the step
/// that waits for them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Wait {
    Next,
    ClickTarget,
    ToggleOn,
    Observe(u16), // seconds to watch it happen
}

/// One guided-demo step, in both catalog languages.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct DemoStep {
    pub target: Target,
    pub wait: Wait,
    pub en: &'static str,
    pub id: &'static str,
}

const fn step(target: Target, wait: Wait, en: &'static str, id: &'static str) -> DemoStep {
    DemoStep { target, wait, en, id }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Category {
    Island,
    Widgets,
    Look,
    Media,
    Daily,
    System,
    Agent,
}

impl Category {
    pub const ALL: [Category; 7] = [
        Category::Island, Category::Widgets, Category::Look, Category::Media,
        Category::Daily, Category::System, Category::Agent,
    ];
    pub fn label_en(self) -> &'static str {
        match self {
            Category::Island => "Island",
            Category::Widgets => "Widgets",
            Category::Look => "Look & themes",
            Category::Media => "Music & media",
            Category::Daily => "Every day",
            Category::System => "System",
            Category::Agent => "Coding agents",
        }
    }
    pub fn label_id(self) -> &'static str {
        match self {
            Category::Island => "Pulau",
            Category::Widgets => "Widget",
            Category::Look => "Tampilan & tema",
            Category::Media => "Musik & media",
            Category::Daily => "Sehari-hari",
            Category::System => "Sistem",
            Category::Agent => "Agent coding",
        }
    }
}

/// One catalog entry. `keywords` are the everyday words people type, in
/// Indonesian and English mixed on purpose: search is language-blind, so
/// "azan" and "prayer" land on the same card.
#[derive(Clone, Copy, Debug)]
pub struct Feature {
    pub id: &'static str,
    pub category: Category,
    pub route: Target,
    /// Off until the user switches it on (the honest default for anything
    /// that polls, plays sound, or watches the screen).
    pub opt_in: bool,
    pub title_en: &'static str,
    pub title_id: &'static str,
    pub summary_en: &'static str,
    pub summary_id: &'static str,
    pub keywords: &'static [&'static str],
    pub demo: &'static [DemoStep],
}

use Category as C;
use Target as T;
use Wait as W;

/// The whole catalog, in the order a help page browses it.
pub const FEATURES: &[Feature] = &[
    Feature {
        id: "island", category: C::Island, route: T::Island, opt_in: false,
        title_en: "Dynamic Island", title_id: "Pulau dinamis",
        summary_en: "The pill at the top of the screen: music, timer, downloads and alerts morph open from it.",
        summary_id: "Pil di atas layar: musik, timer, unduhan, dan peringatan membuka membesar darinya.",
        keywords: &["island", "pulau", "notch", "pill", "pil atas", "dynamic island", "live activity", "aktivitas langsung"],
        demo: &[
            step(T::Island, W::Observe(3), "Watch the pill at the top centre of the screen.", "Perhatikan pil di tengah atas layar."),
            step(T::Island, W::ClickTarget, "Click it: it morphs open into tabs instead of popping a window.", "Klik pilnya: ia membesar jadi tab, bukan memunculkan jendela tiba-tiba."),
            step(T::Island, W::Next, "Click elsewhere and it springs back to a pill.", "Klik di tempat lain, pilnya menyusut kembali dengan gerakan pegas."),
        ],
    },
    Feature {
        id: "prayer-azan", category: C::Island, route: T::IslandTab("prayer"), opt_in: true,
        title_en: "Prayer times & adzan", title_id: "Jadwal sholat & azan",
        summary_en: "Offline prayer times for your city, the next prayer in the island, and your own adzan sound if you add one.",
        summary_id: "Jadwal sholat offline untuk kotamu, sholat berikutnya di pulau, dan suara azan pilihanmu sendiri bila ditambahkan.",
        keywords: &["azan", "adzan", "sholat", "salat", "jadwal sholat", "prayer", "prayer times", "imsak", "subuh", "maghrib", "isya", "dzuhur", "ashar", "hijriah", "hijri", "ibadah", "masjid"],
        demo: &[
            step(T::Settings("personalization"), W::ToggleOn, "Turn on the prayer tab and set your city (Jakarta is only the labelled default).", "Nyalakan tab ibadah dan atur kotamu (Jakarta hanya bawaan yang diberi label)."),
            step(T::IslandTab("prayer"), W::Observe(3), "Open the island's Prayer tab: today's times and the next prayer counting down.", "Buka tab Ibadah di pulau: jadwal hari ini dan hitung mundur sholat berikutnya."),
            step(T::Settings("personalization"), W::Next, "Want sound? Point it at your own adzan file; nothing is downloaded.", "Mau ada suara? Arahkan ke file azan milikmu sendiri; tidak ada yang diunduh."),
        ],
    },
    Feature {
        id: "big-clock", category: C::Widgets, route: T::Desktop, opt_in: true,
        title_en: "Big bold clock", title_id: "Jam tebal",
        summary_en: "A large, heavy-digit clock widget you can read across the room, placed anywhere on the desktop.",
        summary_id: "Widget jam angka besar dan tebal yang terbaca dari jauh, bisa ditaruh di mana saja di desktop.",
        keywords: &["jam tebal", "jam besar", "angka besar", "big clock", "bold clock", "large clock", "jam dinding", "jam digital besar", "clock widget"],
        demo: &[
            step(T::Settings("widgets"), W::ToggleOn, "Add a Clock widget and pick the Digital face.", "Tambahkan widget Jam lalu pilih tampilan Digital."),
            step(T::Desktop, W::ClickTarget, "Drag it where you like and scale it up; the digits stay bold.", "Seret ke tempat yang kamu mau dan perbesar; angkanya tetap tebal."),
            step(T::Desktop, W::Observe(3), "It ticks on the desktop, behind your windows when you work.", "Jamnya berjalan di desktop, di belakang jendelamu saat bekerja."),
        ],
    },
    Feature {
        id: "word-clock", category: C::Widgets, route: T::Desktop, opt_in: true,
        title_en: "Word clock", title_id: "Jam kata",
        summary_en: "The time spelled out in words, in your language: \"ten past five\".",
        summary_id: "Waktu ditulis dengan kata dalam bahasamu: \"jam lima lewat sepuluh\".",
        keywords: &["jam kata", "jam tulisan", "word clock", "jam huruf", "spelled time", "jam lima lewat"],
        demo: &[
            step(T::Settings("widgets"), W::ToggleOn, "Add a Clock widget and choose the Word face.", "Tambahkan widget Jam lalu pilih tampilan Kata."),
            step(T::Desktop, W::Observe(5), "It rewords itself every five minutes, like a person would say it.", "Kata-katanya berubah tiap lima menit, seperti orang menyebut waktu."),
        ],
    },
    Feature {
        id: "lyrics", category: C::Media, route: T::IslandTab("music"), opt_in: true,
        title_en: "Synced lyrics", title_id: "Lirik sinkron",
        summary_en: "Karaoke lyrics that sweep word by word with the song, from your own .lrc files in the Music folders.",
        summary_id: "Lirik karaoke yang menyapu kata demi kata mengikuti lagu, dari file .lrc milikmu di folder Musik.",
        keywords: &["lirik", "lyrics", "karaoke", "lirik lagu", "teks lagu", "synced lyrics", "lrc", "nyanyi", "sing along"],
        demo: &[
            step(T::IslandTab("music"), W::ClickTarget, "Play a song and open the island's Music tab.", "Putar lagu lalu buka tab Musik di pulau."),
            step(T::IslandTab("music"), W::Observe(5), "With a matching .lrc in Music, the current line sweeps as it is sung.", "Bila ada .lrc yang cocok di folder Musik, baris yang dinyanyikan tersapu mengikuti lagu."),
            step(T::Desktop, W::Next, "No file, no invented words: it says so plainly. Drop the .lrc beside the song.", "Tidak ada file, tidak ada kata karangan: ia mengatakannya apa adanya. Taruh .lrc di samping lagunya."),
        ],
    },
    Feature {
        id: "music-card", category: C::Media, route: T::IslandTab("music"), opt_in: false,
        title_en: "Music card", title_id: "Kartu musik",
        summary_en: "What is playing, its cover, and play/pause/skip without hunting for the player window.",
        summary_id: "Lagu yang sedang diputar, sampulnya, dan tombol putar/jeda/lewati tanpa mencari jendela pemutarnya.",
        keywords: &["musik", "music", "lagu", "song", "now playing", "sedang diputar", "spotify", "cover", "sampul album", "pause", "jeda lagu"],
        demo: &[
            step(T::Island, W::Observe(3), "Start any song: the island pill shows it is playing.", "Putar lagu apa pun: pil pulau menunjukkan lagu sedang berjalan."),
            step(T::IslandTab("music"), W::ClickTarget, "Open it for the cover and the controls.", "Buka untuk melihat sampul dan tombol kontrolnya."),
        ],
    },
    Feature {
        id: "pet", category: C::Daily, route: T::Desktop, opt_in: true,
        title_en: "Living pet", title_id: "Hewan peliharaan hidup",
        summary_en: "A cat or dog that roams the desktop, gets hungry, sleeps, and reacts to your focus sessions.",
        summary_id: "Kucing atau anjing yang berkeliaran di desktop, bisa lapar, tidur, dan bereaksi pada sesi fokusmu.",
        keywords: &["kucing", "anjing", "cat", "dog", "pet", "hewan", "peliharaan", "mascot", "maskot", "kasih makan", "feed the cat", "kucing di layar", "anjing di layar", "cat on screen"],
        demo: &[
            step(T::Settings("personalization"), W::ToggleOn, "Pick a cat or a dog and turn the pet on.", "Pilih kucing atau anjing lalu nyalakan hewannya."),
            step(T::Desktop, W::Observe(5), "It walks in and settles; it does not teleport.", "Ia berjalan masuk lalu menetap; tidak muncul tiba-tiba."),
            step(T::Desktop, W::ClickTarget, "Click it to feed, play, or let it sleep.", "Klik untuk memberi makan, mengajak main, atau menidurkannya."),
        ],
    },
    Feature {
        id: "focus", category: C::Daily, route: T::IslandTab("timer"), opt_in: true,
        title_en: "Focus & Pomodoro", title_id: "Fokus & Pomodoro",
        summary_en: "Timed focus sessions that quiet the shell; the pet notices when you drift to a video mid-session.",
        summary_id: "Sesi fokus berwaktu yang menenangkan tampilan; hewanmu sadar bila kamu kabur ke video di tengah sesi.",
        keywords: &["fokus", "focus", "pomodoro", "belajar", "study timer", "kerja fokus", "jangan ganggu", "do not disturb", "konsentrasi"],
        demo: &[
            step(T::IslandTab("timer"), W::ClickTarget, "Start a focus session from the island's Timer tab.", "Mulai sesi fokus dari tab Timer di pulau."),
            step(T::Island, W::Observe(3), "The pill counts down quietly; distractions are held back.", "Pilnya menghitung mundur dengan tenang; gangguan ditahan dulu."),
            step(T::IslandTab("timer"), W::Next, "End it any time; nothing is locked.", "Akhiri kapan saja; tidak ada yang dikunci."),
        ],
    },
    Feature {
        id: "countdown", category: C::Widgets, route: T::Dock, opt_in: true,
        title_en: "Countdown", title_id: "Hitung mundur",
        summary_en: "Days left to the day that matters: exam, trip, deadline, birthday.",
        summary_id: "Sisa hari menuju hari penting: ujian, perjalanan, tenggat, ulang tahun.",
        keywords: &["hitung mundur", "countdown", "hari h", "days left", "sisa hari", "deadline", "tenggat", "ujian", "exam"],
        demo: &[
            step(T::Settings("widgets"), W::ToggleOn, "Add a countdown with its date and name.", "Tambahkan hitung mundur dengan tanggal dan namanya."),
            step(T::Dock, W::Observe(3), "The pill beside the dock keeps the days in sight.", "Pil di samping dock menjaga sisa harinya tetap terlihat."),
        ],
    },
    Feature {
        id: "habit", category: C::Widgets, route: T::Dock, opt_in: true,
        title_en: "Habits", title_id: "Kebiasaan",
        summary_en: "Daily habits with streaks and a month view; one tap checks today in.",
        summary_id: "Kebiasaan harian dengan rentetan hari dan tampilan sebulan; satu ketuk menandai hari ini.",
        keywords: &["kebiasaan", "habit", "streak", "rentetan", "check in", "rutin", "olahraga tiap hari", "daily habit"],
        demo: &[
            step(T::Settings("widgets"), W::ToggleOn, "Name a habit, like reading or exercise.", "Beri nama kebiasaanmu, misalnya membaca atau olahraga."),
            step(T::Dock, W::ClickTarget, "Tap the ring on the pill to check today in.", "Ketuk cincin di pilnya untuk menandai hari ini selesai."),
            step(T::Dock, W::Observe(3), "Open the pill for the week, streak, and month history.", "Buka pilnya untuk melihat seminggu, rentetan, dan riwayat sebulan."),
        ],
    },
    Feature {
        id: "drink-water", category: C::Daily, route: T::Dock, opt_in: true,
        title_en: "Drink-water reminder", title_id: "Pengingat minum",
        summary_en: "A gentle ring that fills until it is time for a glass of water.",
        summary_id: "Cincin lembut yang terisi sampai waktunya segelas air.",
        keywords: &["minum", "air", "drink water", "hydration", "pengingat minum", "haus", "water reminder"],
        demo: &[
            step(T::Settings("widgets"), W::ToggleOn, "Turn the water tile on and set the interval.", "Nyalakan ubin air dan atur selang waktunya."),
            step(T::Dock, W::Observe(3), "The ring fills; tap it after drinking to restart it.", "Cincinnya terisi; ketuk setelah minum untuk memulai lagi."),
        ],
    },
    Feature {
        id: "weather", category: C::Widgets, route: T::Desktop, opt_in: true,
        title_en: "Weather", title_id: "Cuaca",
        summary_en: "Today's weather for your place, and a wallpaper that can follow rain or sun.",
        summary_id: "Cuaca hari ini di tempatmu, dan wallpaper yang bisa mengikuti hujan atau cerah.",
        keywords: &["cuaca", "weather", "hujan", "rain", "panas", "forecast", "prakiraan", "suhu", "temperature"],
        demo: &[
            step(T::Settings("widgets"), W::ToggleOn, "Set your place (or allow automatic location) and add the weather card.", "Atur tempatmu (atau izinkan lokasi otomatis) lalu tambahkan kartu cuaca."),
            step(T::Desktop, W::Observe(3), "The card shows the sky as it is; stale data is labelled stale.", "Kartunya menunjukkan langit apa adanya; data lama diberi label lama."),
        ],
    },
    Feature {
        id: "calendar-agenda", category: C::Daily, route: T::IslandTab("today"), opt_in: true,
        title_en: "Calendar & agenda", title_id: "Kalender & agenda",
        summary_en: "Your day at a glance: calendar, agenda from your own .ics file, tasks, and Indonesian holidays.",
        summary_id: "Harimu sekilas: kalender, agenda dari file .ics milikmu, tugas, dan hari libur Indonesia.",
        keywords: &["kalender", "calendar", "agenda", "jadwal", "schedule", "hari libur", "holiday", "tugas", "tasks", "tanggal merah"],
        demo: &[
            step(T::IslandTab("today"), W::ClickTarget, "Open the island's Today tab.", "Buka tab Hari Ini di pulau."),
            step(T::Settings("personalization"), W::Next, "Point it at your .ics agenda and tasks file; both stay local.", "Arahkan ke file agenda .ics dan file tugasmu; keduanya tetap lokal."),
        ],
    },
    Feature {
        id: "notes", category: C::Widgets, route: T::Desktop, opt_in: true,
        title_en: "Sticky notes", title_id: "Catatan tempel",
        summary_en: "A note card on the desktop for the thing you must not forget today.",
        summary_id: "Kartu catatan di desktop untuk hal yang tidak boleh lupa hari ini.",
        keywords: &["catatan", "note", "sticky note", "tempel", "memo", "pengingat tulisan", "jangan lupa"],
        demo: &[
            step(T::Settings("widgets"), W::ToggleOn, "Add a Note widget.", "Tambahkan widget Catatan."),
            step(T::Desktop, W::ClickTarget, "Click it and type; it saves as you write.", "Klik lalu ketik; tersimpan sambil kamu menulis."),
        ],
    },
    Feature {
        id: "live-wallpaper", category: C::Look, route: T::Wallpaper, opt_in: true,
        title_en: "Live wallpaper", title_id: "Wallpaper hidup",
        summary_en: "Video, GIF, or a drawn scene behind your icons, pausing itself on battery or fullscreen.",
        summary_id: "Video, GIF, atau adegan gambar di belakang ikonmu, berhenti sendiri saat baterai atau layar penuh.",
        keywords: &["wallpaper hidup", "live wallpaper", "video wallpaper", "wallpaper bergerak", "gif wallpaper", "latar bergerak", "animated background"],
        demo: &[
            step(T::Settings("wallpaper"), W::ClickTarget, "Pick a video, GIF, or a built-in scene.", "Pilih video, GIF, atau adegan bawaan."),
            step(T::Wallpaper, W::Observe(5), "It plays behind the icons and rests when a game takes the screen.", "Ia berjalan di belakang ikon dan beristirahat saat game mengambil layar."),
        ],
    },
    Feature {
        id: "themes-glass", category: C::Look, route: T::Settings("theme"), opt_in: false,
        title_en: "Themes & glass", title_id: "Tema & kaca",
        summary_en: "One look across bar, island, dock, and settings: glass, colours, corners, and one-file themes.",
        summary_id: "Satu tampilan untuk bar, pulau, dock, dan pengaturan: kaca, warna, sudut, dan tema satu file.",
        keywords: &["tema", "theme", "glass", "kaca", "warna", "colour", "color", "gelap", "dark mode", "mode gelap", "terang", "light mode", "sudut membulat", "rounded"],
        demo: &[
            step(T::Settings("theme"), W::ClickTarget, "Pick a theme; every surface follows at once.", "Pilih tema; semua permukaan mengikuti sekaligus."),
            step(T::Bar, W::Observe(3), "Bar, island, and dock share the same glass and corners.", "Bar, pulau, dan dock memakai kaca dan sudut yang sama."),
        ],
    },
    Feature {
        id: "dock", category: C::Look, route: T::Dock, opt_in: true,
        title_en: "macOS-style dock", title_id: "Dock ala macOS",
        summary_en: "A floating dock whose icons swell as the pointer passes, with stacks and widget pills beside it.",
        summary_id: "Dock melayang yang ikonnya membesar saat penunjuk lewat, dengan tumpukan folder dan pil widget di sampingnya.",
        keywords: &["dock", "macos", "mac dock", "ikon membesar", "magnify", "floating dock", "dock melayang", "taskbar mac"],
        demo: &[
            step(T::Settings("personalization"), W::ToggleOn, "Switch the shell preset to macOS, or just the dock on.", "Ganti preset tampilan ke macOS, atau nyalakan docknya saja."),
            step(T::Dock, W::Observe(5), "Slide the pointer along it: icons wave up and settle as one motion.", "Geser penunjuk di sepanjang dock: ikon naik bergelombang lalu menetap sebagai satu gerakan."),
        ],
    },
    Feature {
        id: "morph-bar", category: C::Widgets, route: T::Dock, opt_in: true,
        title_en: "Morphing widget bar", title_id: "Bar widget berubah bentuk",
        summary_en: "A corner pill that springs open into a tile bar: music, weather, habits, wallpapers, profiles.",
        summary_id: "Pil di sudut yang membesar jadi bar ubin: musik, cuaca, kebiasaan, wallpaper, profil.",
        keywords: &["morph", "widget bar", "bar widget", "tiles", "ubin", "profil widget", "corner pill", "pil sudut"],
        demo: &[
            step(T::Settings("widgets"), W::ToggleOn, "Turn the morphing bar on.", "Nyalakan bar berubah bentuk."),
            step(T::Dock, W::ClickTarget, "Click the corner pill: it morphs into the full tile bar.", "Klik pil di sudut: ia berubah jadi bar ubin penuh."),
            step(T::Dock, W::Next, "Switch profiles for work and rest tile sets.", "Ganti profil untuk set ubin kerja dan santai."),
        ],
    },
    Feature {
        id: "desktop-widgets", category: C::Widgets, route: T::Desktop, opt_in: true,
        title_en: "Desktop widgets", title_id: "Widget desktop",
        summary_en: "Clock, calendar, weather, music, photo, system and more, any size, any tilt, anywhere.",
        summary_id: "Jam, kalender, cuaca, musik, foto, sistem, dan lainnya, ukuran bebas, miring bebas, di mana saja.",
        keywords: &["widget", "widgets", "kartu desktop", "desktop card", "atur widget", "arrange widgets", "racikan", "layout widget"],
        demo: &[
            step(T::Settings("widgets"), W::ToggleOn, "Add the cards you want.", "Tambahkan kartu yang kamu mau."),
            step(T::Desktop, W::ClickTarget, "Drag, resize, and tilt them; the arrangement can be exported.", "Seret, ubah ukuran, dan miringkan; susunannya bisa diekspor."),
        ],
    },
    Feature {
        id: "clipboard", category: C::System, route: T::Settings("clipboard"), opt_in: true,
        title_en: "Clipboard history", title_id: "Riwayat papan klip",
        summary_en: "Win+V lists what you copied before, searchable, with pins for the keepers.",
        summary_id: "Win+V menampilkan yang pernah kamu salin, bisa dicari, dengan sematan untuk yang penting.",
        keywords: &["clipboard", "papan klip", "copy paste", "salin tempel", "riwayat salin", "win v", "copied text", "teks tersalin"],
        demo: &[
            step(T::Settings("clipboard"), W::ToggleOn, "Turn clipboard history on.", "Nyalakan riwayat papan klip."),
            step(T::None, W::Observe(3), "Copy two things, then press Win+V and pick the older one.", "Salin dua hal, lalu tekan Win+V dan pilih yang lebih lama."),
        ],
    },
    Feature {
        id: "screenshot", category: C::System, route: T::Bar, opt_in: false,
        title_en: "Screenshot & snip", title_id: "Tangkapan layar",
        summary_en: "Region, window, or full screen, with pen, box, arrow, blur, pin, and save.",
        summary_id: "Area, jendela, atau layar penuh, dengan pena, kotak, panah, buram, semat, dan simpan.",
        keywords: &["screenshot", "tangkapan layar", "snip", "capture", "foto layar", "print screen", "prtsc", "crop layar"],
        demo: &[
            step(T::None, W::Observe(3), "Press Win+Shift+S and drag a region.", "Tekan Win+Shift+S lalu seret area yang diinginkan."),
            step(T::None, W::Next, "Annotate it, pin it above other windows, or save it.", "Beri coretan, sematkan di atas jendela lain, atau simpan."),
        ],
    },
    Feature {
        id: "screen-record", category: C::System, route: T::IslandTab("tools"), opt_in: true,
        title_en: "Screen recorder", title_id: "Perekam layar",
        summary_en: "Record the screen from the island's Tools; a REC pill stays visible while it runs.",
        summary_id: "Rekam layar dari tab Alat di pulau; pil REC tetap terlihat selama merekam.",
        keywords: &["rekam layar", "record screen", "screen recorder", "video layar", "rec", "rekaman"],
        demo: &[
            step(T::IslandTab("tools"), W::ClickTarget, "Start recording from the island's Tools tab.", "Mulai merekam dari tab Alat di pulau."),
            step(T::Island, W::Observe(3), "The REC pill shows it is running; click it to stop and save.", "Pil REC menunjukkan perekaman berjalan; klik untuk berhenti dan menyimpan."),
        ],
    },
    Feature {
        id: "timer", category: C::Island, route: T::IslandTab("timer"), opt_in: false,
        title_en: "Timer & stopwatch", title_id: "Timer & stopwatch",
        summary_en: "Countdowns and a stopwatch living in the island pill, with laps.",
        summary_id: "Hitung mundur dan stopwatch di pil pulau, lengkap dengan catatan putaran.",
        keywords: &["timer", "stopwatch", "penghitung waktu", "alarm dapur", "kitchen timer", "lap", "putaran"],
        demo: &[
            step(T::IslandTab("timer"), W::ClickTarget, "Set a timer or start the stopwatch.", "Atur timer atau mulai stopwatch."),
            step(T::Island, W::Observe(3), "Close the island: the pill keeps the time in sight.", "Tutup pulaunya: pilnya menjaga waktunya tetap terlihat."),
        ],
    },
    Feature {
        id: "agent-activity", category: C::Agent, route: T::Island, opt_in: true,
        title_en: "Coding agent activity", title_id: "Aktivitas agent coding",
        summary_en: "Claude Code, Codex, Gemini, Antigravity, Copilot, or Cursor report progress, ask questions with pictures, and notify you in the island.",
        summary_id: "Claude Code, Codex, Gemini, Antigravity, Copilot, atau Cursor melaporkan progres, bertanya dengan gambar, dan memberi kabar di pulau.",
        keywords: &["agent", "claude", "codex", "gemini", "antigravity", "copilot", "cursor", "ai coding", "mcp", "agent selesai", "agent bertanya"],
        demo: &[
            step(T::Settings("personalization"), W::ClickTarget, "Copy the ready prompt for your agent into its rules file.", "Salin prompt siap pakai untuk agentmu ke file aturannya."),
            step(T::Island, W::Observe(5), "When the agent works, asks, or finishes, the island morphs to show it.", "Saat agent bekerja, bertanya, atau selesai, pulau berubah bentuk menampilkannya."),
            step(T::Island, W::Next, "Questions can carry a screenshot; answer right from the island.", "Pertanyaan bisa membawa tangkapan layar; jawab langsung dari pulau."),
        ],
    },
    Feature {
        id: "help-guide", category: C::Daily, route: T::Settings("about"), opt_in: false,
        title_en: "Help & guided demos", title_id: "Bantuan & demo terpandu",
        summary_en: "Search features in everyday words and let the guide walk you through each one.",
        summary_id: "Cari fitur dengan kata sehari-hari dan biarkan panduan menemanimu mencobanya satu per satu.",
        keywords: &["bantuan", "help", "tutorial", "cara pakai", "panduan", "guide", "demo", "gimana caranya", "how to"],
        demo: &[
            step(T::Settings("about"), W::ClickTarget, "Type what you want in your own words, like \"azan\" or \"jam tebal\".", "Ketik yang kamu mau dengan katamu sendiri, misalnya \"azan\" atau \"jam tebal\"."),
            step(T::None, W::Observe(3), "Pick a result and follow the spotlight steps.", "Pilih hasil lalu ikuti langkah sorotannya."),
        ],
    },
    Feature {
        id: "hot-corners", category: C::System, route: T::Desktop, opt_in: true,
        title_en: "Hot corners", title_id: "Sudut layar aktif",
        summary_en: "Push the pointer into a corner to open Mission Control, Launchpad, or lock the screen.",
        summary_id: "Dorong penunjuk ke sudut layar untuk membuka Mission Control, Launchpad, atau mengunci layar.",
        keywords: &["hot corner", "sudut layar", "pojok layar", "mission control", "launchpad", "kunci layar", "lock screen"],
        demo: &[
            step(T::Settings("personalization"), W::ToggleOn, "Assign an action to a corner.", "Tetapkan aksi untuk satu sudut."),
            step(T::Desktop, W::Observe(3), "Push the pointer into that corner and watch it open.", "Dorong penunjuk ke sudut itu dan lihat ia membuka."),
        ],
    },
    Feature {
        id: "cursor", category: C::Look, route: T::Settings("personalization"), opt_in: true,
        title_en: "Cursor themes", title_id: "Tema kursor",
        summary_en: "A cursor that matches the theme, with its own loading animation.",
        summary_id: "Kursor yang sejalan dengan tema, dengan animasi memuatnya sendiri.",
        keywords: &["kursor", "cursor", "pointer", "penunjuk mouse", "mouse pointer", "loading animation", "animasi loading"],
        demo: &[
            step(T::Settings("personalization"), W::ClickTarget, "Pick a cursor set.", "Pilih set kursor."),
            step(T::Desktop, W::Observe(3), "Move and wait: the loading state animates in theme.", "Gerakkan dan tunggu: keadaan memuat beranimasi sesuai tema."),
        ],
    },
    Feature {
        id: "start-search", category: C::System, route: T::Start, opt_in: false,
        title_en: "Start & search", title_id: "Mulai & pencarian",
        summary_en: "Pinned apps, groups, and a search that finds apps and files by a few letters.",
        summary_id: "Aplikasi tersemat, grup, dan pencarian yang menemukan aplikasi dan file dari beberapa huruf.",
        keywords: &["start menu", "menu mulai", "cari aplikasi", "search apps", "spotlight", "pencarian", "pinned", "tersemat"],
        demo: &[
            step(T::Start, W::ClickTarget, "Open Start and type the first letters of an app.", "Buka Mulai lalu ketik huruf awal sebuah aplikasi."),
            step(T::Start, W::Next, "Pin the keepers; group them by dragging one onto another.", "Sematkan yang penting; kelompokkan dengan menyeret satu ke yang lain."),
        ],
    },
    Feature {
        id: "quick-settings", category: C::System, route: T::Tray, opt_in: false,
        title_en: "Quick settings", title_id: "Pengaturan cepat",
        summary_en: "Wi-Fi, Bluetooth, volume, brightness, and battery in one panel from the bar.",
        summary_id: "Wi-Fi, Bluetooth, volume, kecerahan, dan baterai dalam satu panel dari bar.",
        keywords: &["wifi", "bluetooth", "volume", "suara", "kecerahan", "brightness", "quick settings", "pengaturan cepat", "speaker", "headset"],
        demo: &[
            step(T::Tray, W::ClickTarget, "Click the status icons on the bar.", "Klik ikon status di bar."),
            step(T::Tray, W::Observe(3), "Toggle, slide, done; the panel springs shut.", "Nyalakan, geser, selesai; panelnya menutup dengan pegas."),
        ],
    },
    Feature {
        id: "battery-system", category: C::System, route: T::IslandTab("system"), opt_in: false,
        title_en: "Battery & system", title_id: "Baterai & sistem",
        summary_en: "Battery, CPU, memory, and disk at a glance, with honest numbers only.",
        summary_id: "Baterai, CPU, memori, dan disk sekilas, hanya angka yang jujur.",
        keywords: &["baterai", "battery", "cpu", "ram", "memori", "memory", "disk", "penyimpanan penuh", "storage", "sistem"],
        demo: &[
            step(T::IslandTab("system"), W::ClickTarget, "Open the island's System tab.", "Buka tab Sistem di pulau."),
            step(T::IslandTab("system"), W::Observe(3), "What you see is measured, never invented.", "Yang kamu lihat hasil pengukuran, bukan karangan."),
        ],
    },
    Feature {
        id: "file-send-qr", category: C::System, route: T::IslandTab("tools"), opt_in: true,
        title_en: "Send file & QR", title_id: "Kirim file & QR",
        summary_en: "Share a file on your own network or show a QR code, straight from the island's Tools.",
        summary_id: "Bagikan file di jaringanmu sendiri atau tampilkan kode QR, langsung dari tab Alat di pulau.",
        keywords: &["kirim file", "send file", "qr", "qr code", "kode qr", "share file", "berbagi file", "lan"],
        demo: &[
            step(T::IslandTab("tools"), W::ClickTarget, "Open Tools and pick the file or text.", "Buka Alat lalu pilih file atau teksnya."),
            step(T::IslandTab("tools"), W::Observe(3), "The other device confirms before anything moves.", "Perangkat lain mengonfirmasi sebelum apa pun berpindah."),
        ],
    },
    Feature {
        id: "otp", category: C::System, route: T::Island, opt_in: true,
        title_en: "One-time code copy", title_id: "Salin kode OTP",
        summary_en: "A verification code in a notification is spotted and offered for one-tap copy.",
        summary_id: "Kode verifikasi di notifikasi dikenali dan ditawarkan untuk disalin sekali ketuk.",
        keywords: &["otp", "kode verifikasi", "verification code", "kode sekali pakai", "one time code", "2fa"],
        demo: &[
            step(T::Settings("personalization"), W::ToggleOn, "Turn the code helper on.", "Nyalakan pembantu kode."),
            step(T::Island, W::Observe(3), "When a code arrives, the island offers to copy it; it never sends it anywhere.", "Saat kode tiba, pulau menawarkan menyalinnya; kode tidak dikirim ke mana pun."),
        ],
    },
    Feature {
        id: "settings-backup", category: C::System, route: T::Settings("about"), opt_in: false,
        title_en: "Settings backup", title_id: "Cadangan pengaturan",
        summary_en: "Export your whole look and switches to one file, import it on another PC.",
        summary_id: "Ekspor seluruh tampilan dan sakelarmu ke satu file, impor di PC lain.",
        keywords: &["backup", "cadangan", "export settings", "ekspor pengaturan", "import", "pindah pc", "restore"],
        demo: &[
            step(T::Settings("about"), W::ClickTarget, "Export the backup file and keep it somewhere safe.", "Ekspor file cadangannya dan simpan di tempat aman."),
            step(T::Settings("about"), W::Next, "Importing shows what will change before it applies.", "Saat impor, perubahan ditampilkan dulu sebelum diterapkan."),
        ],
    },
    Feature {
        id: "point-ask", category: C::System, route: T::None, opt_in: false,
        title_en: "Ask about a screen area", title_id: "Tanya tentang area layar",
        summary_en: "Press Win+Shift+Q (changeable in Shortcuts), drag over any part of the screen, and the capture is saved and copied so you can paste it into a chat. No answer is invented on the spot.",
        summary_id: "Tekan Win+Shift+Q (bisa diubah di Pintasan), seret di bagian layar mana pun, tangkapannya disimpan dan disalin untuk ditempel ke chat. Tidak ada jawaban karangan di tempat.",
        keywords: &["tanya layar", "point ask", "ask screen", "tangkap area", "screenshot tanya", "win shift q", "area layar"],
        demo: &[
            step(T::None, W::Next, "Press Win+Shift+Q anywhere, then drag a rectangle over the part you mean. A plain click takes a fixed area around the pointer.", "Tekan Win+Shift+Q di mana pun, lalu seret persegi di bagian yang kamu maksud. Klik biasa mengambil area tetap di sekitar penunjuk."),
            step(T::None, W::Next, "The capture lands in your WinRust point-ask folder and on the clipboard, ready to paste with your question.", "Tangkapannya masuk folder point-ask WinRust dan clipboard, siap ditempel bersama pertanyaanmu."),
        ],
    },
    Feature {
        id: "perf-log", category: C::System, route: T::Settings("widgets"), opt_in: true,
        title_en: "Performance measurement log", title_id: "Log pengukuran performa",
        summary_en: "While on, the bar, island and dock frame times and the shell process CPU are measured and written to a capped log in your local app data. Off records nothing.",
        summary_id: "Saat menyala, waktu frame bar, pulau, dan dock serta CPU proses shell diukur dan ditulis ke log terbatas di data aplikasi lokalmu. Mati berarti tidak ada yang dicatat.",
        keywords: &["perf", "performa", "frame time", "cpu log", "log pengukuran", "measurement", "fps", "berat", "lambat"],
        demo: &[
            step(T::Settings("widgets"), W::ToggleOn, "Turn the measurement log on in Settings, then use the shell normally for a minute.", "Nyalakan log pengukuran di Pengaturan, lalu pakai shell seperti biasa selama semenit."),
            step(T::Settings("widgets"), W::Observe(3), "The same row then shows the last measured average and worst frame per surface, and the process CPU.", "Baris yang sama lalu menampilkan rata-rata dan frame terburuk terakhir per permukaan, serta CPU prosesnya."),
        ],
    },
];

/// Registered window message the Settings guide sends the island for
/// Try now: `wparam` is the island tab index in
/// `island_tabs::Tab::ALL` order, or `usize::MAX` for "just open".
/// Settings is not elevated and the topbar is, so the island allows
/// this message through UIPI explicitly.
pub const GUIDE_ISLAND_MSG: &str = "WinRustGuideIsland";

/// Tab index for a demo target key, in `island_tabs::Tab::ALL` order
/// (music, prayer, today, timer, tools, control, system).
pub fn island_tab_index(key: &str) -> Option<usize> {
    ["music", "prayer", "today", "timer", "tools", "control", "system"].iter().position(|k| *k == key)
}

pub fn feature(id: &str) -> Option<&'static Feature> {
    FEATURES.iter().find(|f| f.id == id)
}

pub fn browse(category: Category) -> Vec<&'static Feature> {
    FEATURES.iter().filter(|f| f.category == category).collect()
}

// ---------- everyday-language search ----------

/// Lower-case, fold common accents, punctuation to spaces. The same
/// meeting point as `media_extras::norm_name`, kept local so this file
/// stays standalone-testable.
pub fn norm(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        let folded = match c {
            'à'..='å' | 'À'..='Å' => 'a',
            'è'..='ë' | 'È'..='Ë' => 'e',
            'ì'..='ï' | 'Ì'..='Ï' => 'i',
            'ò'..='ö' | 'Ò'..='Ö' => 'o',
            'ù'..='ü' | 'Ù'..='Ü' => 'u',
            'ñ' | 'Ñ' => 'n',
            'ç' | 'Ç' => 'c',
            _ => c,
        };
        if folded.is_alphanumeric() {
            out.extend(folded.to_lowercase());
        } else if !out.ends_with(' ') && !out.is_empty() {
            out.push(' ');
        }
    }
    out.trim().to_string()
}

/// Words that mean the same thing to the person typing. A query token
/// expands to its whole group, so "adzan", "sholat", and "prayer" all
/// search as one idea. Groups stay small and everyday on purpose.
const SYNONYMS: &[&[&str]] = &[
    &["azan", "adzan", "sholat", "salat", "prayer", "ibadah"],
    &["tebal", "besar", "bold", "big", "large", "gede"],
    &["jam", "clock", "waktu", "time"],
    &["kucing", "anjing", "cat", "dog", "pet", "hewan", "peliharaan"],
    &["lirik", "lyrics", "karaoke", "lagu", "song", "musik", "music"],
    &["salin", "copy", "tempel", "paste", "clipboard"],
    &["rekam", "record", "recording"],
    &["tangkapan", "screenshot", "snip", "capture"],
    &["cuaca", "weather", "hujan", "rain"],
    &["baterai", "battery"],
    &["suara", "volume", "speaker", "audio"],
    &["catatan", "note", "memo"],
    &["kebiasaan", "habit", "streak", "rutin"],
    &["minum", "drink", "air", "water", "haus"],
    &["fokus", "focus", "pomodoro", "belajar", "study"],
    &["tema", "theme", "kaca", "glass", "warna", "color", "colour"],
    &["kursor", "cursor", "pointer"],
    &["bantuan", "help", "tutorial", "panduan", "guide"],
    &["kalender", "calendar", "agenda", "jadwal", "schedule"],
    &["pulau", "island", "notch"],
    &["cadangan", "backup", "ekspor", "export"],
    &["kirim", "send", "berbagi", "share"],
];

fn expansions(token: &str) -> Vec<&str> {
    let mut out = vec![token];
    for group in SYNONYMS {
        if group.contains(&token) {
            for w in *group {
                if !out.contains(w) {
                    out.push(w);
                }
            }
        }
    }
    out
}

/// Edit distance, capped: only "is it within one typo" matters here.
fn one_typo(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a.len().abs_diff(b.len()) > 1 || a.len() < 5 {
        return false;
    }
    let mut edits = 0;
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if a[i] == b[j] {
            i += 1;
            j += 1;
        } else {
            edits += 1;
            if edits > 1 {
                return false;
            }
            if a.len() > b.len() {
                i += 1;
            } else if b.len() > a.len() {
                j += 1;
            } else {
                i += 1;
                j += 1;
            }
        }
    }
    edits + (a.len() - i) + (b.len() - j) <= 1
}

#[derive(Clone, Copy, Debug)]
pub struct Hit {
    pub feature: &'static Feature,
    pub score: u32,
}

/// How one query token scores against one text field: exact word beats
/// prefix beats one typo; 0 = absent.
fn token_score(token: &str, field_norm: &str, exact: u32) -> u32 {
    let mut best = 0;
    for word in field_norm.split(' ') {
        if word == token {
            return exact;
        }
        if word.len() > token.len() && word.starts_with(token) && token.len() >= 3 {
            best = best.max(exact * 3 / 5);
        } else if one_typo(token, word) {
            best = best.max(exact / 2);
        }
    }
    best
}

/// Search the catalog the way a person asks. Every query token should
/// land somewhere (synonyms count); a hit needs at least half its tokens
/// matched, so "jam tebal" cannot drown in every clock. Empty query =
/// the browse order. Ties keep catalog order.
pub fn search(query: &str, limit: usize) -> Vec<Hit> {
    let q = norm(query);
    if q.is_empty() {
        return FEATURES.iter().take(limit).map(|feature| Hit { feature, score: 0 }).collect();
    }
    // glue words carry no meaning ("anjing di layar" is about the dog)
    const STOP: &[&str] = &["di", "ke", "dari", "yang", "dan", "atau", "untuk", "dengan", "saya", "aku", "the", "a", "an", "on", "in", "of", "to", "my", "me", "is", "it"];
    let mut tokens: Vec<&str> = q.split(' ').filter(|t| !STOP.contains(t)).collect();
    if tokens.is_empty() {
        tokens = q.split(' ').collect();
    }
    let mut hits: Vec<(usize, Hit)> = Vec::new();
    for (order, f) in FEATURES.iter().enumerate() {
        let title = format!("{} {}", norm(f.title_en), norm(f.title_id));
        let keys = f.keywords.iter().map(|k| norm(k)).collect::<Vec<_>>().join(" ");
        let summary = format!("{} {}", norm(f.summary_en), norm(f.summary_id));
        let mut score = 0u32;
        let mut matched = 0usize;
        // the whole phrase, as typed, in a title or a keyword phrase
        if title.contains(&q) {
            score += 120;
        }
        if f.keywords.iter().any(|k| norm(k) == q) {
            score += 110;
        }
        for token in &tokens {
            let mut best = 0;
            for cand in expansions(token) {
                // the typed word itself outranks its synonyms a little
                let weight = if cand == *token { 10 } else { 8 };
                best = best
                    .max(token_score(cand, &title, 40) * weight / 10)
                    .max(token_score(cand, &keys, 34) * weight / 10)
                    .max(token_score(cand, &summary, 10) * weight / 10);
            }
            if best > 0 {
                matched += 1;
                score += best;
            }
        }
        if matched * 2 >= tokens.len() && score > 0 {
            hits.push((order, Hit { feature: f, score }));
        }
    }
    hits.sort_by(|a, b| b.1.score.cmp(&a.1.score).then(a.0.cmp(&b.0)));
    hits.into_iter().take(limit).map(|(_, h)| h).collect()
}

// ---------- guided demo ----------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DemoEvent {
    Next,
    Back,
    TargetClicked,
    ToggledOn,
    Observed, // the Observe seconds ran out
    Skip,
    Restart,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DemoState {
    Running,
    Done,
    Skipped,
}

/// One run through a feature's demo. The UI shows `current`, moves the
/// spotlight spring to the step's target, and feeds events back.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct DemoSession {
    pub feature_id: &'static str,
    pub step: usize,
    pub state: DemoState,
}

impl DemoSession {
    pub fn start(feature_id: &'static str) -> Option<DemoSession> {
        feature(feature_id).map(|_| DemoSession { feature_id, step: 0, state: DemoState::Running })
    }

    pub fn feature(&self) -> &'static Feature {
        feature(self.feature_id).expect("a session only starts on a catalog feature")
    }

    pub fn current(&self) -> Option<&'static DemoStep> {
        if self.state != DemoState::Running {
            return None;
        }
        self.feature().demo.get(self.step)
    }

    /// 0..=1 through the steps; Done is exactly 1.
    pub fn progress(&self) -> f32 {
        let total = self.feature().demo.len().max(1);
        match self.state {
            DemoState::Done => 1.0,
            _ => self.step as f32 / total as f32,
        }
    }

    fn advance(&mut self) {
        if self.step + 1 >= self.feature().demo.len() {
            self.state = DemoState::Done;
            self.step = self.feature().demo.len().saturating_sub(1);
        } else {
            self.step += 1;
        }
    }

    /// Feed one event; returns true when anything changed (repaint).
    /// Auto-events only advance the step waiting for them, so a stray
    /// click elsewhere never skips an explanation.
    pub fn event(&mut self, ev: DemoEvent) -> bool {
        match ev {
            DemoEvent::Restart => {
                let changed = self.step != 0 || self.state != DemoState::Running;
                self.step = 0;
                self.state = DemoState::Running;
                changed
            }
            DemoEvent::Skip => {
                let changed = self.state == DemoState::Running;
                if changed {
                    self.state = DemoState::Skipped;
                }
                changed
            }
            _ if self.state != DemoState::Running => false,
            DemoEvent::Next => {
                self.advance();
                true
            }
            DemoEvent::Back => {
                if self.step == 0 {
                    false
                } else {
                    self.step -= 1;
                    true
                }
            }
            DemoEvent::TargetClicked | DemoEvent::ToggledOn | DemoEvent::Observed => {
                let waits = matches!(
                    (self.current().map(|s| s.wait), ev),
                    (Some(W::ClickTarget), DemoEvent::TargetClicked)
                        | (Some(W::ToggleOn), DemoEvent::ToggledOn)
                        | (Some(W::Observe(_)), DemoEvent::Observed)
                );
                if waits {
                    self.advance();
                }
                waits
            }
        }
    }
}

// ---------- spotlight spring + card placement (Tepi motion) ----------

/// A rectangle the spotlight springs toward: the demo highlight morphs
/// from step to step instead of teleporting.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Critically-damped-ish spring over a rectangle. `step` is frame-rate
/// independent (dt in seconds, clamped so a hitch cannot explode it) and
/// reports settled, so the UI stops its timer at rest.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Spotlight {
    pub rect: RectF,
    vel: [f32; 4],
}

impl Spotlight {
    pub fn at(rect: RectF) -> Spotlight {
        Spotlight { rect, vel: [0.0; 4] }
    }

    pub fn step(&mut self, target: RectF, dt_secs: f32) -> bool {
        let dt = dt_secs.clamp(0.0, 0.05);
        // stiffness/damping tuned for a calm morph: ~350 ms to settle,
        // a whisper of overshoot, never a bounce that loses the target
        let (k, c) = (140.0f32, 22.0f32);
        let cur = [self.rect.x, self.rect.y, self.rect.w, self.rect.h];
        let goal = [target.x, target.y, target.w, target.h];
        let mut settled = true;
        let mut next = cur;
        for i in 0..4 {
            let accel = k * (goal[i] - cur[i]) - c * self.vel[i];
            self.vel[i] += accel * dt;
            next[i] = cur[i] + self.vel[i] * dt;
            if (goal[i] - next[i]).abs() > 0.5 || self.vel[i].abs() > 4.0 {
                settled = false;
            }
        }
        if settled {
            self.rect = target;
            self.vel = [0.0; 4];
        } else {
            self.rect = RectF { x: next[0], y: next[1], w: next[2].max(1.0), h: next[3].max(1.0) };
        }
        settled
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CardSide {
    Below,
    Above,
    Right,
    Left,
}

/// Where the explanation card goes: below the spotlight when it fits,
/// else above, else beside; always inside the work area.
pub fn place_card(spot: RectF, work: RectF, card_w: f32, card_h: f32, gap: f32) -> (f32, f32, CardSide) {
    let clamp_x = |x: f32| x.clamp(work.x, (work.x + work.w - card_w).max(work.x));
    let clamp_y = |y: f32| y.clamp(work.y, (work.y + work.h - card_h).max(work.y));
    let centred_x = clamp_x(spot.x + (spot.w - card_w) / 2.0);
    if spot.y + spot.h + gap + card_h <= work.y + work.h {
        (centred_x, spot.y + spot.h + gap, CardSide::Below)
    } else if spot.y - gap - card_h >= work.y {
        (centred_x, spot.y - gap - card_h, CardSide::Above)
    } else if spot.x + spot.w + gap + card_w <= work.x + work.w {
        (spot.x + spot.w + gap, clamp_y(spot.y), CardSide::Right)
    } else {
        (clamp_x(spot.x - gap - card_w), clamp_y(spot.y), CardSide::Left)
    }
}

// ---------- the guide card: highlight the real UI, try it now ----------

/// "If you leave it alone" — what happens when the user changes nothing.
/// The guide card shows this beside every step (the Tepi pattern: an
/// explanation, how to use it, and the consequence of doing nothing), so
/// nobody has to guess whether a switch is safe to ignore. EN, ID.
pub fn if_left(feature_id: &str) -> (&'static str, &'static str) {
    match feature_id {
        "point-ask" => ("Nothing changes; the shortcut simply is not used.", "Tidak ada yang berubah; pintasannya cukup tidak dipakai."),
        "perf-log" => ("Nothing is measured, sampled or written; the shell runs exactly as before.", "Tidak ada yang diukur, disampling, atau ditulis; shell berjalan persis seperti sebelumnya."),
        "island" => ("It stays a quiet pill and only opens for real events.", "Ia tetap pil tenang dan hanya membuka untuk kejadian nyata."),
        "prayer-azan" => ("No reminders and no sound; times are only shown when you open the tab.", "Tidak ada pengingat dan suara; jadwal hanya tampil saat tab dibuka."),
        "big-clock" | "word-clock" => ("No extra clock on the desktop; the bar clock stays as it is.", "Tidak ada jam tambahan di desktop; jam di bar tetap seperti semula."),
        "lyrics" => ("Music plays as usual, without words on screen.", "Musik tetap berjalan seperti biasa, tanpa teks di layar."),
        "music-card" => ("The pill still shows that music is playing.", "Pilnya tetap menunjukkan musik sedang berjalan."),
        "pet" => ("No pet roams; nothing else changes.", "Tidak ada hewan berkeliaran; hal lain tidak berubah."),
        "focus" => ("No session runs and nothing is quieted.", "Tidak ada sesi berjalan dan tidak ada yang ditenangkan."),
        "countdown" | "habit" | "drink-water" => ("No pill beside the dock; your dates and streaks are kept.", "Tidak ada pil di samping dock; tanggal dan rentetanmu tetap tersimpan."),
        "weather" => ("No weather card and no location is asked for.", "Tidak ada kartu cuaca dan lokasi tidak diminta."),
        "calendar-agenda" => ("Your files stay unread; the tab shows only the calendar.", "Filemu tidak dibaca; tabnya hanya menampilkan kalender."),
        "notes" => ("The note stays saved, just not on the desktop.", "Catatannya tetap tersimpan, hanya tidak di desktop."),
        "live-wallpaper" => ("Your still wallpaper stays; nothing plays behind the icons.", "Wallpaper diammu tetap; tidak ada yang berjalan di belakang ikon."),
        "themes-glass" => ("The current look stays on every surface.", "Tampilan sekarang tetap di semua permukaan."),
        "dock" | "morph-bar" => ("The bar keeps its current shape and place.", "Bar tetap dengan bentuk dan tempatnya sekarang."),
        "desktop-widgets" => ("The desktop stays clear; arrangements are kept.", "Desktop tetap bersih; susunannya tetap tersimpan."),
        "clipboard" => ("Copy and paste work as always, without history.", "Salin dan tempel berjalan seperti biasa, tanpa riwayat."),
        "screenshot" | "screen-record" => ("Nothing is captured or recorded.", "Tidak ada yang ditangkap atau direkam."),
        "timer" => ("No countdown runs in the pill.", "Tidak ada hitung mundur berjalan di pil."),
        "agent-activity" => ("Agents keep asking in their own terminal; the island stays quiet.", "Agent tetap bertanya di terminalnya sendiri; pulau tetap tenang."),
        "help-guide" => ("Features keep working; you just find them by browsing.", "Fitur tetap bekerja; kamu hanya menemukannya dengan menelusuri."),
        "hot-corners" => ("Corners do nothing; the pointer is free.", "Sudut layar tidak melakukan apa-apa; penunjuk bebas."),
        "cursor" => ("The system cursor stays.", "Kursor sistem tetap dipakai."),
        "start-search" => ("Start and search keep their current pins.", "Mulai dan pencarian tetap dengan sematan sekarang."),
        "quick-settings" | "battery-system" => ("Readings stay in the bar; nothing is toggled for you.", "Angkanya tetap di bar; tidak ada yang diubah untukmu."),
        "file-send-qr" => ("No port opens and no file is shared.", "Tidak ada port terbuka dan file tidak dibagikan."),
        "otp" => ("Codes arrive as plain notifications, copied by hand.", "Kode tiba sebagai notifikasi biasa, disalin manual."),
        "settings-backup" => ("Settings stay on this PC only.", "Pengaturan tetap hanya di PC ini."),
        _ => ("Nothing changes until you switch it on.", "Tidak ada yang berubah sampai kamu menyalakannya."),
    }
}

/// The buttons on a guide card, in the order they are drawn. One primary
/// action (Try now), the rest quiet — never a row of equal shouts.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GuideButton {
    Close,
    TryNow,
    Back,
    Next,
}

impl GuideButton {
    pub fn label_en(self) -> &'static str {
        match self {
            GuideButton::Close => "Close",
            GuideButton::TryNow => "Try now",
            GuideButton::Back => "Back",
            GuideButton::Next => "Next",
        }
    }
    pub fn label_id(self) -> &'static str {
        match self {
            GuideButton::Close => "Tutup",
            GuideButton::TryNow => "Coba sekarang",
            GuideButton::Back => "Kembali",
            GuideButton::Next => "Lanjut",
        }
    }
    pub fn primary(self) -> bool {
        self == GuideButton::TryNow
    }
}

/// Everything one guide card shows at one step: where it points (the real
/// UI row, framed), "Feature · 2 of 5", the explanation, the if-left
/// consequence, and which buttons are live. The UI paints this; it does
/// not invent its own tour text.
#[derive(Clone, Copy, Debug)]
pub struct GuideCard {
    pub feature: &'static Feature,
    pub step: usize,       // 0-based
    pub steps: usize,
    pub target: Target,    // the real UI element to highlight
    pub wait: Wait,
    pub explain_en: &'static str,
    pub explain_id: &'static str,
    pub if_left_en: &'static str,
    pub if_left_id: &'static str,
    pub can_back: bool,
    pub last: bool,
}

impl GuideCard {
    /// "Island · 2 of 5" / "Pulau · 2 dari 5".
    pub fn position_en(&self) -> String {
        format!("{} · {} of {}", self.feature.title_en, self.step + 1, self.steps)
    }
    pub fn position_id(&self) -> String {
        format!("{} · {} dari {}", self.feature.title_id, self.step + 1, self.steps)
    }
    pub fn buttons(&self) -> [GuideButton; 4] {
        [GuideButton::Close, GuideButton::TryNow, GuideButton::Back, GuideButton::Next]
    }
    /// Try-now goes to the feature's own surface, not the next card:
    /// the guide points at the real UI and then gets out of the way.
    pub fn try_now(&self) -> Target {
        self.feature.route
    }
}

impl DemoSession {
    /// The card for the current step, None when the tour is over.
    pub fn card(&self) -> Option<GuideCard> {
        let step = self.current()?;
        let (if_left_en, if_left_id) = if_left(self.feature_id);
        Some(GuideCard {
            feature: self.feature(),
            step: self.step,
            steps: self.feature().demo.len(),
            target: step.target,
            wait: step.wait,
            explain_en: step.en,
            explain_id: step.id,
            if_left_en,
            if_left_id,
            can_back: self.step > 0,
            last: self.step + 1 >= self.feature().demo.len(),
        })
    }
}

/// "Explain this page": every feature whose home is this settings page
/// (or island tab), in catalog order, ready to tour one after another.
/// An unknown page explains nothing rather than guessing.
pub fn explain_page(route: Target) -> Vec<&'static Feature> {
    FEATURES.iter().filter(|f| f.route == route).collect()
}

pub fn explain_settings_page(slug: &str) -> Vec<&'static Feature> {
    FEATURES
        .iter()
        .filter(|f| matches!(f.route, Target::Settings(s) if s == slug)
            || f.demo.iter().any(|s| matches!(s.target, Target::Settings(x) if x == slug)))
        .collect()
}

/// The white frame drawn around the highlighted real UI row: the target
/// rectangle grown by `pad`, never thinner than a readable frame. The
/// spotlight spring animates toward this, so the frame morphs between
/// rows instead of jumping.
pub fn highlight_frame(target: RectF, pad: f32) -> RectF {
    let pad = pad.clamp(2.0, 24.0);
    RectF { x: target.x - pad, y: target.y - pad, w: (target.w + 2.0 * pad).max(24.0), h: (target.h + 2.0 * pad).max(24.0) }
}

// Hook notes (for the integrator; this slice edits no island/settings UI):
// - Settings help page / island Help tab: render `search(q, 12)`, browse
//   by `Category::ALL`; a hit's `route` opens the surface, "Show me"
//   starts `DemoSession::start(id)` and springs a `Spotlight` to each
//   step target's real rectangle, card via `place_card`.
// - Start search can merge `search` hits under apps when the query
//   matches a feature strongly (score >= 80), labelled as help, so
//   "azan" in Start finds the prayer tab, not just files.
// - Demo auto-events come from the surface itself (toggle flipped,
//   target clicked, observe timer); `Next`/`Back`/`Skip` are the card's
//   own buttons. A finished demo may mark the feature seen in the
//   caller's own store; this model keeps no state between runs.

#[cfg(test)]
mod tests {
    use super::*;

    fn top(query: &str) -> &'static str {
        search(query, 8).first().map(|h| h.feature.id).unwrap_or("<none>")
    }

    #[test]
    fn catalog_is_sound() {
        let mut ids: Vec<&str> = FEATURES.iter().map(|f| f.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), FEATURES.len(), "feature ids are unique");
        assert!(FEATURES.len() >= 24);
        for f in FEATURES {
            assert!(!f.title_en.is_empty() && !f.title_id.is_empty(), "{}", f.id);
            assert!(!f.summary_en.is_empty() && !f.summary_id.is_empty(), "{}", f.id);
            assert!(f.keywords.len() >= 4, "{} needs everyday words", f.id);
            assert!(f.demo.len() >= 2, "{} needs a real demo", f.id);
            for s in f.demo {
                assert!(!s.en.is_empty() && !s.id.is_empty(), "{}", f.id);
            }
        }
        for c in Category::ALL {
            assert!(!browse(c).is_empty(), "{c:?} browses to something");
        }
    }

    #[test]
    fn everyday_words_find_the_feature() {
        // the two from the brief, both spellings and both languages
        assert_eq!(top("azan"), "prayer-azan");
        assert_eq!(top("adzan"), "prayer-azan");
        assert_eq!(top("jadwal sholat"), "prayer-azan");
        assert_eq!(top("prayer times"), "prayer-azan");
        assert_eq!(top("jam tebal"), "big-clock");
        assert_eq!(top("jam besar"), "big-clock");
        assert_eq!(top("big bold clock"), "big-clock");
        assert_eq!(top("jam kata"), "word-clock");
        // the rest of the house, as people ask for it
        assert_eq!(top("kucing"), "pet");
        assert_eq!(top("anjing di layar"), "pet");
        assert_eq!(top("lirik lagu"), "lyrics");
        assert_eq!(top("karaoke"), "lyrics");
        assert_eq!(top("copy paste"), "clipboard");
        assert_eq!(top("rekam layar"), "screen-record");
        assert_eq!(top("screenshot"), "screenshot");
        assert_eq!(top("hitung mundur ujian"), "countdown");
        assert_eq!(top("minum air"), "drink-water");
        assert_eq!(top("claude"), "agent-activity");
        assert_eq!(top("codex selesai"), "agent-activity");
        assert_eq!(top("cara pakai"), "help-guide");
        assert_eq!(top("wallpaper bergerak"), "live-wallpaper");
        assert_eq!(top("mode gelap"), "themes-glass");
        // a typo still lands, nonsense does not invent a hit
        assert_eq!(top("azann"), "prayer-azan");
        assert!(search("xqzwkj", 8).is_empty());
        // empty query browses in catalog order
        assert_eq!(search("", 3).len(), 3);
        assert_eq!(search("  ", 3)[0].feature.id, FEATURES[0].id);
    }

    #[test]
    fn demo_walks_and_respects_waits() {
        let mut d = DemoSession::start("prayer-azan").unwrap();
        assert_eq!(d.state, DemoState::Running);
        assert_eq!(d.progress(), 0.0);
        // first step waits for the toggle: a stray click does not skip it
        assert!(!d.event(DemoEvent::TargetClicked));
        assert_eq!(d.step, 0);
        assert!(d.event(DemoEvent::ToggledOn));
        assert_eq!(d.step, 1);
        assert!(d.event(DemoEvent::Back));
        assert_eq!(d.step, 0);
        assert!(!d.event(DemoEvent::Back)); // already first
        // Next always works, through to Done
        while d.state == DemoState::Running {
            assert!(d.event(DemoEvent::Next));
        }
        assert_eq!(d.progress(), 1.0);
        assert!(d.current().is_none());
        assert!(!d.event(DemoEvent::Next)); // done stays done
        assert!(d.event(DemoEvent::Restart));
        assert_eq!((d.step, d.state), (0, DemoState::Running));
        assert!(d.event(DemoEvent::Skip));
        assert_eq!(d.state, DemoState::Skipped);
        assert!(DemoSession::start("no-such-feature").is_none());
    }

    #[test]
    fn guide_card_explains_and_try_now_points_at_real_ui() {
        let mut d = DemoSession::start("island").unwrap();
        let card = d.card().unwrap();
        assert_eq!(card.position_id(), "Pulau dinamis · 1 dari 3");
        assert_eq!(card.position_en(), "Dynamic Island · 1 of 3");
        assert!(!card.can_back && !card.last);
        assert_eq!(card.try_now(), Target::Island);
        assert!(card.if_left_id.contains("pil tenang"));
        assert_eq!(card.buttons()[1], GuideButton::TryNow);
        assert!(GuideButton::TryNow.primary());
        assert_eq!(GuideButton::TryNow.label_id(), "Coba sekarang");
        assert!(d.event(DemoEvent::Next));
        assert!(d.card().unwrap().can_back);
        // every feature has a real if-left line, not the fallback
        for f in FEATURES {
            assert_ne!(if_left(f.id).0, "Nothing changes until you switch it on.", "{}", f.id);
        }
        // explain-this-page finds the page's features, unknown explains none
        let widgets = explain_settings_page("widgets");
        assert!(widgets.iter().any(|f| f.id == "big-clock"));
        assert!(widgets.iter().any(|f| f.id == "habit"));
        assert!(explain_settings_page("no-such-page").is_empty());
        assert!(explain_page(Target::IslandTab("prayer")).iter().any(|f| f.id == "prayer-azan"));
        // the highlight frame wraps the real row with padding
        let frame = highlight_frame(RectF { x: 100.0, y: 50.0, w: 300.0, h: 36.0 }, 6.0);
        assert_eq!(frame, RectF { x: 94.0, y: 44.0, w: 312.0, h: 48.0 });
    }

    #[test]
    fn spotlight_springs_and_settles() {
        let mut s = Spotlight::at(RectF { x: 0.0, y: 0.0, w: 100.0, h: 30.0 });
        let target = RectF { x: 400.0, y: 200.0, w: 320.0, h: 180.0 };
        let mut frames = 0;
        while !s.step(target, 1.0 / 60.0) {
            frames += 1;
            assert!(frames < 240, "settles within four seconds");
            assert!(s.rect.w >= 1.0 && s.rect.h >= 1.0);
        }
        assert_eq!(s.rect, target);
        assert!(s.step(target, 1.0 / 60.0)); // at rest stays settled
        // a huge dt (hitch) is clamped, never explodes
        let mut s2 = Spotlight::at(RectF::default());
        s2.step(target, 10.0);
        assert!(s2.rect.x.is_finite() && s2.rect.x.abs() < 10_000.0);
    }

    #[test]
    fn card_stays_in_the_work_area() {
        let work = RectF { x: 0.0, y: 0.0, w: 1920.0, h: 1040.0 };
        let (x, y, side) = place_card(RectF { x: 800.0, y: 10.0, w: 300.0, h: 40.0 }, work, 360.0, 160.0, 12.0);
        assert_eq!(side, CardSide::Below); // the island pill: card under it
        assert!(x >= 0.0 && x + 360.0 <= 1920.0 && y >= 62.0);
        let (_, y, side) = place_card(RectF { x: 800.0, y: 980.0, w: 300.0, h: 40.0 }, work, 360.0, 160.0, 12.0);
        assert_eq!(side, CardSide::Above);
        assert!(y + 160.0 <= 1040.0);
        // a full-height spotlight falls back to the side, still inside
        let (x, _, side) = place_card(RectF { x: 0.0, y: 0.0, w: 200.0, h: 1040.0 }, work, 360.0, 160.0, 12.0);
        assert_eq!(side, CardSide::Right);
        assert!(x + 360.0 <= 1920.0);
    }
}
