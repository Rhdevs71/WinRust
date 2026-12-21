//! Network adapters (Wi-Fi and Ethernet) through GetAdaptersAddresses: addresses, gateway, DNS, MAC, DHCP, link speed, and
//! whether Windows sees the internet through each (Network List Manager). The DNS servers of one adapter can be changed
//! here (automatic, a well-known provider, or typed by hand) through the documented SetInterfaceDnsSettings; that needs
//! administrator rights, so a non-elevated window asks once through UAC (`rust-settings.exe --dns ...`, the same helper
//! shape as the Startup and Security pages) and reports only what a re-read afterwards confirms. The old NameServer
//! values are written to the settings backup first (backup.rs), so uninstalling puts them back.
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use windows_sys::Win32::{
    Foundation::*,
    NetworkManagement::IpHelper::*,
    Networking::WinSock::{SOCKADDR, SOCKADDR_IN6, SOCKET_ADDRESS},
};

const IF_ETHERNET: u32 = 6;
const IF_WIFI: u32 = 71;
const OPER_UP: i32 = 1;

pub struct Adapter {
    pub guid: String, // "{GUID}", how Windows names the interface in the registry and the DNS API
    pub name: String,
    pub desc: String,
    pub wifi: bool,
    pub up: bool,
    pub speed: u64, // bits per second
    pub ipv4: Vec<(Ipv4Addr, u8)>, // address, prefix length
    pub ipv6: Vec<Ipv6Addr>,       // without the link-local ones
    pub gateway: Vec<String>,
    pub dns: Vec<String>,
    pub mac: String,
    pub traffic: (u64, u64), // bytes received, sent since the adapter came up
    pub dhcp: bool,
    pub internet: Option<bool>, // None: Windows does not say
    /// The DNS servers set by hand on this adapter (GetInterfaceDnsSettings); empty = automatic
    /// (from DHCP/router), None = Windows would not say.
    pub dns_manual: Option<Vec<String>>,
}

/// The DNS providers the list offers: name, IPv4 servers, IPv6 servers.
pub const DNS_PRESETS: [(&str, [&str; 2], [&str; 2]); 3] = [
    ("Cloudflare", ["1.1.1.1", "1.0.0.1"], ["2606:4700:4700::1111", "2606:4700:4700::1001"]),
    ("Google", ["8.8.8.8", "8.8.4.4"], ["2001:4860:4860::8888", "2001:4860:4860::8844"]),
    ("Quad9", ["9.9.9.9", "149.112.112.112"], ["2620:fe::fe", "2620:fe::9"]),
];

/// Which preset the hand-set servers are, if they are one (the IPv4 pair must match; the IPv6
/// pair may match or be automatic, a hand-typed IPv4-only pair still reads as the provider).
pub fn dns_preset(manual: &[String]) -> Option<usize> {
    let v4: Vec<&str> = manual.iter().map(String::as_str).filter(|s| s.contains('.')).collect();
    let v6: Vec<&str> = manual.iter().map(String::as_str).filter(|s| s.contains(':')).collect();
    DNS_PRESETS.iter().position(|(_, p4, p6)| v4 == p4[..] && (v6.is_empty() || v6 == p6[..]))
}

pub fn dns_automatic_text() -> String {
    t!("Автоматически", "Automatic", ja: "自動", pt: "Automático", zh: "自动", cs: "Automaticky", es: "Automático", de: "Automatisch", fr: "Automatique", tr: "Otomatik", tw: "自動", ko: "자동").into()
}

/// The value on the adapter's DNS row: the provider, the hand-typed list, or automatic.
pub fn dns_label(a: &Adapter) -> String {
    match &a.dns_manual {
        Some(m) if m.is_empty() => dns_automatic_text(),
        Some(m) => match dns_preset(m) {
            Some(i) => format!("{} · {}", DNS_PRESETS[i].0, DNS_PRESETS[i].1[0]),
            None => m.join(", "),
        },
        None if a.dns.is_empty() => "—".into(),
        None => a.dns.join(", "),
    }
}

/// A typed DNS list ("1.1.1.1, 8.8.8.8"): 1 to 4 real server addresses, IPv4 and/or IPv6.
pub fn parse_dns_list(s: &str) -> Option<Vec<IpAddr>> {
    let parts: Vec<&str> = s.split([',', ';', ' ', '\t']).filter(|p| !p.trim().is_empty()).collect();
    if parts.is_empty() || parts.len() > 4 {
        return None;
    }
    let mut out: Vec<IpAddr> = vec![];
    for p in parts {
        let ip: IpAddr = p.trim().parse().ok()?;
        if ip.is_unspecified() || out.contains(&ip) {
            return None;
        }
        out.push(ip);
    }
    Some(out)
}

/// A short key for one adapter GUID, so a row can name its adapter without owning the string.
pub fn guid_key(guid: &str) -> u64 {
    guid.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3))
}

/// The adapter a `guid_key` names, read again (the list may have changed since the row was built).
pub fn adapter_by_key(key: u64) -> Option<Adapter> {
    adapters().into_iter().find(|a| guid_key(&a.guid) == key)
}

pub fn speed_text(bits_per_sec: u64) -> Option<String> {
    match bits_per_sec / 1_000_000 {
        0 => None,
        m if m >= 1000 => Some(tf!("{} Гбит/с", "{} Gbps", ja: "{} Gbps", pt: "{} Gbps", zh: "{} Gbps", de: "{} Gbit/s", fr: "{} Gbit/s", m as f64 / 1000.0)),
        m => Some(tf!("{} Мбит/с", "{} Mbps", ja: "{} Mbps", pt: "{} Mbps", zh: "{} Mbps", de: "{} Mbit/s", fr: "{} Mbit/s", m)),
    }
}

pub fn bytes_text(b: u64) -> String {
    match b as f64 / 1_048_576.0 {
        m if m >= 1024.0 => format!("{:.1} GB", m / 1024.0),
        m => format!("{m:.1} MB"),
    }
}

/// A link-local IPv4 address (169.254.x.x): the adapter is up but got no address from DHCP.
fn apipa(ip: &Ipv4Addr) -> bool {
    ip.octets()[..2] == [169, 254]
}

impl Adapter {
    /// The short status on the right of the adapter's row.
    pub fn status(&self) -> String {
        if !self.up {
            return t!("Не подключено", "Not connected", ja: "未接続", pt: "Não conectado", zh: "未连接", es: "No conectado", de: "Nicht verbunden", fr: "Non connecté", tr: "Bağlı değil", tw: "未連線").into();
        }
        match (self.internet, self.ipv4.first()) {
            (Some(true), _) => t!("Интернет", "Internet", ja: "インターネット", pt: "Internet", zh: "Internet", tr: "İnternet", tw: "網際網路").into(),
            (_, Some((ip, _))) if apipa(ip) && self.ipv6.is_empty() => t!("Нет адреса (DHCP)", "No address (DHCP)", ja: "アドレスなし (DHCP)", pt: "Sem endereço (DHCP)", zh: "无地址 (DHCP)", es: "Sin dirección (DHCP)", de: "Keine Adresse (DHCP)", fr: "Aucune adresse (DHCP)", tr: "Adres yok (DHCP)", tw: "無位址 (DHCP)").into(),
            (Some(false), _) => t!("Без интернета", "No internet", ja: "インターネットなし", pt: "Sem internet", zh: "无 Internet", es: "Sin internet", de: "Kein Internet", fr: "Pas d’accès à Internet", tr: "İnternet yok", tw: "無網際網路存取").into(),
            _ => t!("Подключено", "Connected", ja: "接続済み", pt: "Conectado", zh: "已连接", es: "Conectado", de: "Verbunden", fr: "Connecté", tr: "Bağlı", tw: "已連線").into(),
        }
    }

    /// The line under the name: address and link speed.
    pub fn summary(&self) -> String {
        let ip = self.ipv4.iter().find(|(ip, _)| !apipa(ip)).map(|(ip, _)| ip.to_string()).or_else(|| self.ipv6.first().map(|ip| ip.to_string()));
        let kind = if self.wifi { "Wi-Fi" } else { "Ethernet" };
        [Some(kind.to_string()), ip, if self.up { speed_text(self.speed) } else { None }].into_iter().flatten().collect::<Vec<_>>().join("  ·  ")
    }

    /// (label, value) rows of the expanded adapter.
    pub fn details(&self) -> Vec<(String, String)> {
        let join = |v: Vec<String>| if v.is_empty() { "—".to_string() } else { v.join(", ") };
        let mut out = vec![(t!("Описание", "Description", ja: "説明", pt: "Descrição", zh: "描述", es: "Descripción", de: "Beschreibung", tr: "Açıklama", tw: "描述").to_string(), self.desc.clone())];
        if self.up {
            // an unplugged adapter keeps a link-local address and Windows' placeholder DNS: noise, not shown
            out.push(("IPv4".into(), join(self.ipv4.iter().map(|(ip, p)| format!("{ip}/{p}")).collect())));
            if !self.ipv6.is_empty() {
                out.push(("IPv6".into(), join(self.ipv6.iter().map(|ip| ip.to_string()).collect())));
            }
            out.push((t!("Шлюз", "Gateway", ja: "ゲートウェイ", pt: "Gateway", zh: "网关", es: "Puerta de enlace", fr: "Passerelle", tr: "Ağ geçidi", tw: "閘道").into(), join(self.gateway.clone())));
            out.push(("DNS".into(), join(self.dns.clone())));
        }
        out.push((t!("Адрес IP", "IP assignment", ja: "IP の割り当て", pt: "Atribuição de IP", zh: "IP 分配", es: "Asignación de IP", de: "IP-Zuweisung", fr: "Attribution IP", tr: "IP ataması", tw: "IP 指派").into(), if self.dhcp { t!("Автоматически (DHCP)", "Automatic (DHCP)", ja: "自動 (DHCP)", pt: "Automática (DHCP)", zh: "自动 (DHCP)", es: "Automática (DHCP)", de: "Automatisch (DHCP)", fr: "Automatique (DHCP)", tr: "Otomatik (DHCP)", tw: "自動 (DHCP)").into() } else { t!("Вручную", "Manual", ja: "手動", pt: "Manual", zh: "手动", de: "Manuell", fr: "Manuelle", tr: "Elle", tw: "手動").into() }));
        out.push(("MAC".into(), self.mac.clone()));
        out.push((t!("Получено / отправлено", "Received / sent", ja: "受信 / 送信", pt: "Recebido / enviado", zh: "已接收 / 已发送", es: "Recibido / enviado", de: "Empfangen / gesendet", fr: "Reçu / envoyé", tr: "Alınan / gönderilen", tw: "已接收 / 已傳送").into(), format!("{} / {}", bytes_text(self.traffic.0), bytes_text(self.traffic.1))));
        out
    }
}

fn pwstr(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let len = (0..).take_while(|&i| unsafe { *p.add(i) } != 0).count();
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, len) })
}

fn sockaddr(a: &SOCKET_ADDRESS) -> Option<std::net::IpAddr> {
    let sa = a.lpSockaddr as *const SOCKADDR;
    if sa.is_null() {
        return None;
    }
    match unsafe { (*sa).sa_family } {
        2 => {
            let d = unsafe { (*sa).sa_data }; // port (2 bytes), then the address
            Some(Ipv4Addr::new(d[2] as u8, d[3] as u8, d[4] as u8, d[5] as u8).into())
        }
        23 if a.iSockaddrLength as usize >= size_of::<SOCKADDR_IN6>() => Some(Ipv6Addr::from(unsafe { (*(sa as *const SOCKADDR_IN6)).sin6_addr.u.Byte }).into()),
        _ => None,
    }
}

/// Walks one of the adapter's linked address lists (`Next` and `Address` share the layout of every such list).
macro_rules! walk {
    ($first:expr) => {{
        let mut out = vec![];
        let mut p = $first;
        while !p.is_null() {
            let x = unsafe { &*p };
            out.push(x);
            p = x.Next;
        }
        out
    }};
}

/// A real network card: Hyper-V switches, VPN and Wi-Fi Direct adapters say they are not hardware.
/// Its traffic counters (received, sent), or None for a virtual one.
fn hardware(a: &IP_ADAPTER_ADDRESSES_LH) -> Option<(u64, u64)> {
    let mut row: MIB_IF_ROW2 = unsafe { std::mem::zeroed() };
    row.InterfaceLuid = a.Luid;
    unsafe { (GetIfEntry2(&mut row) == ERROR_SUCCESS && row.InterfaceAndOperStatusFlags._bitfield & 1 != 0).then_some((row.InOctets, row.OutOctets)) }
}

/// Internet per adapter GUID, as the Network List Manager (the source of Windows' own tray icon) reports it.
fn internet() -> Vec<(windows::core::GUID, bool)> {
    use windows::Win32::{Networking::NetworkListManager::*, System::Com::*};
    let mut out = vec![];
    unsafe {
        let Ok(nlm) = CoCreateInstance::<_, INetworkListManager>(&NetworkListManager, None, CLSCTX_ALL) else { return out };
        let Ok(conns) = nlm.GetNetworkConnections() else { return out };
        loop {
            let mut one = [None];
            let mut n = 0u32;
            if conns.Next(&mut one, Some(&mut n)).is_err() || n == 0 {
                break;
            }
            let Some(c) = one[0].take() else { break };
            if let (Ok(id), Ok(cn)) = (c.GetAdapterId(), c.GetConnectivity()) {
                out.push((id, cn.0 & (NLM_CONNECTIVITY_IPV4_INTERNET.0 | NLM_CONNECTIVITY_IPV6_INTERNET.0) != 0));
            }
        }
    }
    out
}

/// "{GUID}" as GetAdaptersAddresses names an adapter.
fn guid_of(name: &str) -> Option<windows::core::GUID> {
    let h = name.trim_matches(|c| c == '{' || c == '}').replace('-', "");
    u128::from_str_radix(&h, 16).ok().filter(|_| h.len() == 32).map(windows::core::GUID::from_u128)
}

/// The same GUID in windows-sys' spelling (the DNS API's), from the `windows` crate's.
fn sys_guid(id: windows::core::GUID) -> windows_sys::core::GUID {
    windows_sys::core::GUID { data1: id.data1, data2: id.data2, data3: id.data3, data4: id.data4 }
}

/// The hand-set DNS servers of one family (empty = automatic); None when Windows refuses to say.
fn configured_family(id: windows::core::GUID, v6: bool) -> Option<Vec<String>> {
    let mut settings = DNS_INTERFACE_SETTINGS { Version: DNS_INTERFACE_SETTINGS_VERSION1, Flags: (DNS_SETTING_NAMESERVER | if v6 { DNS_SETTING_IPV6 } else { 0 }) as u64, ..Default::default() };
    if unsafe { GetInterfaceDnsSettings(sys_guid(id), &mut settings) } != ERROR_SUCCESS {
        return None;
    }
    let list = if settings.NameServer.is_null() {
        vec![]
    } else {
        pwstr(settings.NameServer).split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
    };
    unsafe { FreeInterfaceDnsSettings(&mut settings) };
    Some(list)
}

/// The hand-set DNS servers of an adapter, IPv4 first; None when either family cannot be read.
pub fn configured_dns(guid: &str) -> Option<Vec<String>> {
    let id = guid_of(guid)?;
    let mut out = configured_family(id, false)?;
    out.extend(configured_family(id, true)?);
    Some(out)
}

/// Sets one family's servers (empty list = automatic again, the DHCP/router servers return).
fn set_family(id: windows::core::GUID, v6: bool, servers: &[String]) -> bool {
    let joined: Vec<u16> = servers.join(",").encode_utf16().chain([0]).collect();
    let settings = DNS_INTERFACE_SETTINGS {
        Version: DNS_INTERFACE_SETTINGS_VERSION1,
        Flags: (DNS_SETTING_NAMESERVER | if v6 { DNS_SETTING_IPV6 } else { 0 }) as u64,
        NameServer: joined.as_ptr() as *mut u16,
        ..Default::default()
    };
    unsafe { SetInterfaceDnsSettings(sys_guid(id), &settings) == ERROR_SUCCESS }
}

/// Applies `servers` to the adapter: each family present in the list is set, a family left out
/// keeps what it had; an empty list returns both families to automatic.
pub fn set_dns(guid: &str, servers: &[IpAddr]) -> bool {
    let Some(id) = guid_of(guid) else { return false };
    let (v4, v6): (Vec<String>, Vec<String>) = (
        servers.iter().filter(|ip| ip.is_ipv4()).map(IpAddr::to_string).collect(),
        servers.iter().filter(|ip| ip.is_ipv6()).map(IpAddr::to_string).collect(),
    );
    let mut ok = true;
    if servers.is_empty() || !v4.is_empty() {
        ok &= set_family(id, false, &v4);
    }
    if servers.is_empty() || !v6.is_empty() {
        ok &= set_family(id, true, &v6);
    }
    ok
}

/// Whether a re-read shows exactly what was asked for (the families that were set).
fn dns_applied(guid: &str, servers: &[IpAddr]) -> bool {
    let Some(now) = configured_dns(guid) else { return false };
    let want: Vec<String> = servers.iter().map(IpAddr::to_string).collect();
    if servers.is_empty() {
        return now.is_empty();
    }
    // every asked server is set, and no other server of an asked family remains
    want.iter().all(|w| now.contains(w))
        && now.iter().all(|n| {
            let asked_family = want.iter().any(|w| w.contains(':') == n.contains(':'));
            !asked_family || want.contains(n)
        })
}

/// Runs this exe elevated for one DNS change. None = UAC refused, Some = helper result.
fn run_elevated(guid: &str, list: &str) -> Option<bool> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, ERROR_CANCELLED, GetLastError},
        System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject},
        UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW},
    };
    let me = std::env::current_exe().ok()?;
    let args = ["--dns", guid, list].iter().map(|a| crate::security::quote_win_arg(a)).collect::<Vec<_>>().join(" ");
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (verb, exe, params) = (wide("runas"), wide(&me.to_string_lossy()), wide(&args));
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS;
    (info.lpVerb, info.lpFile, info.lpParameters) = (verb.as_ptr(), exe.as_ptr(), params.as_ptr());
    unsafe {
        if ShellExecuteExW(&mut info) == 0 {
            return (GetLastError() != ERROR_CANCELLED).then_some(false);
        }
        if info.hProcess.is_null() {
            return Some(false);
        }
        WaitForSingleObject(info.hProcess, INFINITE);
        let mut code = 1u32;
        GetExitCodeProcess(info.hProcess, &mut code);
        CloseHandle(info.hProcess);
        Some(code == 0)
    }
}

/// Changes one adapter's DNS in the background (`servers` empty = automatic): the old values go
/// to the backup first, administrator rights are asked through UAC when this window has none,
/// and the result is reported only after a re-read confirms it.
pub fn apply_dns_async(guid: String, adapter: String, servers: Vec<IpAddr>) {
    for tcp in ["Tcpip", "Tcpip6"] {
        crate::backup::record_old_full(&format!(r"HKLM\SYSTEM\CurrentControlSet\Services\{tcp}\Parameters\Interfaces\{guid}"), "NameServer");
    }
    std::thread::spawn(move || {
        let list = if servers.is_empty() { "auto".to_string() } else { servers.iter().map(IpAddr::to_string).collect::<Vec<_>>().join(",") };
        let done = if crate::security::is_admin() { Some(set_dns(&guid, &servers)) } else { run_elevated(&guid, &list) };
        let msg = match done {
            None => t!("Отменено", "Cancelled", ja: "キャンセルされました", pt: "Cancelado", zh: "已取消", cs: "Zrušeno", es: "Cancelado", de: "Abgebrochen", fr: "Annulé", tr: "İptal edildi", tw: "已取消", ko: "취소됨").into(),
            Some(true) if dns_applied(&guid, &servers) => {
                if servers.is_empty() {
                    tf!("DNS для «{}»: автоматически", "DNS for \"{}\": automatic", ja: "「{}」の DNS：自動", pt: "DNS de \"{}\": automático", zh: "“{}”的 DNS：自动", cs: "DNS pro „{}“: automaticky", es: "DNS de «{}»: automático", de: "DNS für „{}“: automatisch", fr: "DNS de « {} » : automatique", tr: "\"{}\" için DNS: otomatik", tw: "「{}」的 DNS：自動", ko: "\"{}\"의 DNS: 자동", adapter)
                } else {
                    tf!("DNS для «{}»: {}", "DNS for \"{}\": {}", ja: "「{}」の DNS：{}", pt: "DNS de \"{}\": {}", zh: "“{}”的 DNS：{}", cs: "DNS pro „{}“: {}", es: "DNS de «{}»: {}", de: "DNS für „{}“: {}", fr: "DNS de « {} » : {}", tr: "\"{}\" için DNS: {}", tw: "「{}」的 DNS：{}", ko: "\"{}\"의 DNS: {}", adapter, list)
                }
            }
            _ => tf!("Не удалось изменить DNS для «{}»", "Could not change the DNS for \"{}\"", ja: "「{}」の DNS を変更できませんでした", pt: "Não foi possível mudar o DNS de \"{}\"", zh: "无法更改“{}”的 DNS", cs: "DNS pro „{}“ se nepodařilo změnit", es: "No se pudo cambiar el DNS de «{}»", de: "DNS für „{}“ konnte nicht geändert werden", fr: "Impossible de changer le DNS de « {} »", tr: "\"{}\" için DNS değiştirilemedi", tw: "無法變更「{}」的 DNS", ko: "\"{}\"의 DNS를 바꾸지 못했습니다", adapter),
        };
        crate::note(msg);
    });
}

/// Entry point for the elevated helper: `rust-settings.exe --dns <{GUID}> <auto|ip,ip,...>`.
/// The adapter must really exist and every server must parse; anything else is refused.
/// Exit code: 0 ok, 1 refused/failed, 2 invalid arguments.
pub fn run_cli(args: &[String]) -> i32 {
    let [guid, list] = args else { return 2 };
    if guid_of(guid).is_none() || !adapters().iter().any(|a| a.guid.eq_ignore_ascii_case(guid)) {
        return 1;
    }
    let servers = if list == "auto" { vec![] } else { match parse_dns_list(list) { Some(s) => s, None => return 2 } };
    if set_dns(guid, &servers) && dns_applied(guid, &servers) { 0 } else { 1 }
}

/// The Wi-Fi and Ethernet cards (virtual ones left out), connected ones first.
pub fn adapters() -> Vec<Adapter> {
    let mut n = 16 * 1024u32;
    // u64 words: the structures need 8-byte alignment
    let mut buf: Vec<u64> = vec![0; n as usize / 8 + 1];
    for _ in 0..3 {
        let rc = unsafe { GetAdaptersAddresses(0, GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_INCLUDE_GATEWAYS, std::ptr::null(), buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH, &mut n) };
        if rc == ERROR_BUFFER_OVERFLOW {
            buf = vec![0; n as usize / 8 + 1];
            continue;
        }
        if rc != ERROR_SUCCESS {
            break;
        }
        let net = internet();
        let mut out: Vec<Adapter> = walk!(buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH)
            .into_iter()
            .filter(|a| a.IfType == IF_ETHERNET || a.IfType == IF_WIFI)
            .filter_map(|a| hardware(a).map(|t| (a, t)))
            .map(|(a, traffic)| {
                let mut ipv4 = vec![];
                let mut ipv6 = vec![];
                for u in walk!(a.FirstUnicastAddress) {
                    match sockaddr(&u.Address) {
                        Some(std::net::IpAddr::V4(ip)) => ipv4.push((ip, u.OnLinkPrefixLength)),
                        Some(std::net::IpAddr::V6(ip)) if ip.segments()[0] & 0xffc0 != 0xfe80 => ipv6.push(ip),
                        _ => {}
                    }
                }
                let name = unsafe { std::ffi::CStr::from_ptr(a.AdapterName as _) }.to_string_lossy().into_owned();
                let id = guid_of(&name);
                let mac = a.PhysicalAddress[..(a.PhysicalAddressLength as usize).min(8)].iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":");
                Adapter {
                    dns_manual: configured_dns(&name),
                    guid: name,
                    name: pwstr(a.FriendlyName),
                    desc: pwstr(a.Description),
                    wifi: a.IfType == IF_WIFI,
                    up: a.OperStatus == OPER_UP,
                    speed: a.TransmitLinkSpeed,
                    ipv4,
                    ipv6,
                    gateway: walk!(a.FirstGatewayAddress).into_iter().filter_map(|g| sockaddr(&g.Address)).map(|ip| ip.to_string()).collect(),
                    dns: walk!(a.FirstDnsServerAddress).into_iter().filter_map(|d| sockaddr(&d.Address)).map(|ip| ip.to_string()).fold(vec![], |mut v, ip| {
                        if !v.contains(&ip) {
                            v.push(ip); // Windows lists a router's IPv6 DNS once per prefix
                        }
                        v
                    }),
                    mac,
                    traffic,
                    dhcp: unsafe { a.Anonymous2.Flags } & IP_ADAPTER_DHCP_ENABLED != 0,
                    internet: id.and_then(|id| net.iter().find(|(g, _)| *g == id).map(|&(_, on)| on)),
                }
            })
            .collect();
        out.sort_by_key(|a| !a.up);
        return out;
    }
    vec![]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eth(up: bool, ip: [u8; 4], internet: Option<bool>) -> Adapter {
        Adapter { guid: "{12345678-9ABC-DEF0-1234-56789ABCDEF0}".into(), name: "Ethernet".into(), desc: String::new(), wifi: false, up, speed: 1_000_000_000, ipv4: vec![(Ipv4Addr::from(ip), 24)], ipv6: vec![], gateway: vec![], dns: vec![], mac: String::new(), traffic: (0, 0), dhcp: true, internet, dns_manual: Some(vec![]) }
    }

    #[test]
    fn link_speed_reads_in_mbps_or_gbps() {
        assert_eq!(speed_text(0), None);
        assert_eq!(speed_text(866_000_000).as_deref(), Some("866 Мбит/с"));
        assert_eq!(speed_text(2_500_000_000).as_deref(), Some("2.5 Гбит/с"));
    }

    #[test]
    fn status_tells_internet_dhcp_failure_and_unplugged_apart() {
        assert_eq!(eth(false, [192, 168, 1, 5], None).status(), "Не подключено");
        assert_eq!(eth(true, [192, 168, 1, 5], Some(true)).status(), "Интернет");
        assert_eq!(eth(true, [169, 254, 3, 4], Some(false)).status(), "Нет адреса (DHCP)");
        assert_eq!(eth(true, [192, 168, 1, 5], Some(false)).status(), "Без интернета");
        assert_eq!(eth(true, [192, 168, 1, 5], None).status(), "Подключено");
        assert_eq!(eth(true, [192, 168, 1, 5], None).summary(), "Ethernet  ·  192.168.1.5  ·  1 Гбит/с");
        assert_eq!(eth(false, [169, 254, 3, 4], None).summary(), "Ethernet");
    }

    #[test]
    fn adapter_guids_parse() {
        assert_eq!(guid_of("{12345678-9ABC-DEF0-1234-56789ABCDEF0}"), Some(windows::core::GUID::from_u128(0x12345678_9abc_def0_1234_56789abcdef0)));
        assert_eq!(guid_of("junk"), None);
    }

    #[test]
    fn dns_lists_parse_and_presets_are_recognised() {
        assert_eq!(parse_dns_list("1.1.1.1, 1.0.0.1").unwrap().len(), 2);
        assert_eq!(parse_dns_list("2606:4700:4700::1111").unwrap().len(), 1);
        assert_eq!(parse_dns_list(""), None);
        assert_eq!(parse_dns_list("999.1.1.1"), None);
        assert_eq!(parse_dns_list("0.0.0.0"), None);
        assert_eq!(parse_dns_list("1.1.1.1,1.1.1.1"), None);
        assert_eq!(parse_dns_list("1.1.1.1,8.8.8.8,9.9.9.9,8.8.4.4,1.0.0.1"), None);
        let cf: Vec<String> = ["1.1.1.1", "1.0.0.1", "2606:4700:4700::1111", "2606:4700:4700::1001"].iter().map(|s| s.to_string()).collect();
        assert_eq!(dns_preset(&cf), Some(0));
        assert_eq!(dns_preset(&cf[..2]), Some(0)); // IPv6 left automatic still reads as Cloudflare
        assert_eq!(dns_preset(&["8.8.8.8".to_string()]), None);
        assert_eq!(guid_key("{A}"), guid_key("{A}"));
        assert_ne!(guid_key("{A}"), guid_key("{B}"));
    }

    #[test]
    #[ignore] // prints this machine's adapters: cargo test -p rust-settings -- --ignored --nocapture
    fn print_adapters() {
        unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED).ok().ok() };
        for a in adapters() {
            println!("{} | {} | {} | {:?}", a.name, a.status(), a.summary(), a.details());
        }
    }
}
