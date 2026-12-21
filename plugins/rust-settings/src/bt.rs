//! Bluetooth and airplane mode through Windows.Devices.Radios / Devices.Enumeration (no admin, no Settings app): the radio switch,
//! paired devices with their connection state, pairing a nearby device and removing a paired one. The WinRT calls wait, so they
//! run in a thread and leave their result in `STATE`, which the window reads on its next refresh. Opening the page never waits
//! for them: the radio state lands first (no adapter or Bluetooth off is then known at once and no device list is read at
//! all), the paired classic + Bluetooth LE devices after it, and a read that hangs leaves the page saying it is checking
//! instead of freezing it. A fresh answer is kept for a few seconds, so the page's own timer does not re-enumerate.
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
};
use windows::{
    Devices::{
        Bluetooth::{BluetoothDevice, BluetoothLEDevice},
        Enumeration::{DeviceInformation, DevicePairingKinds, DevicePairingResultStatus, DeviceUnpairingResultStatus},
        Radios::{Radio, RadioKind, RadioState},
    },
    Foundation::{IPropertyValue, TypedEventHandler},
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize},
    core::{HSTRING, Interface},
};
use winrust_common::radios::switch;

/// WinRT in a spawned thread needs its own apartment; without one the
/// activation calls can fail or stall depending on what ran before.
fn init_thread() {
    unsafe {
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Dev {
    pub id: String,
    pub name: String,
    pub connected: bool,
    /// The enumeration itself reported the connection state; without it the
    /// state is asked per device (in parallel) instead of guessed.
    pub connected_known: bool,
    /// A Bluetooth LE device (most keyboards and mice): the classic selector
    /// alone never lists it, which is why a connected keyboard was missing.
    pub ble: bool,
    /// What sort of device it is, when Windows says (see `kind_of`).
    pub kind: Kind,
    /// Battery percent, only when the device itself reports one.
    pub battery: Option<u8>,
}

/// The sort of a paired device, from its class/appearance values.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Kind {
    #[default]
    Other,
    Keyboard,
    Mouse,
    Headset,
    Speaker,
    Phone,
    Computer,
    Gamepad,
    Watch,
}

pub fn kind_text(kind: Kind) -> &'static str {
    match kind {
        Kind::Other => "",
        Kind::Keyboard => t!("Клавиатура", "Keyboard", ja: "キーボード", pt: "Teclado", zh: "键盘", es: "Teclado", de: "Tastatur", fr: "Clavier", tr: "Klavye", tw: "鍵盤", cs: "Klávesnice", ko: "키보드"),
        Kind::Mouse => t!("Мышь", "Mouse", ja: "マウス", pt: "Mouse", zh: "鼠标", es: "Ratón", de: "Maus", fr: "Souris", tr: "Fare", tw: "滑鼠", cs: "Myš", ko: "마우스"),
        Kind::Headset => t!("Наушники", "Headset", ja: "ヘッドセット", pt: "Fone de ouvido", zh: "耳机", es: "Auriculares", de: "Headset", fr: "Casque", tr: "Kulaklık", tw: "耳機", cs: "Sluchátka", ko: "헤드셋"),
        Kind::Speaker => t!("Колонка", "Speaker", ja: "スピーカー", pt: "Caixa de som", zh: "音箱", es: "Altavoz", de: "Lautsprecher", fr: "Enceinte", tr: "Hoparlör", tw: "喇叭", cs: "Reproduktor", ko: "스피커"),
        Kind::Phone => t!("Телефон", "Phone", ja: "電話", pt: "Telefone", zh: "手机", es: "Teléfono", de: "Telefon", fr: "Téléphone", tr: "Telefon", tw: "手機", cs: "Telefon", ko: "전화"),
        Kind::Computer => t!("Компьютер", "Computer", ja: "コンピューター", pt: "Computador", zh: "电脑", es: "Ordenador", de: "Computer", fr: "Ordinateur", tr: "Bilgisayar", tw: "電腦", cs: "Počítač", ko: "컴퓨터"),
        Kind::Gamepad => t!("Геймпад", "Gamepad", ja: "ゲームパッド", pt: "Controle", zh: "手柄", es: "Mando", de: "Gamepad", fr: "Manette", tr: "Oyun kumandası", tw: "遊戲手把", cs: "Gamepad", ko: "게임패드"),
        Kind::Watch => t!("Часы", "Watch", ja: "時計", pt: "Relógio", zh: "手表", es: "Reloj", de: "Uhr", fr: "Montre", tr: "Saat", tw: "手錶", cs: "Hodinky", ko: "시계"),
    }
}

/// The kind from the values Windows reports: the classic class of device
/// (major/minor) or the LE appearance. Unknown values stay Other; the row
/// then shows no kind rather than a guess.
fn kind_of(cod_major: Option<u32>, cod_minor: Option<u32>, appearance: Option<u32>) -> Kind {
    if let Some(a) = appearance {
        return match a {
            0x03C1 => Kind::Keyboard,
            0x03C2 => Kind::Mouse,
            0x03C4 => Kind::Gamepad,
            0x0040..=0x007F => Kind::Phone,
            0x0080..=0x00BF => Kind::Computer,
            0x00C0..=0x00FF => Kind::Watch,
            0x0840..=0x087F | 0x0941 | 0x0942 => Kind::Headset,
            0x0880..=0x08BF => Kind::Speaker,
            _ => Kind::Other,
        };
    }
    match (cod_major, cod_minor) {
        // peripheral: the minor's top bits say keyboard / pointing / both
        (Some(5), Some(minor)) => match minor >> 4 {
            1 => Kind::Keyboard,
            2 | 3 => Kind::Mouse,
            _ => match minor & 0x3F {
                0x04 | 0x08 => Kind::Gamepad, // joystick / gamepad
                _ => Kind::Other,
            },
        },
        // audio/video: headset, hands-free, loudspeaker, headphones
        (Some(4), Some(minor)) => match minor >> 2 {
            1 | 2 | 6 => Kind::Headset,
            5 => Kind::Speaker,
            _ => Kind::Other,
        },
        (Some(2), _) => Kind::Phone,
        (Some(1), _) => Kind::Computer,
        (Some(7), _) => Kind::Watch, // wearable
        _ => Kind::Other,
    }
}

#[derive(Default, Clone)]
pub struct State {
    pub bt: Option<bool>,        // a Bluetooth radio: on or off; None without one (or before the first read, see `known`)
    pub air: Option<bool>,       // every radio is off
    pub paired: Vec<Dev>,
    pub nearby: Vec<Dev>,
    pub scanning: bool,
    pub note: String,            // the outcome of the last pairing / removal
    pub known: bool,             // the radios have been read at least once: None above then really means no adapter
    pub loading: bool,           // a read is running now
}

static STATE: Mutex<State> = Mutex::new(State { bt: None, air: None, paired: vec![], nearby: vec![], scanning: false, note: String::new(), known: false, loading: false });
static BUSY: AtomicBool = AtomicBool::new(false);
static GEN: AtomicU64 = AtomicU64::new(0);
static BUSY_SINCE: Mutex<Option<std::time::Instant>> = Mutex::new(None);
static LAST_READ: Mutex<Option<std::time::Instant>> = Mutex::new(None);
static PENDING: Mutex<Option<Arc<dyn Fn() + Send + Sync>>> = Mutex::new(None);
static SCAN_GEN: AtomicU64 = AtomicU64::new(0);
static SCAN_SINCE: Mutex<Option<std::time::Instant>> = Mutex::new(None);

pub fn state() -> State {
    STATE.lock().map(|s| s.clone()).unwrap_or_default()
}

/// Whether the 4 s timer is worth a re-read: only while a radio is on.
/// Without an adapter, or with Bluetooth off, the page already shows the
/// honest state and re-enumerating radios every few seconds was pure lag
/// on machines that do not use Bluetooth at all. Opening the page and the
/// switches still read at once.
pub fn periodic_worthwhile() -> bool {
    let s = state();
    !s.known || s.bt == Some(true)
}

fn with<T>(f: impl FnOnce(&mut State) -> T) -> Option<T> {
    STATE.lock().ok().map(|mut s| f(&mut s))
}

fn radios() -> Vec<Radio> {
    let _ = Radio::RequestAccessAsync().and_then(|a| a.join());
    Radio::GetRadiosAsync().and_then(|a| a.join()).map(|v| v.into_iter().collect()).unwrap_or_default()
}

/// Radio and device lists, read again in a thread; `done` runs when the
/// radio state lands and again when the device list does (to repaint).
/// A read younger than a few seconds is kept, one already running is not
/// duplicated (a forced read queues behind it), and one running for over
/// 15 s is treated as hung: a new read takes over and the old one's result
/// is dropped when it finally arrives.
pub fn refresh(done: impl Fn() + Send + Sync + 'static) {
    refresh_arc(Arc::new(done), false);
}

fn refresh_forced(done: impl Fn() + Send + Sync + 'static) {
    refresh_arc(Arc::new(done), true);
}

fn refresh_arc(done: Arc<dyn Fn() + Send + Sync>, force: bool) {
    if !force {
        let fresh = state().known && LAST_READ.lock().is_ok_and(|at| at.is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(2500)));
        if fresh {
            return;
        }
    }
    if BUSY.swap(true, Relaxed) {
        let hung = BUSY_SINCE.lock().is_ok_and(|at| at.is_some_and(|at| at.elapsed() > std::time::Duration::from_secs(15)));
        if !hung {
            if force {
                if let Ok(mut pending) = PENDING.lock() {
                    *pending = Some(done);
                }
            }
            return;
        }
        // hung: take over below; the generation check drops the old result
    }
    let generation = GEN.fetch_add(1, Relaxed) + 1;
    if let Ok(mut at) = BUSY_SINCE.lock() {
        *at = Some(std::time::Instant::now());
    }
    with(|s| s.loading = true);
    std::thread::spawn(move || {
        init_thread();
        let current = || GEN.load(Relaxed) == generation;
        let rs = radios();
        let bt: Vec<_> = rs.iter().filter(|r| r.Kind().is_ok_and(|k| k == RadioKind::Bluetooth)).collect();
        let bt_on = (!bt.is_empty()).then(|| bt.iter().any(|r| r.State().is_ok_and(|s| s == RadioState::On)));
        let air = (!rs.is_empty()).then(|| rs.iter().all(|r| r.State().is_ok_and(|s| s != RadioState::On)));
        if current() {
            with(|s| {
                (s.bt, s.air, s.known) = (bt_on, air, true);
                if bt_on != Some(true) {
                    s.paired.clear(); // no adapter or off: no device enumeration at all
                }
            });
            done();
        }
        if bt_on == Some(true) {
            let paired = list(true);
            if current() {
                with(|s| s.paired = paired);
                done();
            }
        }
        if current() {
            with(|s| s.loading = false);
            if let Ok(mut at) = LAST_READ.lock() {
                *at = Some(std::time::Instant::now());
            }
            BUSY.store(false, Relaxed);
            if let Ok(mut pending) = PENDING.lock() {
                if let Some(next) = pending.take() {
                    drop(pending);
                    refresh_arc(next, true);
                }
            }
        }
    });
}

/// One device's connection state. Asked per paired device, in parallel:
/// sequentially, a list with a few stale pairings took seconds to answer.
fn connected(id: &str, ble: bool) -> bool {
    init_thread();
    if ble {
        BluetoothLEDevice::FromIdAsync(&HSTRING::from(id)).and_then(|a| a.join()).and_then(|b| b.ConnectionStatus()).is_ok_and(|c| c.0 == 1)
    } else {
        BluetoothDevice::FromIdAsync(&HSTRING::from(id)).and_then(|a| a.join()).and_then(|b| b.ConnectionStatus()).is_ok_and(|c| c.0 == 1)
    }
}

/// Classic and LE entries for the same device collapse into one row: the
/// connected entry wins, then the classic one (its id is what connect and
/// remove were built on). An LE-only keyboard keeps its LE entry.
fn merge(mut devs: Vec<Dev>) -> Vec<Dev> {
    devs.sort_by(|a, b| a.name.trim().to_lowercase().cmp(&b.name.trim().to_lowercase()).then(b.connected.cmp(&a.connected)).then(a.ble.cmp(&b.ble)));
    devs.dedup_by(|b, a| {
        let same = a.name.trim().eq_ignore_ascii_case(b.name.trim());
        if same {
            // the kept entry may be the one without kind/battery
            if a.kind == Kind::Other {
                a.kind = b.kind;
            }
            if a.battery.is_none() {
                a.battery = b.battery;
            }
        }
        same
    });
    devs.sort_by(|a, b| b.connected.cmp(&a.connected).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    devs
}

fn list(paired: bool) -> Vec<Dev> {
    let mut out: Vec<Dev> = vec![];
    // IsConnected comes with the enumeration when Windows has it: asking
    // every paired device separately (FromIdAsync) on every refresh is the
    // slow path, and for LE it can wake the device just to look at it.
    let props: windows_collections::IIterable<HSTRING> = [
        "System.Devices.Aep.IsConnected",
        "System.Devices.Aep.Bluetooth.Cod.Major",
        "System.Devices.Aep.Bluetooth.Cod.Minor",
        "System.Devices.Aep.Bluetooth.Le.Appearance",
        // battery keys some builds report; absent on others, then no
        // battery is shown rather than an invented one
        "System.Devices.Aep.Bluetooth.BatteryLevel",
        "System.Devices.Bluetooth.BatteryLevel",
    ]
    .iter()
    .map(|k| HSTRING::from(*k))
    .collect::<Vec<_>>()
    .into();
    for ble in [false, true] {
        let sel = if ble { BluetoothLEDevice::GetDeviceSelectorFromPairingState(paired) } else { BluetoothDevice::GetDeviceSelectorFromPairingState(paired) };
        let Ok(sel) = sel else { continue };
        let all = DeviceInformation::FindAllAsyncAqsFilterAndAdditionalProperties(&sel, &props).and_then(|a| a.join()).or_else(|_| DeviceInformation::FindAllAsyncAqsFilter(&sel).and_then(|a| a.join()));
        let Ok(all) = all else { continue };
        out.extend(all.into_iter().filter_map(|d| {
            let (id, name) = (d.Id().ok()?.to_string(), d.Name().ok()?.to_string());
            let props = d.Properties().ok();
            let number = |key: &str| {
                props
                    .as_ref()
                    .and_then(|m| m.Lookup(&HSTRING::from(key)).ok())
                    .and_then(|v| v.cast::<IPropertyValue>().ok())
                    .and_then(|v| v.GetUInt32().ok().or_else(|| v.GetUInt16().ok().map(u32::from)).or_else(|| v.GetInt32().ok().and_then(|n| u32::try_from(n).ok())))
            };
            let reported = props
                .as_ref()
                .and_then(|m| m.Lookup(&HSTRING::from("System.Devices.Aep.IsConnected")).ok())
                .and_then(|v| v.cast::<IPropertyValue>().ok())
                .and_then(|v| v.GetBoolean().ok());
            let kind = kind_of(
                number("System.Devices.Aep.Bluetooth.Cod.Major"),
                number("System.Devices.Aep.Bluetooth.Cod.Minor"),
                number("System.Devices.Aep.Bluetooth.Le.Appearance"),
            );
            let battery = number("System.Devices.Aep.Bluetooth.BatteryLevel")
                .or_else(|| number("System.Devices.Bluetooth.BatteryLevel"))
                .filter(|&level| level <= 100)
                .map(|level| level as u8);
            (!name.trim().is_empty()).then_some(Dev { id, name, connected: reported.unwrap_or(false), connected_known: reported.is_some(), ble, kind, battery })
        }));
    }
    let mut out = merge(out);
    if paired {
        // only the devices the enumeration did not report, in parallel
        let unknown: Vec<usize> = out.iter().enumerate().filter(|(_, d)| !d.connected_known).map(|(i, _)| i).collect();
        for chunk in unknown.chunks(8) {
            let ids: Vec<(String, bool)> = chunk.iter().map(|&i| (out[i].id.clone(), out[i].ble)).collect();
            let states: Vec<bool> = std::thread::scope(|scope| {
                let jobs: Vec<_> = ids.iter().map(|(id, ble)| scope.spawn(|| connected(id, *ble))).collect();
                jobs.into_iter().map(|job| job.join().unwrap_or(false)).collect()
            });
            for (&i, state) in chunk.iter().zip(states) {
                out[i].connected = state;
                out[i].connected_known = true;
            }
        }
        out = merge(out);
    } else {
        out.truncate(24);
    }
    out
}

/// Windows answers `Ok(DeniedByUser)` and leaves the radio alone when its "let apps control device radios" privacy setting is
/// off; the switch then has to say so, or the row just stays where it was with nothing explaining it (#933).
fn denied_note() -> String {
    t!("Windows не разрешает приложениям управлять радио: Параметры → Конфиденциальность → Радиомодули", "Windows does not let apps control radios: Settings → Privacy → Radios", ja: "Windows がアプリによる無線の操作を許可していません: 設定 → プライバシー → 無線", pt: "O Windows não permite que aplicativos controlem os rádios: Configurações → Privacidade → Rádios", zh: "Windows 不允许应用控制无线电：设置 → 隐私 → 无线电收发器", es: "Windows no permite que las aplicaciones controlen las radios: Configuración → Privacidad → Radios", de: "Windows lässt Apps die Funkgeräte nicht steuern: Einstellungen → Datenschutz → Funkgeräte", fr: "Windows n’autorise pas les applications à contrôler les radios : Paramètres → Confidentialité → Radios", tr: "Windows uygulamaların telsizleri denetlemesine izin vermiyor: Ayarlar → Gizlilik → Telsizler", tw: "Windows 不允許應用程式控制無線電：設定 → 隱私權 → 無線電").into()
}

/// Switches every radio of that kind (`None`: all radios, which is airplane mode) and re-reads the state.
pub fn set(kind: Option<RadioKind>, on: bool, done: impl Fn() + Send + Sync + 'static) {
    std::thread::spawn(move || {
        init_thread();
        let state = if on { RadioState::On } else { RadioState::Off };
        let rs = radios();
        if switch(rs.iter().filter(|r| kind.is_none_or(|k| r.Kind().is_ok_and(|rk| rk == k))), state) == Some(false) {
            with(|s| s.note = denied_note());
        }
        refresh_forced(done);
    });
}

pub fn set_bluetooth(on: bool, done: impl Fn() + Send + Sync + 'static) {
    set(Some(RadioKind::Bluetooth), on, done);
}

pub fn set_airplane(on: bool, done: impl Fn() + Send + Sync + 'static) {
    // airplane mode: everything off; back from it: Wi-Fi and Bluetooth on (the radios that have a switch of their own)
    std::thread::spawn(move || {
        init_thread();
        let state = if on { RadioState::Off } else { RadioState::On };
        let rs = radios();
        if switch(rs.iter().filter(|r| on || r.Kind().is_ok_and(|k| matches!(k, RadioKind::WiFi | RadioKind::Bluetooth))), state) == Some(false) {
            with(|s| s.note = denied_note());
        }
        refresh_forced(done);
    });
}

/// Looks for devices in range (it takes about ten seconds). A scan running
/// far longer than that is treated as hung and a new one takes over; the
/// old result is dropped when it arrives.
pub fn scan(done: impl Fn() + Send + Sync + 'static) {
    let hung = SCAN_SINCE.lock().is_ok_and(|at| at.is_some_and(|at| at.elapsed() > std::time::Duration::from_secs(30)));
    if with(|s| std::mem::replace(&mut s.scanning, true)) != Some(false) && !hung {
        return;
    }
    let generation = SCAN_GEN.fetch_add(1, Relaxed) + 1;
    if let Ok(mut at) = SCAN_SINCE.lock() {
        *at = Some(std::time::Instant::now());
    }
    std::thread::spawn(move || {
        init_thread();
        let found = list(false);
        if SCAN_GEN.load(Relaxed) == generation {
            with(|s| (s.nearby, s.scanning) = (found, false));
            done();
        }
    });
}

fn pairing_text(code: i32) -> String {
    match DevicePairingResultStatus(code) {
        DevicePairingResultStatus::Paired => t!("Устройство подключено", "Device paired", ja: "デバイスをペアリングしました", pt: "Dispositivo pareado", zh: "设备已配对", es: "Dispositivo emparejado", de: "Gerät gekoppelt", fr: "Appareil associé", tr: "Cihaz eşleştirildi", tw: "裝置已配對").into(),
        DevicePairingResultStatus::AlreadyPaired => t!("Уже сопряжено", "Already paired", ja: "すでにペアリング済みです", pt: "Já pareado", zh: "已配对", es: "Ya está emparejado", de: "Bereits gekoppelt", fr: "Déjà associé", tr: "Zaten eşleştirilmiş", tw: "已配對").into(),
        DevicePairingResultStatus::AuthenticationFailure | DevicePairingResultStatus::AuthenticationNotAllowed => t!("Сопряжение отклонено устройством", "The device refused to pair", ja: "デバイスがペアリングを拒否しました", pt: "O dispositivo recusou o pareamento", zh: "设备拒绝配对", es: "El dispositivo rechazó el emparejamiento", de: "Das Gerät hat das Koppeln abgelehnt", fr: "L’appareil a refusé l’association", tr: "Cihaz eşleştirmeyi reddetti", tw: "裝置拒絕配對").into(),
        DevicePairingResultStatus::RequiredHandlerNotRegistered | DevicePairingResultStatus::RejectedByHandler => t!("Для этого устройства нужен ввод PIN: сопрягите его в параметрах Windows", "This device needs a PIN: pair it in Windows' own settings", ja: "このデバイスには PIN が必要です。Windows の設定でペアリングしてください", pt: "Este dispositivo precisa de um PIN: pareie-o nas configurações do próprio Windows", zh: "此设备需要 PIN：请在 Windows 设置中配对", es: "Este dispositivo necesita un PIN: emparéjalo desde la Configuración de Windows", de: "Dieses Gerät benötigt eine PIN: Koppeln Sie es in den Windows-Einstellungen", fr: "Cet appareil nécessite un code PIN : associez-le dans les paramètres de Windows", tr: "Bu cihaz PIN istiyor: Windows'un kendi ayarlarından eşleştir", tw: "此裝置需要 PIN 碼：請在 Windows 設定中進行配對").into(),
        _ => tf!("Не удалось сопрячь (код {})", "Could not pair (code {})", ja: "ペアリングできませんでした (コード {})", pt: "Não foi possível parear (código {})", zh: "无法配对（代码 {}）", es: "No se pudo emparejar (código {})", de: "Koppeln nicht möglich (Code {})", fr: "Impossible d’associer (code {})", tr: "Eşleştirilemedi (kod {})", tw: "無法配對（代碼 {}）", code),
    }
}

/// Pairs a device from `nearby`: confirmation and a displayed PIN are accepted here (the PIN is shown in the note so it can be
/// compared with the device); a device that wants a PIN typed in is reported.
pub fn pair(id: String, done: impl Fn() + Send + Sync + 'static) {
    std::thread::spawn(move || {
        init_thread();
        let msg = (|| -> windows::core::Result<String> {
            let info = DeviceInformation::CreateFromIdAsync(&HSTRING::from(&id))?.join()?;
            let custom = info.Pairing()?.Custom()?;
            custom.PairingRequested(&TypedEventHandler::new(|_, args: windows::core::Ref<windows::Devices::Enumeration::DevicePairingRequestedEventArgs>| {
                if let Some(a) = args.as_ref() {
                    if a.PairingKind().is_ok_and(|k| k == DevicePairingKinds::ConfirmPinMatch || k == DevicePairingKinds::DisplayPin) {
                        let pin = a.Pin().map(|p| p.to_string()).unwrap_or_default();
                        with(|s| s.note = tf!("PIN: {}  (сравните с устройством)", "PIN: {}  (compare with the device)", ja: "PIN: {}  (デバイスと照合してください)", pt: "PIN: {}  (compare com o dispositivo)", zh: "PIN：{}（与设备比对）", es: "PIN: {}  (compáralo con el del dispositivo)", de: "PIN: {}  (mit dem Gerät vergleichen)", fr: "PIN : {}  (à comparer avec l’appareil)", tr: "PIN: {}  (cihazdakini karşılaştır)", tw: "PIN 碼：{}（請與裝置端比對）", pin));
                    }
                    a.Accept()?;
                }
                Ok(())
            }))?;
            let kinds = DevicePairingKinds::ConfirmOnly | DevicePairingKinds::DisplayPin | DevicePairingKinds::ConfirmPinMatch;
            let r = custom.PairAsync(kinds)?.join()?;
            Ok(pairing_text(r.Status()?.0))
        })()
        .unwrap_or_else(|e| tf!("Не удалось сопрячь: {}", "Could not pair: {}", ja: "ペアリングできませんでした: {}", pt: "Não foi possível parear: {}", zh: "无法配对：{}", es: "No se pudo emparejar: {}", de: "Koppeln nicht möglich: {}", fr: "Impossible d’associer : {}", tr: "Eşleştirilemedi: {}", tw: "無法配對：{}", e.message()));
        with(|s| s.note = msg);
        refresh_forced(|| {});
        done();
    });
}

fn format_mac(addr: u64) -> String {
    format!("{addr:012X}")
}

fn matches_bt_endpoint(dev_id: &str, label: &str, mac: &str, name: &str) -> bool {
    (!mac.is_empty() && dev_id.to_ascii_uppercase().contains(mac)) || (!name.is_empty() && label.contains(name))
}

/// Asks the Bluetooth audio driver to connect or disconnect a paired headset or speaker (#768):
/// matches every endpoint whose topology ID carries `mac` or whose friendly name contains `name`.
/// Returns how many accepted; 0 for a device without audio (a mouse, a keyboard: those connect by themselves).
unsafe fn audio_ks(mac: &str, name: &str, connect: bool) -> windows::core::Result<u32> {
    use windows::{
        Win32::{
            Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
            Media::{Audio::*, KernelStreaming::*},
            System::Com::*,
        },
        core::{GUID, Interface},
    };
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let ends = all.EnumAudioEndpoints(eAll, DEVICE_STATE(DEVICE_STATEMASK_ALL))?;
        let mut done = 0;
        for i in 0..ends.GetCount()? {
            let one = (|| -> windows::core::Result<()> {
                let end = ends.Item(i)?;
                let label = end.OpenPropertyStore(STGM_READ)?.GetValue(&PKEY_Device_FriendlyName)?.to_string();
                let topology: IDeviceTopology = end.Activate(CLSCTX_ALL, None)?;
                let filter: IPart = topology.GetConnector(0)?.GetConnectedTo()?.cast()?;
                let id_pwstr = filter.GetTopologyObject()?.GetDeviceId()?;
                let dev_id = id_pwstr.to_string().unwrap_or_default();
                if !matches_bt_endpoint(&dev_id, &label, mac, name) {
                    CoTaskMemFree(Some(id_pwstr.0 as _));
                    return Err(windows::core::Error::empty());
                }
                let driver = all.GetDevice(id_pwstr);
                CoTaskMemFree(Some(id_pwstr.0 as _));
                let control: IKsControl = driver?.Activate(CLSCTX_ALL, None)?;
                let mut property = KSIDENTIFIER::default();
                property.Anonymous.Anonymous = KSIDENTIFIER_0_0 {
                    Set: GUID::from_u128(0x7fa06c40_b8f6_4c7e_8556_e8c33a12e54d), // KSPROPSETID_BtAudio
                    Id: if connect { 0 } else { 1 }, // KSPROPERTY_ONESHOT_RECONNECT / DISCONNECT
                    Flags: 1,                        // KSPROPERTY_TYPE_GET
                };
                let mut got = 0;
                control.KsProperty(&property, size_of::<KSIDENTIFIER>() as u32, std::ptr::null_mut(), 0, &mut got)
            })();
            done += one.is_ok() as u32;
        }
        Ok(done)
    }
}

fn toggle_connection(id: String, name: String, connect: bool, done: impl Fn() + Send + Sync + 'static) {
    std::thread::spawn(move || {
        init_thread();
        // classic id first, then LE: a keyboard's LE id does not open as a classic device
        let mac = BluetoothDevice::FromIdAsync(&HSTRING::from(&id))
            .and_then(|a| a.join())
            .and_then(|b| b.BluetoothAddress())
            .or_else(|_| BluetoothLEDevice::FromIdAsync(&HSTRING::from(&id)).and_then(|a| a.join()).and_then(|b| b.BluetoothAddress()))
            .map(format_mac)
            .unwrap_or_default();
        let accepted = unsafe { audio_ks(&mac, &name, connect) }.unwrap_or(0) > 0;
        let msg = if accepted {
            if connect {
                tf!("Подключаю «{}»…", "Connecting \"{}\"…", ja: "「{}」に接続しています…", pt: "Conectando \"{}\"…", zh: "正在连接“{}”…", es: "Conectando «{}»…", de: "„{}“ wird verbunden …", fr: "Connexion de « {} »…", tr: "\"{}\" bağlanıyor…", tw: "正在連線「{}」…", name)
            } else {
                tf!("Отключаю «{}»…", "Disconnecting \"{}\"…", ja: "「{}」を切断しています…", pt: "Desconectando \"{}\"…", zh: "正在断开“{}”…", es: "Desconectando «{}»…", de: "„{}“ wird getrennt …", fr: "Déconnexion de « {} »…", tr: "\"{}\" bağlantısı kesiliyor…", tw: "正在中斷「{}」的連線…", name)
            }
        } else if connect {
            tf!("«{}» подключается сам, когда включён", "\"{}\" connects by itself when it is on", ja: "「{}」は電源が入っていると自動で接続されます", pt: "\"{}\" conecta sozinho quando está ligado", zh: "“{}”开启后会自行连接", es: "«{}» se conecta solo cuando está encendido", de: "„{}“ verbindet sich selbst, wenn eingeschaltet", fr: "« {} » se connecte seul lorsqu’il est allumé", tr: "\"{}\" açıkken kendisi bağlanır", tw: "「{}」開啟後會自行連線", name)
        } else {
            tf!("Не удалось отключить «{}»", "Could not disconnect \"{}\"", ja: "「{}」を切断できませんでした", pt: "Não foi possível desconectar \"{}\"", zh: "无法断开“{}”", es: "No se pudo desconectar «{}»", de: "„{}“ konnte nicht getrennt werden", fr: "Impossible de déconnecter « {} »", tr: "\"{}\" bağlantısı kesilemedi", tw: "無法中斷「{}」的連線", name)
        };
        with(|s| s.note = msg);
        if accepted {
            std::thread::sleep(std::time::Duration::from_secs(2)); // the link takes a moment: then the list updates
        }
        refresh_forced(|| {});
        done();
    });
}

pub fn connect(id: String, name: String, done: impl Fn() + Send + Sync + 'static) {
    toggle_connection(id, name, true, done);
}

pub fn disconnect(id: String, name: String, done: impl Fn() + Send + Sync + 'static) {
    toggle_connection(id, name, false, done);
}

/// Removes a paired device.
pub fn unpair(id: String, done: impl Fn() + Send + Sync + 'static) {
    std::thread::spawn(move || {
        init_thread();
        let msg = (|| -> windows::core::Result<String> {
            let info = DeviceInformation::CreateFromIdAsync(&HSTRING::from(&id))?.join()?;
            let r = info.Pairing()?.UnpairAsync()?.join()?;
            Ok(if r.Status()? == DeviceUnpairingResultStatus::Unpaired { t!("Устройство удалено", "Device removed", ja: "デバイスを削除しました", pt: "Dispositivo removido", zh: "设备已移除", es: "Dispositivo quitado", de: "Gerät entfernt", fr: "Appareil supprimé", tr: "Cihaz kaldırıldı", tw: "裝置已移除").into() } else { tf!("Не удалось удалить (код {})", "Could not remove (code {})", ja: "削除できませんでした (コード {})", pt: "Não foi possível remover (código {})", zh: "无法移除（代码 {}）", es: "No se pudo quitar (código {})", de: "Entfernen nicht möglich (Code {})", fr: "Impossible de supprimer (code {})", tr: "Kaldırılamadı (kod {})", tw: "無法移除（代碼 {}）", r.Status()?.0) })
        })()
        .unwrap_or_else(|e| tf!("Не удалось удалить: {}", "Could not remove: {}", ja: "削除できませんでした: {}", pt: "Não foi possível remover: {}", zh: "无法移除：{}", es: "No se pudo quitar: {}", de: "Entfernen nicht möglich: {}", fr: "Impossible de supprimer : {}", tr: "Kaldırılamadı: {}", tw: "無法移除：{}", e.message()));
        with(|s| s.note = msg);
        refresh_forced(|| {});
        done();
    });
}

pub fn take_note() -> Option<String> {
    with(|s| std::mem::take(&mut s.note)).filter(|n| !n.is_empty())
}

#[cfg(test)]
mod tests {
    use super::{Dev, Kind, format_mac, kind_of, matches_bt_endpoint, merge};

    #[test]
    fn classic_and_le_entries_collapse_and_le_only_devices_stay() {
        let dev = |id: &str, name: &str, connected: bool, ble: bool| Dev { id: id.into(), name: name.into(), connected, connected_known: true, ble, kind: Kind::Other, battery: None };
        let out = merge(vec![
            dev("le-buds", "Buds FE", false, true),
            dev("classic-buds", "Buds FE", true, false),
            dev("le-keys", "Keyboard K380", true, true),
            dev("classic-mouse", "Mouse", false, false),
        ]);
        assert_eq!(out.len(), 3);
        // connected first, and the classic entry of the duplicated device
        assert_eq!(out[0].id, "classic-buds");
        assert!(out.iter().any(|d| d.id == "le-keys" && d.connected));
    }

    #[test]
    fn device_kinds_come_from_class_and_appearance() {
        assert_eq!(kind_of(Some(5), Some(0x10), None), Kind::Keyboard);
        assert_eq!(kind_of(Some(5), Some(0x20), None), Kind::Mouse);
        assert_eq!(kind_of(Some(4), Some(0x04), None), Kind::Headset);
        assert_eq!(kind_of(Some(4), Some(0x14), None), Kind::Speaker);
        assert_eq!(kind_of(None, None, Some(0x03C1)), Kind::Keyboard);
        assert_eq!(kind_of(None, None, Some(0x03C2)), Kind::Mouse);
        assert_eq!(kind_of(None, None, Some(0x9999)), Kind::Other);
        assert_eq!(kind_of(None, None, None), Kind::Other);
    }

    #[test]
    fn formats_and_matches_bt_endpoint_by_mac_or_name() {
        let mac = format_mac(0x0011_2233_AABB);
        assert_eq!(mac, "00112233AABB");
        let topo = r"{2}.\\?\BTHENUM#{0000111e-0000-1000-8000-00805f9b34fb}_LOCALMFG&0002#7&1234&0&00112233aabb_C00000000#";
        assert!(matches_bt_endpoint(topo, "Renamed Headset", &mac, "Buds FE"));
        assert!(matches_bt_endpoint("other", "Speakers (Buds FE)", "FFEEDDCCBBAA", "Buds FE"));
        assert!(!matches_bt_endpoint("other", "Realtek Audio", &mac, "Buds FE"));
    }
}
