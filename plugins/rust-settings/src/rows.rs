//! rust-settings: the rows of every page.
//! (split out of main.rs; shares its items through `super::*`).

use super::*;

/// Lit bars (1..=4) for a WLAN signal quality (0..=100).
pub(super) fn bars(q: u32) -> u32 {
    match q {
        0..=19 => 1,
        20..=44 => 2,
        45..=69 => 3,
        _ => 4,
    }
}

pub(super) fn wifi_note(n: &wifi::Net) -> String {
    use wifi::Sec::*;
    match (n.connected, &n.profile, n.sec) {
        (true, ..) => t!("Подключено  ·  правый клик: отключить, забыть", "Connected  ·  right click: disconnect, forget", ja: "接続済み  ·  右クリック: 切断、削除", pt: "Conectado  ·  botão direito: desconectar, esquecer", zh: "已连接  ·  右键：断开、忘记", es: "Conectado  ·  clic derecho: desconectar, olvidar", de: "Verbunden  ·  Rechtsklick: trennen, entfernen", fr: "Connecté  ·  clic droit\u{00a0}: déconnecter ou oublier", tr: "Bağlı · sağ tık: bağlantıyı kes, unut", tw: "已連線  ·  按右鍵：中斷連線、忘記網路").into(),
        (_, Some(_), _) => t!("Сохранена", "Saved", ja: "保存済み", pt: "Salva", zh: "已保存", es: "Guardada", de: "Gespeichert", fr: "Enregistré", tr: "Kaydedildi", tw: "已儲存").into(),
        (_, _, None) if n.eap.is_some() => t!("Корпоративная (802.1X)  ·  имя и пароль", "Enterprise (802.1X)  ·  user name and password", ja: "エンタープライズ (802.1X)  ·  ユーザー名とパスワード", pt: "Empresarial (802.1X)  ·  nome de usuário e senha", zh: "企业级 (802.1X)  ·  用户名和密码", es: "Empresarial (802.1X)  ·  nombre de usuario y contraseña", de: "Unternehmen (802.1X)  ·  Benutzername und Kennwort", fr: "Entreprise (802.1X)  ·  nom d’utilisateur et mot de passe", tr: "Kurumsal (802.1X) · kullanıcı adı ve parola", tw: "企業版 (802.1X)  ·  使用者名稱與密碼").into(),
        (_, _, None) => t!("Корпоративная, сертификатом: не поддерживается", "Enterprise with certificates: not supported", ja: "証明書を使うエンタープライズ: 非対応", pt: "Empresarial com certificados: sem suporte", zh: "证书认证的企业级网络：不支持", es: "Empresarial con certificados: no compatible", de: "Unternehmen mit Zertifikaten: nicht unterstützt", fr: "Entreprise avec certificats\u{00a0}: non pris en charge", tr: "Sertifikalı kurumsal ağ: desteklenmiyor", tw: "不支援使用憑證的企業網路").into(),
        (_, _, Some(Open | Owe)) => t!("Открытая сеть", "Open network", ja: "オープン ネットワーク", pt: "Rede aberta", zh: "开放网络", es: "Red abierta", de: "Offenes Netzwerk", fr: "Réseau ouvert", tr: "Açık ağ", tw: "開放式網路").into(),
        (_, _, Some(s)) => {
            let kind = match s {
                Wep { .. } => "WEP",
                Wpa { .. } => "WPA",
                Wpa3 => "WPA3",
                _ => "WPA2",
            };
            tf!("Защищена  ·  {}", "Secured  ·  {}", ja: "セキュリティ保護あり  ·  {}", pt: "Protegida  ·  {}", zh: "已加密  ·  {}", es: "Protegida  ·  {}", de: "Gesichert  ·  {}", fr: "Sécurisé  ·  {}", tr: "Güvenli · {}", tw: "已加密  ·  {}", kind)
        }
    }
}

/// Adapters with their addresses, Wi-Fi on/off, the visible networks, then the system pages for VPN and proxy.
pub(super) fn network_rows() -> Vec<Row> {
    let mut rows = vec![];
    let adapters = net::adapters();
    if !adapters.is_empty() {
        rows.push(Row::Header(t!("Подключения", "Connections", ja: "接続", pt: "Conexões", zh: "连接", es: "Conexiones", de: "Verbindungen", fr: "Connexions", tr: "Bağlantılar", tw: "連線").into()));
    }
    let usage: Vec<(String, String)> = adapters
        .iter()
        .map(|a| {
            (
                a.name.clone(),
                tf!(
                    "получено {} · отправлено {}",
                    "received {} · sent {}",
                    ja: "受信 {} · 送信 {}",
                    pt: "recebido {} · enviado {}",
                    zh: "已接收 {} · 已发送 {}",
                    cs: "přijato {} · odesláno {}",
                    es: "recibido {} · enviado {}",
                    de: "empfangen {} · gesendet {}",
                    fr: "reçu {} · envoyé {}",
                    tr: "alınan {} · gönderilen {}",
                    tw: "已接收 {} · 已傳送 {}",
                    ko: "받은 데이터 {} · 보낸 데이터 {}",
                    net::bytes_text(a.traffic.0),
                    net::bytes_text(a.traffic.1)
                ),
            )
        })
        .collect();
    for a in adapters {
        let open = EXPANDED.with_borrow(|e| e.as_deref() == Some(a.name.as_str()));
        let details = if open { a.details() } else { vec![] };
        // DNS is offered for every active adapter at once, not hidden
        // behind expanding it first (adapters() lists physical cards only)
        let dns_row = a.up.then(|| {
            Row::Cycle(
                t!("DNS-сервер", "DNS server", ja: "DNS サーバー", pt: "Servidor DNS", zh: "DNS 服务器", cs: "Server DNS", es: "Servidor DNS", de: "DNS-Server", fr: "Serveur DNS", tr: "DNS sunucusu", tw: "DNS 伺服器", ko: "DNS 서버").into(),
                net::dns_label(&a),
                Op::Dns(net::guid_key(&a.guid)),
            )
        });
        rows.push(Row::Adapter(a, open));
        rows.extend(details.into_iter().map(|(l, v)| Row::Info(l, v)));
        rows.extend(dns_row);
    }
    if !usage.is_empty() {
        rows.push(Row::Header(t!("Использование данных", "Data usage", ja: "データ使用量", pt: "Uso de dados", zh: "数据使用量", cs: "Využití dat", es: "Uso de datos", de: "Datennutzung", fr: "Utilisation des données", tr: "Veri kullanımı", tw: "數據用量", ko: "데이터 사용량").into()));
        rows.extend(usage.into_iter().map(|(l, v)| Row::Info(l, v)));
        rows.push(Row::Info(
            t!("За какой срок", "Counted since", ja: "集計期間", pt: "Contado desde", zh: "统计起始", cs: "Počítáno od", es: "Contado desde", de: "Gezählt seit", fr: "Compté depuis", tr: "Sayım başlangıcı", tw: "統計起始", ko: "집계 시작").into(),
            t!("подключения адаптера; счётчики сбрасываются при его перезапуске", "the adapter connected; counters reset when it restarts", ja: "アダプターの接続時から。再起動でリセットされます", pt: "a conexão do adaptador; os contadores zeram ao reiniciar", zh: "适配器连接以来；适配器重启时计数清零", cs: "připojení adaptéru; při jeho restartu se čítače vynulují", es: "la conexión del adaptador; los contadores se reinician con él", de: "der Verbindung des Adapters; Zähler setzen bei Neustart zurück", fr: "la connexion de l’adaptateur ; les compteurs repartent à zéro à son redémarrage", tr: "adaptörün bağlanmasından beri; yeniden başlayınca sayaçlar sıfırlanır", tw: "介面卡連線以來；介面卡重新啟動時計數歸零", ko: "어댑터 연결 이후; 어댑터가 다시 시작되면 카운터가 초기화됩니다").into(),
        ));
    }
    let radio = wifi::radio();
    RADIO.set(radio);
    if let Some((_, hw)) = radio {
        rows.push(Row::Header("Wi-Fi".into()));
        let label = if hw { "Wi-Fi".into() } else { t!("Wi-Fi выключен кнопкой на устройстве", "Wi-Fi is off by the hardware switch", ja: "Wi-Fi がハードウェア スイッチでオフになっています", pt: "O Wi-Fi está desligado pela chave de hardware", zh: "Wi-Fi 已被硬件开关关闭", es: "El Wi-Fi está apagado con el interruptor físico", de: "Wi-Fi ist über den Hardwareschalter ausgeschaltet", fr: "Le Wi-Fi est désactivé par le commutateur matériel", tr: "Wi-Fi donanım anahtarıyla kapalı", tw: "Wi-Fi 已被硬體開關關閉").into() };
        rows.push(Row::Switch(label, radio_on(), Op::Radio));
        for n in wifi::list().into_iter().take(12) {
            let note = wifi_note(&n);
            rows.push(Row::Wifi(n, note));
        }
        if wifi::DENIED.load(std::sync::atomic::Ordering::Relaxed) {
            rows.push(Row::Info(t!("Список сетей скрыт Windows", "Windows hides the networks", ja: "Windows がネットワークを非表示にしています", pt: "O Windows oculta as redes", zh: "Windows 隐藏了网络列表", es: "Windows oculta las redes", de: "Windows blendet die Netzwerke aus", fr: "Windows masque les réseaux", tr: "Windows ağları gizliyor", tw: "Windows 已隱藏網路清單").into(), t!("включите геолокацию для приложений", "turn on location for desktop apps", ja: "アプリの位置情報を有効にしてください", pt: "ative a localização para aplicativos", zh: "请为桌面应用开启定位", es: "activa la ubicación para las aplicaciones de escritorio", de: "Standort für Desktop-Apps aktivieren", fr: "activez la localisation pour les applications de bureau", tr: "masaüstü uygulamaları için konumu aç", tw: "請為桌面應用程式開啟位置權限").into()));
        }
        if radio.is_some_and(|r| r.0 && r.1) {
            rows.push(Row::Cycle(t!("Другая сеть…", "Other network…", ja: "その他のネットワーク…", pt: "Outra rede…", zh: "其他网络…", es: "Otra red…", de: "Anderes Netzwerk …", fr: "Autre réseau…", tr: "Diğer ağ…", tw: "其他網路…").into(), String::new(), Op::Hidden));
        }
    }
    rows.push(Row::Header(t!("Мобильная точка доступа", "Mobile hotspot", ja: "モバイル ホットスポット", pt: "Hotspot móvel", zh: "移动热点", es: "Punto de acceso móvil", de: "Mobiler Hotspot", fr: "Point d’accès mobile", tr: "Mobil erişim noktası", tw: "行動熱點").into()));
    let hs = hotspot::state();
    let label = if hs.on.is_some() { t!("Раздавать интернет по Wi-Fi", "Share the internet over Wi-Fi", ja: "Wi-Fi でインターネットを共有", pt: "Compartilhar a internet por Wi-Fi", zh: "通过 Wi-Fi 共享网络", es: "Compartir internet por Wi-Fi", de: "Internet über Wi-Fi teilen", fr: "Partager la connexion Internet via le Wi-Fi", tr: "İnterneti Wi-Fi üzerinden paylaş", tw: "透過 Wi-Fi 分享網路") } else { t!("Точка доступа: нет подключения к интернету для раздачи", "Hotspot: no internet connection to share", ja: "ホットスポット: 共有できるインターネット接続がありません", pt: "Hotspot: sem conexão com a internet para compartilhar", zh: "移动热点：没有可共享的互联网连接", es: "Punto de acceso: no hay conexión a internet para compartir", de: "Hotspot: keine Internetverbindung zum Teilen", fr: "Point d’accès\u{00a0}: aucune connexion Internet à partager", tr: "Erişim noktası: paylaşılacak internet bağlantısı yok", tw: "行動熱點：沒有可分享的網際網路連線") };
    rows.push(Row::Switch(label.into(), hot_on(), Op::Hot));
    if hs.on.is_some() {
        rows.push(Row::Cycle(t!("Имя сети", "Network name", ja: "ネットワーク名", pt: "Nome da rede", zh: "网络名称", es: "Nombre de red", de: "Netzwerkname", fr: "Nom du réseau", tr: "Ağ adı", tw: "網路名稱").into(), hot_name(), Op::HotName));
        rows.push(Row::Cycle(t!("Пароль сети", "Network password", ja: "ネットワーク パスワード", pt: "Senha da rede", zh: "网络密码", es: "Contraseña de red", de: "Netzwerkkennwort", fr: "Mot de passe du réseau", tr: "Ağ parolası", tw: "網路密碼").into(), hot_pass(), Op::HotPass));
    }
    if !hs.note.is_empty() {
        rows.push(Row::Info(t!("Последняя ошибка", "Last error", ja: "最後のエラー", pt: "Último erro", zh: "上次错误", es: "Último error", de: "Letzter Fehler", fr: "Dernière erreur", tr: "Son hata", tw: "上次錯誤").into(), hs.note));
    }
    rows.push(Row::Header("VPN".into()));
    let vpns = ext::vpns();
    if vpns.is_empty() {
        rows.push(Row::Info(t!("VPN-подключения", "VPN connections", ja: "VPN 接続", pt: "Conexões VPN", zh: "VPN 连接", es: "Conexiones VPN", de: "VPN-Verbindungen", fr: "Connexions VPN", tr: "VPN bağlantıları", tw: "VPN 連線").into(), t!("не настроены", "none set up", ja: "未設定", pt: "nenhuma configurada", zh: "尚未设置", es: "ninguna configurada", de: "keine eingerichtet", fr: "aucune configuration", tr: "henüz ayarlanmamış", tw: "尚未設定").into()));
    }
    for v in vpns {
        let state = if v.on { t!("Подключено", "Connected", ja: "接続済み", pt: "Conectado", zh: "已连接", es: "Conectado", de: "Verbunden", fr: "Connecté", tr: "Bağlı", tw: "已連線") } else { t!("Отключено", "Disconnected", ja: "切断", pt: "Desconectado", zh: "已断开", es: "Desconectado", de: "Getrennt", fr: "Déconnecté", tr: "Bağlı değil", tw: "已中斷連線") };
        rows.push(Row::Item(v.name.clone(), state.into(), Cmd::Vpn(v)));
    }
    rows.push(Row::Header(t!("Прокси-сервер", "Proxy", ja: "プロキシ", pt: "Proxy", zh: "代理").into()));
    rows.push(toggle_row(t!("Использовать прокси-сервер", "Use a proxy server", ja: "プロキシ サーバーを使う", pt: "Usar um servidor proxy", zh: "使用代理服务器", es: "Usar un servidor proxy", de: "Proxyserver verwenden", fr: "Utiliser un serveur proxy", tr: "Proxy sunucusu kullan", tw: "使用 Proxy 伺服器"), ext::INET, "ProxyEnable", 1, 0));
    rows.push(Row::Cycle(t!("Адрес прокси-сервера", "Proxy address", ja: "プロキシ アドレス", pt: "Endereço do proxy", zh: "代理地址", es: "Dirección del proxy", de: "Proxyadresse", fr: "Adresse du proxy", tr: "Proxy adresi", tw: "Proxy 位址").into(), ext::proxy_text(), Op::Proxy));
    rows.push(Row::Cycle(t!("Скрипт настройки (PAC)", "Setup script (PAC)", ja: "セットアップ スクリプト (PAC)", pt: "Script de configuração (PAC)", zh: "设置脚本 (PAC)", es: "Script de configuración (PAC)", de: "Konfigurationsskript (PAC)", fr: "Script de configuration (PAC)", tr: "Kurulum betiği (PAC)", tw: "設定指令碼 (PAC)").into(), ext::pac_text(), Op::Pac));
    rows
}

pub(super) fn toggle_row(label: &str, key: &str, name: &'static str, on_when: u32, default: u32) -> Row {
    let on = is_on(sys::dword(HKEY_CURRENT_USER, key, name), on_when, default);
    Row::Toggle { label: label.into(), key: key.into(), name, on_when, on }
}

pub(super) fn display_rows() -> Vec<Row> {
    // Rows come from the display helper's snapshot (display.rs); building
    // them runs no native display call on this thread. Until the first
    // snapshot lands the page says so instead of reading the driver here.
    display::refresh_async(false);
    let head = |s: &str| Row::Header(s.into());
    let mut rows = vec![head(t!("Дисплеи", "Displays", ja: "ディスプレイ", pt: "Telas", zh: "显示器", es: "Pantallas", de: "Bildschirme", fr: "Écrans", tr: "Ekranlar", tw: "顯示器", ko: "디스플레이"))];
    let snap = display::snapshot();
    if snap.is_none() {
        rows.push(Row::Info(t!("Дисплеи", "Displays", ja: "ディスプレイ", pt: "Telas", zh: "显示器", cs: "Displeje", es: "Pantallas", de: "Bildschirme", fr: "Écrans", tr: "Ekranlar", tw: "顯示器", ko: "디스플레이").into(), t!("проверка…", "checking…", ja: "確認中…", pt: "verificando…", zh: "正在检查…", cs: "kontrola…", es: "comprobando…", de: "Prüfung läuft …", fr: "vérification…", tr: "kontrol ediliyor…", tw: "正在檢查…", ko: "확인 중…").into()));
    }
    if snap.as_ref().is_some_and(|s| s.layout.len() > 1) {
        rows.extend((0..4).map(Row::Arrange));
    }
    rows.extend([
        Row::Cycle(t!("Дисплей", "Display", ja: "ディスプレイ", pt: "Tela", zh: "显示器", es: "Pantalla", de: "Bildschirm", fr: "Écran", tr: "Ekran", tw: "顯示器", ko: "디스플레이").into(), monitor_text(), Op::Monitor),
        Row::Cycle(t!("Несколько экранов", "Multiple displays", ja: "複数のディスプレイ", pt: "Várias telas", zh: "多显示器", es: "Varias pantallas", de: "Mehrere Bildschirme", fr: "Écrans multiples", tr: "Birden çok ekran", tw: "多個顯示器", ko: "다중 디스플레이").into(), topo_text(), Op::Topology),
        Row::Cycle(t!("Основной дисплей", "Main display", ja: "メイン ディスプレイ", pt: "Tela principal", zh: "主显示器", es: "Pantalla principal", de: "Hauptbildschirm", fr: "Écran principal", tr: "Ana ekran", tw: "主顯示器", ko: "기본 디스플레이").into(), primary_text(), Op::Primary),
        head(t!("Выбранный дисплей", "Selected display", ja: "選択したディスプレイ", pt: "Tela selecionada", zh: "所选显示器", es: "Pantalla seleccionada", de: "Ausgewählter Bildschirm", fr: "Écran sélectionné", tr: "Seçili ekran", tw: "選取的顯示器", ko: "선택한 디스플레이")),
        Row::Cycle(t!("Разрешение", "Resolution", ja: "解像度", pt: "Resolução", zh: "分辨率", es: "Resolución", de: "Auflösung", fr: "Résolution", tr: "Çözünürlük", tw: "解析度", ko: "해상도").into(), res_text(), Op::Res),
        Row::Cycle(t!("Частота обновления", "Refresh rate", ja: "リフレッシュ レート", pt: "Taxa de atualização", zh: "刷新率", es: "Frecuencia de actualización", de: "Bildwiederholrate", fr: "Fréquence de rafraîchissement", tr: "Yenileme hızı", tw: "重新整理率", ko: "새로 고침 빈도").into(), hz_text(), Op::Hz),
        Row::Cycle(t!("Масштаб", "Scale", ja: "拡大縮小", pt: "Escala", zh: "缩放", es: "Escala", de: "Skalierung", fr: "Échelle", tr: "Ölçek", tw: "縮放比例", ko: "배율").into(), scale_text(), Op::Scale),
        Row::Cycle(t!("Ориентация", "Orientation", ja: "向き", pt: "Orientação", zh: "方向", es: "Orientación", de: "Ausrichtung", tr: "Yön", tw: "顯示方向", ko: "화면 방향").into(), orient_text(), Op::Orient),
        Row::Switch(t!("HDR", "HDR", ja: "HDR", pt: "HDR", zh: "HDR").into(), hdr_on(), Op::Hdr),
    ]);
    // the topbar's bar on a second display, or none there; the main display always keeps its own
    if snap.as_ref().is_some_and(|s| s.layout.len() > 1) && topbar_installed() {
        rows.push(Row::Switch(t!("Панель задач на этом дисплее", "Taskbar on this display", ja: "このディスプレイにタスクバーを表示", pt: "Barra de tarefas nesta tela", zh: "在此显示器上显示任务栏", es: "Barra de tareas en esta pantalla", de: "Taskleiste auf diesem Bildschirm", fr: "Barre des tâches sur cet écran", tr: "Bu ekranda görev çubuğu", tw: "在此顯示器上顯示工作列", ko: "이 디스플레이에 작업 표시줄 표시").into(), bar_here_on(), Op::BarHere));
    }
    rows.extend([
        head(t!("Цвет", "Colour", ja: "色", pt: "Cor", zh: "颜色", es: "Color", de: "Farbe", fr: "Couleur", tr: "Renk", tw: "色彩", ko: "색상")),
        Row::Cycle(t!("Ночной свет", "Night light", ja: "夜間モード", pt: "Luz noturna", zh: "夜间模式", es: "Luz nocturna", de: "Nachtlicht", fr: "Éclairage nocturne", tr: "Gece ışığı", tw: "夜間光線", ko: "야간 모드").into(), ext::night_text(), Op::Night),
    ]);
    rows.extend(extra::multitasking_rows());
    rows
}

pub(super) fn sound_rows() -> Vec<Row> {
    // Rows come from the sound worker's last read (audio.rs); building them
    // enumerates nothing and calls no factory, so a refresh cannot stall or
    // crash the window. Until the first read lands the page says so.
    let st = audio::state();
    let head = |s: &str| Row::Header(s.into());
    let on = |muted: Option<bool>| muted.map(|m| !m);
    let mut rows = vec![
        head(t!("Вывод", "Output", ja: "出力", pt: "Saída", zh: "输出", cs: "Výstup", es: "Salida", de: "Ausgabe", fr: "Sortie", tr: "Çıkış", tw: "輸出", ko: "출력")),
        Row::Mixer {
            label: t!("Основной вывод", "Main output", ja: "メイン出力", pt: "Saída principal", zh: "主输出", cs: "Hlavní výstup", es: "Salida principal", de: "Hauptausgabe", fr: "Sortie principale", tr: "Ana çıkış", tw: "主要輸出", ko: "기본 출력").into(),
            sub: if st.known { st.out_name.clone() } else { String::new() },
            src: audio::Src::Out,
            on: on(sound_muted()),
            mute: Op::Mute,
            out: Some((t!("Сменить вывод", "Change output", ja: "出力を変更", pt: "Mudar saída", zh: "更改输出", cs: "Změnit výstup", es: "Cambiar salida", de: "Ausgabe ändern", fr: "Changer de sortie", tr: "Çıkışı değiştir", tw: "變更輸出", ko: "출력 변경").into(), Op::OutDev)),
        },
    ];
    if !st.format.is_empty() {
        rows.push(Row::Info(
            t!("Формат звука", "Sound format", ja: "サウンド形式", pt: "Formato de som", zh: "声音格式", cs: "Formát zvuku", es: "Formato de sonido", de: "Soundformat", fr: "Format audio", tr: "Ses biçimi", tw: "音效格式", ko: "소리 형식").into(),
            st.format.clone(),
        ));
    }
    rows.push(head(t!("Приложения", "Apps", ja: "アプリ", pt: "Apps", zh: "应用", cs: "Aplikace", es: "Aplicaciones", de: "Apps", fr: "Applications", tr: "Uygulamalar", tw: "應用程式", ko: "앱")));
    if !st.known {
        rows.push(Row::Info(
            t!("Приложения со звуком", "Apps with sound", ja: "音を出しているアプリ", pt: "Apps com som", zh: "正在发声的应用", cs: "Aplikace se zvukem", es: "Aplicaciones con sonido", de: "Apps mit Ton", fr: "Applications avec du son", tr: "Ses kullanan uygulamalar", tw: "正在播放音效的應用程式", ko: "소리가 나는 앱").into(),
            t!("проверка…", "checking…", ja: "確認中…", pt: "verificando…", zh: "正在检查…", cs: "kontrola…", es: "comprobando…", de: "Prüfung läuft …", fr: "vérification…", tr: "kontrol ediliyor…", tw: "正在檢查…", ko: "확인 중…").into(),
        ));
    } else if st.apps.is_empty() {
        rows.push(Row::Info(
            t!("Приложения со звуком", "Apps with sound", ja: "音を出しているアプリ", pt: "Apps com som", zh: "正在发声的应用", cs: "Aplikace se zvukem", es: "Aplicaciones con sonido", de: "Apps mit Ton", fr: "Applications avec du son", tr: "Ses kullanan uygulamalar", tw: "正在播放音效的應用程式", ko: "소리가 나는 앱").into(),
            t!("сейчас нет", "none right now", ja: "現在なし", pt: "nenhum no momento", zh: "当前没有", cs: "teď žádné", es: "ninguna por ahora", de: "derzeit keine", fr: "aucune pour le moment", tr: "şu anda yok", tw: "目前無項目", ko: "지금은 없음").into(),
        ));
    }
    let mut routed: Vec<String> = vec![]; // one output picker per app, not per device row
    for a in &st.apps {
        // One row per app on each output it plays on, plus one row per
        // remembered app that is silent right now. An app with its own
        // output setting keeps it; the choice here routes apps without one.
        // The picker never just vanishes: when routing is unavailable it
        // stays, says so, and a click probes again; a remembered app that
        // is not running says to open it first (the preset needs its pid).
        let out = if a.session && a.pid == 0 {
            None // system sounds follow the main output
        } else if !st.known {
            None
        } else if !st.routing {
            Some((t!("Недоступно", "Unavailable", ja: "利用不可", pt: "Indisponível", zh: "不可用", cs: "Nedostupné", es: "No disponible", de: "Nicht verfügbar", fr: "Indisponible", tr: "Kullanılamıyor", tw: "無法使用", ko: "사용 불가").into(), Op::SoundRetry))
        } else if a.pid == 0 {
            Some((t!("Откройте приложение", "Open the app first", ja: "先にアプリを開く", pt: "Abra o app primeiro", zh: "请先打开应用", cs: "Nejprve otevřete aplikaci", es: "Abre primero la app", de: "App zuerst öffnen", fr: "Ouvrez d’abord l’app", tr: "Önce uygulamayı açın", tw: "請先開啟應用程式", ko: "먼저 앱을 여세요").into(), Op::SoundRetry))
        } else if !routed.contains(&if a.exe.is_empty() { a.pid.to_string() } else { a.exe.to_lowercase() }) {
            routed.push(if a.exe.is_empty() { a.pid.to_string() } else { a.exe.to_lowercase() });
            let cur = st.routed.iter().find(|(pid, _)| *pid == a.pid).and_then(|(_, id)| id.as_ref());
            let value = cur
                .and_then(|id| st.outputs.iter().find(|d| &d.0 == id))
                .map(|d| d.1.clone())
                .unwrap_or_else(|| t!("По умолчанию", "Default", ja: "既定", pt: "Padrão", zh: "默认", cs: "Výchozí", es: "Predeterminado", de: "Standard", fr: "Par défaut", tr: "Varsayılan", tw: "預設", ko: "기본값").to_string());
            Some((value, Op::AppOut(a.pid)))
        } else {
            None
        };
        let sub = if a.session && a.live {
            tf!("Сейчас играет · Вывод: {}", "Playing now · Output: {}", ja: "再生中 · 出力: {}", pt: "Tocando agora · Saída: {}", zh: "正在播放 · 输出：{}", cs: "Právě hraje · Výstup: {}", es: "Sonando ahora · Salida: {}", de: "Spielt gerade · Ausgabe: {}", fr: "Joue maintenant · Sortie : {}", tr: "Şu an çalıyor · Çıkış: {}", tw: "正在播放 · 輸出：{}", ko: "지금 재생 중 · 출력: {}", a.device)
        } else if a.session {
            tf!("Вывод: {}", "Output: {}", ja: "出力: {}", pt: "Saída: {}", zh: "输出：{}", cs: "Výstup: {}", es: "Salida: {}", de: "Ausgabe: {}", fr: "Sortie : {}", tr: "Çıkış: {}", tw: "輸出：{}", ko: "출력: {}", a.device)
        } else if a.pid != 0 {
            t!("Сейчас тихо — вывод можно задать заранее", "Silent right now — its output can be preset", ja: "現在は無音 — 出力を事前に設定できます", pt: "Silencioso agora — a saída pode ser predefinida", zh: "当前无声 — 可以预设输出", cs: "Právě ticho — výstup lze přednastavit", es: "En silencio ahora — su salida se puede preajustar", de: "Gerade still — die Ausgabe kann voreingestellt werden", fr: "Silencieux — sa sortie peut être préréglée", tr: "Şu an sessiz — çıkışı önceden ayarlanabilir", tw: "目前無聲 — 可以預設輸出", ko: "지금은 조용함 — 출력을 미리 설정할 수 있음").into()
        } else {
            t!("Сейчас тихо — откройте приложение, чтобы задать вывод", "Silent right now — open the app to set its output", ja: "現在は無音 — 出力を設定するにはアプリを開いてください", pt: "Silencioso agora — abra o app para definir a saída", zh: "当前无声 — 打开应用以设置输出", cs: "Právě ticho — výstup nastavíte po otevření aplikace", es: "En silencio ahora — abre la app para ajustar su salida", de: "Gerade still — zum Einstellen der Ausgabe die App öffnen", fr: "Silencieux — ouvrez l’app pour régler sa sortie", tr: "Şu an sessiz — çıkışını ayarlamak için uygulamayı açın", tw: "目前無聲 — 開啟應用程式以設定輸出", ko: "지금은 조용함 — 출력을 설정하려면 앱을 여세요").into()
        };
        rows.push(Row::Mixer {
            label: a.name.clone(),
            sub,
            src: audio::Src::App(a.pid, a.dev),
            on: on(a.muted),
            mute: Op::AppMute(a.pid, a.dev),
            out,
        });
    }
    if st.known && !st.routing {
        rows.push(Row::Info(
            t!("Вывод для каждого приложения", "Output per app", ja: "アプリごとの出力", pt: "Saída por app", zh: "每个应用的输出", cs: "Výstup pro každou aplikaci", es: "Salida por aplicación", de: "Ausgabe pro App", fr: "Sortie par application", tr: "Uygulama başına çıkış", tw: "每個應用程式的輸出", ko: "앱별 출력").into(),
            // the reason, not a shrug: each code is a different Windows
            // answer, and the HRESULT diagnostics after the code are shown
            // verbatim so a failure can be reported exactly as it happened
            {
                let (code, diag) = st.routing_reason.split_once(':').unwrap_or((st.routing_reason.as_str(), ""));
                let text = match code {
                "unknown-guid" => t!("эта сборка Windows отвечает незнакомым интерфейсом маршрутизации", "this Windows build answers with an unknown routing interface", ja: "この Windows ビルドは未知のルーティング インターフェイスで応答します", pt: "esta build do Windows responde com uma interface de roteamento desconhecida", zh: "此 Windows 版本返回了未知的路由接口", cs: "tato verze Windows odpovídá neznámým rozhraním směrování", es: "esta compilación de Windows responde con una interfaz de enrutamiento desconocida", de: "diese Windows-Version antwortet mit einer unbekannten Routing-Schnittstelle", fr: "cette version de Windows répond avec une interface de routage inconnue", tr: "bu Windows sürümü bilinmeyen bir yönlendirme arabirimiyle yanıt veriyor", tw: "此 Windows 版本傳回未知的路由介面", ko: "이 Windows 빌드는 알 수 없는 라우팅 인터페이스로 응답합니다"),
                "helper-dead" => t!("служба маршрутизации Windows не ответила", "the Windows routing service did not answer", ja: "Windows のルーティング サービスが応答しませんでした", pt: "o serviço de roteamento do Windows não respondeu", zh: "Windows 路由服务没有响应", cs: "služba směrování Windows neodpověděla", es: "el servicio de enrutamiento de Windows no respondió", de: "der Windows-Routingdienst hat nicht geantwortet", fr: "le service de routage Windows n’a pas répondu", tr: "Windows yönlendirme hizmeti yanıt vermedi", tw: "Windows 路由服務沒有回應", ko: "Windows 라우팅 서비스가 응답하지 않았습니다"),
                "helper-empty" => t!("служба маршрутизации Windows ответила пустым ответом", "the Windows routing helper answered with nothing", ja: "Windows のルーティング ヘルパーが空の応答を返しました", pt: "o auxiliar de roteamento do Windows respondeu vazio", zh: "Windows 路由助手返回了空响应", cs: "pomocník směrování Windows odpověděl prázdně", es: "el asistente de enrutamiento de Windows respondió vacío", de: "der Windows-Routing-Helfer antwortete leer", fr: "l’assistant de routage Windows a répondu vide", tr: "Windows yönlendirme yardımcısı boş yanıt verdi", tw: "Windows 路由助手回傳了空回應", ko: "Windows 라우팅 도우미가 빈 응답을 반환했습니다"),
                _ => t!("Windows не предоставляет маршрутизацию по приложениям на этом компьютере", "Windows does not offer per-app routing on this PC", ja: "この PC では Windows がアプリごとのルーティングを提供していません", pt: "o Windows não oferece roteamento por app neste PC", zh: "此电脑上的 Windows 不提供按应用路由", cs: "Windows na tomto počítači nenabízí směrování podle aplikací", es: "Windows no ofrece enrutamiento por aplicación en este PC", de: "Windows bietet auf diesem PC kein Routing pro App an", fr: "Windows ne propose pas le routage par application sur ce PC", tr: "Windows bu bilgisayarda uygulama başına yönlendirme sunmuyor", tw: "此電腦上的 Windows 不提供依應用程式路由", ko: "이 PC의 Windows는 앱별 라우팅을 제공하지 않습니다"),
                };
                if diag.is_empty() { text.into() } else { format!("{text} [{diag}]") }
            },
        ));
        // the way back: probe again now, not only on the next page open
        rows.push(Row::Cycle(
            t!("Проверить вывод по приложениям ещё раз", "Check per-app output again", ja: "アプリごとの出力を再確認", pt: "Verificar a saída por app de novo", zh: "再次检查每个应用的输出", cs: "Znovu zkontrolovat výstup pro aplikace", es: "Comprobar de nuevo la salida por aplicación", de: "Ausgabe pro App erneut prüfen", fr: "Revérifier la sortie par application", tr: "Uygulama başına çıkışı yeniden denetle", tw: "再次檢查每個應用程式的輸出", ko: "앱별 출력 다시 확인").into(),
            t!("Попробовать ещё раз", "Try again", ja: "もう一度試す", pt: "Tentar de novo", zh: "重试", cs: "Zkusit znovu", es: "Intentar de nuevo", de: "Erneut versuchen", fr: "Réessayer", tr: "Yeniden dene", tw: "重試", ko: "다시 시도").into(),
            Op::SoundRetry,
        ));
    }
    rows.extend([
        head(t!("Микрофон", "Microphone", ja: "マイク", pt: "Microfone", zh: "麦克风", cs: "Mikrofon", es: "Micrófono", de: "Mikrofon", fr: "Microphone", tr: "Mikrofon", tw: "麥克風", ko: "마이크")),
        Row::Mixer {
            label: t!("Микрофон", "Microphone", ja: "マイク", pt: "Microfone", zh: "麦克风", cs: "Mikrofon", es: "Micrófono", de: "Mikrofon", fr: "Microphone", tr: "Mikrofon", tw: "麥克風", ko: "마이크").into(),
            sub: if st.known { st.in_name.clone() } else { String::new() },
            src: audio::Src::Mic,
            on: on(mic_muted()),
            mute: Op::MicMute,
            out: Some((t!("Сменить микрофон", "Change microphone", ja: "マイクを変更", pt: "Mudar microfone", zh: "更改麦克风", cs: "Změnit mikrofon", es: "Cambiar micrófono", de: "Mikrofon ändern", fr: "Changer de microphone", tr: "Mikrofonu değiştir", tw: "變更麥克風", ko: "마이크 변경").into(), Op::InDev)),
        },
    ]);
    // a microphone per app, for apps seen using one: the same routing path
    // as the output choice, read back before it is shown as set. When
    // routing is unavailable the row says so instead of offering a switch
    // that does nothing; when no app has used a microphone yet it says
    // where those rows will come from.
    if st.known && !st.routing {
        rows.push(Row::Info(
            t!("Микрофон для каждого приложения", "Microphone per app", ja: "アプリごとのマイク", pt: "Microfone por app", zh: "每个应用的麦克风", cs: "Mikrofon pro každou aplikaci", es: "Micrófono por aplicación", de: "Mikrofon pro App", fr: "Microphone par application", tr: "Uygulama başına mikrofon", tw: "每個應用程式的麥克風", ko: "앱별 마이크").into(),
            t!("недоступно — тот же путь, что и вывод по приложениям", "unavailable — the same path as per-app output", ja: "利用不可 — アプリごとの出力と同じ経路です", pt: "indisponível — o mesmo caminho da saída por app", zh: "不可用 — 与每个应用的输出走同一路径", cs: "nedostupné — stejná cesta jako výstup pro aplikace", es: "no disponible — el mismo camino que la salida por aplicación", de: "nicht verfügbar — derselbe Weg wie die Ausgabe pro App", fr: "indisponible — même chemin que la sortie par application", tr: "kullanılamıyor — uygulama başına çıkışla aynı yol", tw: "無法使用 — 與每個應用程式的輸出走同一路徑", ko: "사용 불가 — 앱별 출력과 같은 경로").into(),
        ));
    } else if st.known && st.mic_apps.is_empty() {
        rows.push(Row::Info(
            t!("Микрофон для каждого приложения", "Microphone per app", ja: "アプリごとのマイク", pt: "Microfone por app", zh: "每个应用的麦克风", cs: "Mikrofon pro každou aplikaci", es: "Micrófono por aplicación", de: "Mikrofon pro App", fr: "Microphone par application", tr: "Uygulama başına mikrofon", tw: "每個應用程式的麥克風", ko: "앱별 마이크").into(),
            t!("приложения, использующие микрофон, появятся здесь", "apps that use a microphone will appear here", ja: "マイクを使うアプリがここに表示されます", pt: "apps que usam microfone aparecerão aqui", zh: "使用麦克风的应用会出现在这里", cs: "aplikace používající mikrofon se objeví zde", es: "las aplicaciones que usen micrófono aparecerán aquí", de: "Apps, die ein Mikrofon nutzen, erscheinen hier", fr: "les applications qui utilisent un microphone apparaîtront ici", tr: "mikrofon kullanan uygulamalar burada görünecek", tw: "使用麥克風的應用程式會出現在這裡", ko: "마이크를 사용하는 앱이 여기에 표시됩니다").into(),
        ));
    } else {
        for (pid, name, _) in &st.mic_apps {
            let cur = st.routed_mic.iter().find(|(p, _)| p == pid).and_then(|(_, id)| id.as_ref());
            let value = cur
                .and_then(|id| st.inputs.iter().find(|d| &d.0 == id))
                .map(|d| d.1.clone())
                .unwrap_or_else(|| t!("По умолчанию", "Default", ja: "既定", pt: "Padrão", zh: "默认", cs: "Výchozí", es: "Predeterminado", de: "Standard", fr: "Par défaut", tr: "Varsayılan", tw: "預設", ko: "기본값").to_string());
            rows.push(Row::Cycle(
                tf!("Микрофон: {}", "Microphone: {}", ja: "マイク: {}", pt: "Microfone: {}", zh: "麦克风：{}", cs: "Mikrofon: {}", es: "Micrófono: {}", de: "Mikrofon: {}", fr: "Microphone : {}", tr: "Mikrofon: {}", tw: "麥克風：{}", ko: "마이크: {}", name),
                value,
                Op::AppMic(*pid),
            ));
        }
    }
    rows
}

pub(super) fn power_rows() -> Vec<Row> {
    let head = |s: &str| Row::Header(s.into());
    [
        vec![
            head(t!("Питание", "Power", ja: "電源", pt: "Energia", zh: "电源", es: "Energía", de: "Energie", fr: "Alimentation", tr: "Güç", tw: "電源", ko: "전원")),
            Row::Cycle(t!("Батарея", "Battery", ja: "バッテリー", pt: "Bateria", zh: "电池", es: "Batería", de: "Akku", fr: "Batterie", tr: "Pil", tw: "電池", ko: "배터리").into(), power::battery_text(), Op::Nop),
            Row::Cycle(t!("Схема питания", "Power plan", ja: "電源プラン", pt: "Plano de energia", zh: "电源计划", es: "Plan de energía", de: "Energiesparplan", fr: "Mode de gestion de l’alimentation", tr: "Güç planı", tw: "電源計畫", ko: "전원 관리 옵션").into(), power::plan_text(), Op::Plan),
            Row::Cycle(t!("Отключать экран через", "Turn screen off after", ja: "ディスプレイの電源を切るまでの時間", pt: "Desligar a tela após", zh: "在此时间后关闭屏幕", es: "Apagar la pantalla después de", de: "Bildschirm ausschalten nach", fr: "Éteindre l’écran après", tr: "Ekranı şu süre sonra kapat", tw: "關閉螢幕時間", ko: "화면 끄기").into(), screen_text(), Op::Screen),
            Row::Cycle(t!("Переходить в сон через", "Sleep after", ja: "スリープするまでの時間", pt: "Suspender após", zh: "在此时间后进入睡眠", es: "Suspender después de", de: "Energiesparmodus nach", fr: "Mise en veille après", tr: "Şu süre sonra uykuya geç", tw: "進入睡眠時間", ko: "절전 모드 전환").into(), sleep_text(), Op::Sleep),
            Row::Info(
                t!("Экономия заряда", "Battery saver", ja: "バッテリー節約機能", pt: "Economia de bateria", zh: "节电模式", cs: "Úspora baterie", es: "Ahorro de batería", de: "Energiesparmodus", fr: "Économiseur de batterie", tr: "Pil tasarrufu", tw: "省電模式", ko: "배터리 절약 모드").into(),
                match power::battery_saver_on() {
                    Some(true) => t!("включена сейчас", "on right now", ja: "現在オン", pt: "ligada agora", zh: "当前开启", cs: "právě zapnutá", es: "activado ahora", de: "gerade ein", fr: "activé en ce moment", tr: "şu an açık", tw: "目前開啟", ko: "지금 켜짐").into(),
                    Some(false) => t!("выключена сейчас", "off right now", ja: "現在オフ", pt: "desligada agora", zh: "当前关闭", cs: "právě vypnutá", es: "desactivado ahora", de: "gerade aus", fr: "désactivé en ce moment", tr: "şu an kapalı", tw: "目前關閉", ko: "지금 꺼짐").into(),
                    None => t!("батареи нет", "no battery", ja: "バッテリーなし", pt: "sem bateria", zh: "无电池", cs: "bez baterie", es: "sin batería", de: "kein Akku", fr: "pas de batterie", tr: "pil yok", tw: "無電池", ko: "배터리 없음").into(),
                },
            ),
            Row::Info(t!("Гибернация", "Hibernate", ja: "休止状態", pt: "Hibernar", zh: "休眠", cs: "Hibernace", es: "Hibernar", de: "Ruhezustand", fr: "Veille prolongée", tr: "Hazırda beklet", tw: "休眠", ko: "최대 절전 모드").into(), power::hibernate_text()),
            Row::Switch(t!("Быстрый запуск", "Fast startup", ja: "高速スタートアップ", pt: "Inicialização rápida", zh: "快速启动", cs: "Rychlé spuštění", es: "Inicio rápido", de: "Schnellstart", fr: "Démarrage rapide", tr: "Hızlı başlatma", tw: "快速啟動", ko: "빠른 시작").into(), power::fast_startup(), Op::FastStartup),
            head(t!("Хранилище", "Storage", ja: "ストレージ", pt: "Armazenamento", zh: "存储", es: "Almacenamiento", de: "Speicher", fr: "Stockage", tr: "Depolama", tw: "儲存空間")),
            toggle_row(t!("Контроль памяти (автоочистка)", "Storage Sense (auto cleanup)", ja: "ストレージ センサー (自動クリーンアップ)", pt: "Sensor de Armazenamento (limpeza automática)", zh: "存储感知（自动清理）", es: "Sensor de almacenamiento (limpieza automática)", de: "Speicheroptimierung (automatische Bereinigung)", fr: "Storage Sense (nettoyage automatique)", tr: "Akıllı Depolama (otomatik temizlik)", tw: "儲存空間感知器（自動清理）"), STORAGE_SENSE, "01", 1, 0),
        ],
        power::drives().into_iter().map(|(l, free, total)| Row::Info(drive_name(l), tf!("{} свободно из {}", "{} free of {}", ja: "{} 空き / {}", pt: "{} livres de {}", zh: "{} 可用，共 {}", es: "{} libres de {}", de: "{} frei von {}", fr: "{} libres sur {}", tr: "{} boş / {} toplam", tw: "可用 {}，共 {}", power::size(free), power::size(total)))).collect(),
        vec![
            head(t!("Очистка диска", "Disk cleanup", ja: "ディスク クリーンアップ", pt: "Limpeza de disco", zh: "磁盘清理", es: "Limpeza de disco", de: "Datenträgerbereinigung", fr: "Nettoyage de disque", tr: "Disk temizleme", tw: "磁碟清理")),
            Row::Item(t!("Временные файлы (старше суток)", "Temporary files (older than a day)", ja: "一時ファイル (1 日以上前)", pt: "Arquivos temporários (com mais de um dia)", zh: "临时文件（超过一天）", es: "Archivos temporales (de más de un día)", de: "Temporäre Dateien (älter als ein Tag)", fr: "Fichiers temporaires (de plus d’un jour)", tr: "Geçici dosyalar (bir günden eski)", tw: "暫存檔案（超過一天）").into(), ext::temp_text(), Cmd::CleanTemp),
            Row::Item(t!("Корзина", "Recycle Bin", ja: "ごみ箱", pt: "Lixeira", zh: "回收站", es: "Papelera de reciclaje", de: "Papierkorb", fr: "Corbeille", tr: "Geri Dönüşüm Kutusu", tw: "資源回收筒", ko: "휴지통").into(), ext::bin_text(), Cmd::EmptyBin),
        ],
    ]
    .into_iter()
    .flatten()
    .collect()
}

pub(super) fn bt_rows() -> Vec<Row> {
    let s = bt::state();
    let head = |x: &str| Row::Header(x.into());
    // before the first read lands, "no adapter" would be a guess: the page
    // says it is checking, and the read runs in the background (bt.rs)
    let label = if s.bt.is_some() || !s.known { "Bluetooth".into() } else { t!("Bluetooth: адаптера нет", "Bluetooth: no adapter", ja: "Bluetooth: アダプターなし", pt: "Bluetooth: sem adaptador", zh: "蓝牙：没有适配器", cs: "Bluetooth: žádný adaptér", es: "Bluetooth: no hay adaptador", de: "Bluetooth: kein Adapter", fr: "Bluetooth\u{00a0}: aucun adaptateur", tr: "Bluetooth: bağdaştırıcı yok", tw: "藍牙：找不到介面卡", ko: "Bluetooth: 어댑터 없음").into() };
    let mut rows = vec![head("Bluetooth"), Row::Switch(label, bt_on(), Op::Bt), Row::Switch(t!("Режим «в самолёте»", "Airplane mode", ja: "機内モード", pt: "Modo avião", zh: "飞行模式", cs: "Režim v letadle", es: "Modo avión", de: "Flugzeugmodus", fr: "Mode avion", tr: "Uçak modu", tw: "飛航模式", ko: "비행기 모드").into(), air_on(), Op::Air)];
    if !s.known || (s.loading && s.bt == Some(true) && s.paired.is_empty()) {
        rows.push(Row::Info(t!("Bluetooth", "Bluetooth", ja: "Bluetooth", pt: "Bluetooth", zh: "蓝牙", cs: "Bluetooth", es: "Bluetooth", de: "Bluetooth", fr: "Bluetooth", tr: "Bluetooth", tw: "藍牙", ko: "Bluetooth").into(), t!("проверка…", "checking…", ja: "確認中…", pt: "verificando…", zh: "正在检查…", cs: "kontrola…", es: "comprobando…", de: "Prüfung läuft …", fr: "vérification…", tr: "kontrol ediliyor…", tw: "正在檢查…", ko: "확인 중…").into()));
    }
    if s.bt == Some(true) {
        rows.push(head(t!("Сопряжённые устройства", "Paired devices", ja: "ペアリング済みデバイス", pt: "Dispositivos pareados", zh: "已配对设备", es: "Dispositivos emparejados", de: "Gekoppelte Geräte", fr: "Appareils associés", tr: "Eşleştirilmiş aygıtlar", tw: "已配對裝置")));
        if s.paired.is_empty() && !s.loading {
            rows.push(Row::Info(t!("Устройства", "Devices", ja: "デバイス", pt: "Dispositivos", zh: "设备", es: "Dispositivos", de: "Geräte", fr: "Appareils", tr: "Aygıtlar", tw: "裝置").into(), t!("нет", "none", ja: "なし", pt: "nenhum", zh: "无", es: "ninguno", de: "keine", fr: "aucun", tr: "yok", tw: "無").into()));
        }
        for d in &s.paired {
            let st = if d.connected { t!("Подключено", "Connected", ja: "接続済み", pt: "Conectado", zh: "已连接", es: "Conectado", de: "Verbunden", fr: "Connecté", tr: "Bağlı", tw: "已連線") } else { t!("Сопряжено", "Paired", ja: "ペアリング済み", pt: "Pareado", zh: "已配对", es: "Emparejado", de: "Gekoppelt", fr: "Associé", tr: "Eşleştirildi", tw: "已配對") };
            let mut parts = vec![bt::kind_text(d.kind).to_string(), st.to_string()];
            if let Some(level) = d.battery {
                parts.push(format!("{level}%"));
            }
            rows.push(Row::Item(d.name.clone(), parts.into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · "), Cmd::BtDevice(d.id.clone())));
        }
        rows.push(head(t!("Устройства поблизости", "Nearby devices", ja: "近くのデバイス", pt: "Dispositivos próximos", zh: "附近的设备", es: "Dispositivos cercanos", de: "Geräte in der Nähe", fr: "Appareils à proximité", tr: "Yakındaki aygıtlar", tw: "附近的裝置")));
        rows.push(Row::Item(t!("Найти устройства", "Find devices", ja: "デバイスを検索", pt: "Procurar dispositivos", zh: "查找设备", es: "Buscar dispositivos", de: "Geräte suchen", fr: "Rechercher des appareils", tr: "Aygıtları bul", tw: "尋找裝置").into(), if s.scanning { t!("поиск…", "searching…", ja: "検索中…", pt: "procurando…", zh: "正在搜索…", es: "buscando…", de: "Suche läuft …", fr: "recherche…", tr: "aranıyor…", tw: "正在搜尋…").into() } else { String::new() }, Cmd::BtScan));
        // a paired device can reappear nearby under its other (classic/LE) id: match the name too
        for d in s.nearby.iter().filter(|d| !s.paired.iter().any(|p| p.id == d.id || p.name.trim().eq_ignore_ascii_case(d.name.trim()))) {
            rows.push(Row::Item(d.name.clone(), t!("Сопрячь", "Pair", ja: "ペアリング", pt: "Parear", zh: "配对", es: "Emparejar", de: "Koppeln", fr: "Associer", tr: "Eşleştir", tw: "配對").into(), Cmd::BtPair(d.id.clone())));
        }
        // Explorer's tray icon for this is gone without Explorer (#341)
        rows.push(head(t!("Передача файлов", "File transfer", ja: "ファイル転送", pt: "Transferência de arquivos", zh: "文件传输", es: "Transferencia de archivos", de: "Dateiübertragung", fr: "Transfert de fichiers", tr: "Dosya aktarımı", tw: "檔案傳輸")));
        rows.push(Row::Item(t!("Отправить файлы", "Send files", ja: "ファイルを送信", pt: "Enviar arquivos", zh: "发送文件", es: "Enviar archivos", de: "Dateien senden", fr: "Envoyer des fichiers", tr: "Dosya gönder", tw: "傳送檔案").into(), String::new(), Cmd::BtFiles("-send")));
        rows.push(Row::Item(t!("Получить файлы", "Receive files", ja: "ファイルを受信", pt: "Receber arquivos", zh: "接收文件", es: "Recibir archivos", de: "Dateien empfangen", fr: "Recevoir des fichiers", tr: "Dosya al", tw: "接收檔案").into(), String::new(), Cmd::BtFiles("-receive")));
    }
    rows.extend(extra::mouse_printer_rows());
    rows
}

/// Version, size and install date, whatever of them the program registered (#357).
pub(super) fn app_info(a: &ext::App) -> String {
    let size = if a.kb == 0 { String::new() } else { format!("{:.1} MB", a.kb as f64 / 1024.0) };
    let d = &a.date;
    let date = if d.len() == 8 && d.bytes().all(|c| c.is_ascii_digit()) { format!("{}-{}-{}", &d[..4], &d[4..6], &d[6..]) } else { String::new() };
    [a.version.clone(), size, date].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")
}

pub(super) fn filter_apps(a: &mut App, text: &str) {
    a.app_query = text.trim().to_lowercase();
    // A different app can now occupy the same row. Require a fresh confirmation.
    (a.scroll, a.hover, a.armed) = (0, None, None);
}

thread_local! {
    /// The current defaults, read once per Apps-page visit: apps_rows runs on every search
    /// keystroke and refresh, and six registry reads there were part of the lag.
    static DEFAULT_APPS: std::cell::RefCell<Option<Vec<(String, String)>>> = const { std::cell::RefCell::new(None) };
}

/// Drops the cached defaults; the next Apps visit reads them again.
pub(super) fn forget_default_apps() {
    DEFAULT_APPS.with_borrow_mut(|c| *c = None);
}

/// (label, current default) for the associations people actually change.
fn default_apps() -> Vec<(String, String)> {
    if let Some(cached) = DEFAULT_APPS.with_borrow(|c| c.clone()) {
        return cached;
    }
    let fresh = read_default_apps();
    DEFAULT_APPS.with_borrow_mut(|c| *c = Some(fresh.clone()));
    fresh
}

fn read_default_apps() -> Vec<(String, String)> {
    let user_choice = |key: String| {
        sys::string(HKEY_CURRENT_USER, &key, "ProgId")
            .map(|p| p.split('.').next().unwrap_or(&p).to_string())
            .filter(|p| !p.is_empty())
            .unwrap_or_else(|| "?".into())
    };
    let proto = |p: &str| user_choice(format!(r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\{p}\UserChoice"));
    let ext = |e: &str| user_choice(format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\{e}\UserChoice"));
    vec![
        (t!("Браузер", "Browser", ja: "ブラウザー", pt: "Navegador", zh: "浏览器", cs: "Prohlížeč", es: "Navegador", de: "Browser", fr: "Navigateur", tr: "Tarayıcı", tw: "瀏覽器", ko: "브라우저").into(), proto("https")),
        (t!("Почта", "Mail", ja: "メール", pt: "E-mail", zh: "邮件", cs: "Pošta", es: "Correo", de: "Mail", fr: "Courrier", tr: "Posta", tw: "郵件", ko: "메일").into(), proto("mailto")),
        ("PDF".into(), ext(".pdf")),
        (t!("Изображения", "Pictures", ja: "画像", pt: "Imagens", zh: "图片", cs: "Obrázky", es: "Imágenes", de: "Bilder", fr: "Images", tr: "Resimler", tw: "圖片", ko: "사진").into(), ext(".jpg")),
        (t!("Видео", "Videos", ja: "ビデオ", pt: "Vídeos", zh: "视频", cs: "Videa", es: "Vídeos", de: "Videos", fr: "Vidéos", tr: "Videolar", tw: "影片", ko: "동영상").into(), ext(".mp4")),
        (t!("Музыка", "Music", ja: "音楽", pt: "Música", zh: "音乐", cs: "Hudba", es: "Música", de: "Musik", fr: "Musique", tr: "Müzik", tw: "音樂", ko: "음악").into(), ext(".mp3")),
    ]
}

pub(super) fn apps_rows(apps: &[ext::App], query: &str, by_date: bool) -> Vec<Row> {
    let mut list: Vec<_> = apps.iter().filter(|a| query.is_empty() || a.search_name.contains(query)).collect();
    let count = if query.is_empty() { apps.len().to_string() } else { format!("{} / {}", list.len(), apps.len()) };
    let mut rows = vec![Row::Header(tf!("Установленные программы: {}", "Installed programs: {}", ja: "インストール済みのプログラム: {}", pt: "Programas instalados: {}", zh: "已安装程序：{}", es: "Programas instalados: {}", de: "Installierte Programme: {}", fr: "Programmes installés\u{00a0}: {}", tr: "Kurulu programlar: {}", tw: "已安裝程式：{}", count))];
    let order = if by_date { t!("по дате установки", "install date", ja: "インストール日", pt: "data de instalação", zh: "安装日期", es: "fecha de instalación", de: "nach Installationsdatum", fr: "date d’installation", tr: "kurulum tarihi", tw: "安裝日期") } else { t!("по имени", "name", ja: "名前", pt: "nome", zh: "名称", es: "nombre", de: "nach Name", fr: "nom", tr: "ad", tw: "名稱") };
    rows.push(Row::Item(t!("Приложения по умолчанию", "Default apps", ja: "既定のアプリ", pt: "Aplicativos padrão", zh: "默认应用", es: "Aplicaciones predeterminadas", de: "Standard-Apps", fr: "Applications par défaut", tr: "Varsayılan uygulamalar", tw: "預設應用程式").into(), t!("открыть параметры Windows", "open Windows Settings", ja: "Windows の設定を開く", pt: "abrir as Configurações do Windows", zh: "打开 Windows 设置", es: "abrir Configuración de Windows", de: "Windows-Einstellungen öffnen", fr: "ouvrir les paramètres Windows", tr: "Windows Ayarları'nı aç", tw: "開啟 Windows 設定").into(), Cmd::DefaultApps));
    // the current defaults, read from UserChoice: changing them is hash-protected by Windows
    // (a written ProgId without the hash is ignored), so the change itself stays in Windows'
    // page above, but what is chosen now is shown here for real
    for (label, prog) in default_apps() {
        rows.push(Row::Info(label, prog));
    }
    rows.push(Row::Item(t!("Сортировка", "Sort by", ja: "並べ替え", pt: "Classificar por", zh: "排序方式", es: "Ordenar por", de: "Sortieren nach", fr: "Trier par", tr: "Sırala", tw: "排序方式").into(), order.into(), Cmd::AppsSort));
    if list.is_empty() && !query.is_empty() {
        rows.push(Row::Info(t!("Ничего не найдено", "No matching apps", ja: "該当するアプリはありません", pt: "Nenhum aplicativo encontrado", zh: "没有匹配的应用", es: "No se encontraron aplicaciones", de: "Keine passenden Apps", fr: "Aucune application trouvée", tr: "Eşleşen uygulama yok", tw: "沒有符合的應用程式", ko: "일치하는 앱 없음").into(), String::new()));
    }
    if by_date {
        list.sort_by(|a, b| b.date.cmp(&a.date)); // newest first, undated last
    }
    rows.extend(list.into_iter().map(|a| Row::Item(a.name.clone(), app_info(a), Cmd::Uninstall(a.uninstall.clone(), a.icon.clone()))));
    rows
}

pub(super) fn wu_rows() -> Vec<Row> {
    let s = wu::state();
    let found = s.found.clone().unwrap_or_default();
    let status = match (&s.busy, &s.found) {
        (Some(b), _) => b.clone(),
        (_, None) => t!("Ещё не проверялось", "Not checked yet", ja: "まだ確認していません", pt: "Ainda não verificado", zh: "尚未检查", es: "Aún sin comprobar", de: "Noch nicht geprüft", fr: "Pas encore vérifié", tr: "Henüz kontrol edilmedi", tw: "尚未檢查").into(),
        (_, Some(_)) if wu::available(&found) == 0 => t!("Всё установлено", "Up to date", ja: "最新の状態です", pt: "Atualizado", zh: "已是最新", es: "Al día", de: "Auf dem neuesten Stand", fr: "À jour", tr: "Güncel", tw: "已是最新狀態").into(),
        (_, Some(_)) => tf!("Доступно обновлений: {}", "Updates available: {}", ja: "利用可能な更新プログラム: {}", pt: "Atualizações disponíveis: {}", zh: "可用更新：{}", es: "Actualizaciones disponibles: {}", de: "Verfügbare Updates: {}", fr: "Mises à jour disponibles\u{00a0}: {}", tr: "Mevcut güncellemeler: {}", tw: "有可用更新：{}", wu::available(&found)),
    };
    let mut rows = vec![Row::Header(t!("Центр обновления Windows", "Windows Update", ja: "Windows Update", pt: "Windows Update", zh: "Windows 更新").into()), Row::Info(t!("Состояние", "Status", ja: "状態", pt: "Status", zh: "状态", es: "Estado", fr: "État", tr: "Durum", tw: "狀態").into(), status)];
    if !s.note.is_empty() {
        rows.push(Row::Info(t!("Результат", "Result", ja: "結果", pt: "Resultado", zh: "结果", es: "Resultado", de: "Ergebnis", fr: "Résultat", tr: "Sonuç", tw: "結果").into(), s.note.clone()));
    }
    // pausing is the same switch Windows' own page flips; administrator rights are asked once
    match wu::pause_until() {
        Some(until) => {
            rows.push(Row::Info(
                t!("Пауза обновлений", "Updates paused", ja: "更新の一時停止", pt: "Atualizações pausadas", zh: "更新已暂停", cs: "Aktualizace pozastaveny", es: "Actualizaciones pausadas", de: "Updates pausiert", fr: "Mises à jour en pause", tr: "Güncellemeler duraklatıldı", tw: "更新已暫停", ko: "업데이트 일시 중지됨").into(),
                tf!("до {}", "until {}", ja: "{} まで", pt: "até {}", zh: "至 {}", cs: "do {}", es: "hasta el {}", de: "bis {}", fr: "jusqu’au {}", tr: "{} tarihine kadar", tw: "至 {}", ko: "{}까지", until),
            ));
            if s.busy.is_none() {
                rows.push(Row::Item(t!("Возобновить обновления", "Resume updates", ja: "更新を再開", pt: "Retomar atualizações", zh: "恢复更新", cs: "Obnovit aktualizace", es: "Reanudar actualizaciones", de: "Updates fortsetzen", fr: "Reprendre les mises à jour", tr: "Güncellemeleri sürdür", tw: "繼續更新", ko: "업데이트 재개").into(), t!("нужны права администратора", "needs administrator rights", ja: "管理者権限が必要です", pt: "requer direitos de administrador", zh: "需要管理员权限", cs: "vyžaduje práva správce", es: "necesita permisos de administrador", de: "erfordert Administratorrechte", fr: "droits d’administrateur requis", tr: "yönetici izni gerekiyor", tw: "需要系統管理員權限", ko: "관리자 권한 필요").into(), Cmd::PauseUpdates(0)));
            }
        }
        None => {
            if s.busy.is_none() {
                rows.push(Row::Item(t!("Пауза на неделю", "Pause for a week", ja: "1 週間一時停止", pt: "Pausar por uma semana", zh: "暂停一周", cs: "Pozastavit na týden", es: "Pausar una semana", de: "Eine Woche pausieren", fr: "Pause d’une semaine", tr: "Bir hafta duraklat", tw: "暫停一週", ko: "1주일 일시 중지").into(), t!("нужны права администратора", "needs administrator rights", ja: "管理者権限が必要です", pt: "requer direitos de administrador", zh: "需要管理员权限", cs: "vyžaduje práva správce", es: "necesita permisos de administrador", de: "erfordert Administratorrechte", fr: "droits d’administrateur requis", tr: "yönetici izni gerekiyor", tw: "需要系統管理員權限", ko: "관리자 권한 필요").into(), Cmd::PauseUpdates(7)));
            }
        }
    }
    for f in found.iter().filter(|f| !f.optional).take(30) {
        rows.push(Row::Info(t!("Обновление", "Update", ja: "更新", pt: "Atualizar", zh: "更新", es: "Actualizar", fr: "Mettre à jour", tr: "Güncelle", tw: "更新").into(), f.title.clone()));
    }
    let idle = s.busy.is_none();
    if idle {
        rows.push(Row::Item(t!("Проверить наличие обновлений", "Check for updates", ja: "更新プログラムのチェック", pt: "Verificar atualizações", zh: "检查更新", es: "Buscar actualizaciones", de: "Nach Updates suchen", fr: "Rechercher des mises à jour", tr: "Güncellemeleri denetle", tw: "檢查更新").into(), String::new(), Cmd::Check));
        if wu::available(&found) > 0 {
            rows.push(Row::Item(t!("Скачать и установить", "Download and install", ja: "ダウンロードしてインストール", pt: "Baixar e instalar", zh: "下载并安装", es: "Descargar e instalar", de: "Herunterladen und installieren", fr: "Télécharger et installer", tr: "İndir ve yükle", tw: "下載並安裝").into(), t!("нужны права администратора", "needs administrator rights", ja: "管理者権限が必要です", pt: "requer direitos de administrador", zh: "需要管理员权限", es: "necesita permisos de administrador", de: "erfordert Administratorrechte", fr: "droits d’administrateur requis", tr: "yönetici izni gerekiyor", tw: "需要系統管理員權限").into(), Cmd::Install));
        }
    }
    // the optional ones, as the Settings app's "Optional updates": nothing is picked until the user picks it
    let group = |driver: bool| found.iter().filter(move |f| f.optional && f.driver == driver);
    for (driver, name) in [(true, t!("Обновления драйверов", "Driver updates", ja: "ドライバー更新プログラム", pt: "Atualizações de driver", zh: "驱动程序更新")), (false, t!("Другие обновления", "Other updates", ja: "その他の更新プログラム", pt: "Outras atualizações", zh: "其他更新"))] {
        let n = group(driver).count();
        if n > 0 {
            rows.push(Row::Header(format!("{name} ({n})")));
    rows.extend(group(driver).take(30).map(|f| Row::Optional(f.id.clone(), f.title.clone(), s.picked.contains(&f.id))));
        }
    }
    if idle && found.iter().any(|f| f.optional) {
        let picked = s.picked.len();
        let label = t!("Установить выбранные", "Install selected", ja: "選択した項目をインストール", pt: "Instalar selecionadas", zh: "安装所选更新");
        rows.push(if picked == 0 {
            Row::Info(label.into(), t!("отметьте нужные обновления", "select the updates you want", ja: "インストールする更新プログラムを選択してください", pt: "selecione as atualizações desejadas", zh: "选择要安装的更新").into())
        } else {
            Row::Item(label.into(), tf!("выбрано: {}", "selected: {}", ja: "選択: {}", pt: "selecionadas: {}", zh: "已选择：{}", picked), Cmd::InstallPicked)
        });
    }
    rows
}

pub(super) fn menu_rows() -> Vec<Row> {
    let list = menu::entries();
    let mut rows = vec![
        Row::Header(t!("Пункты программ в меню правой кнопки", "What programs add to the right-click menu", ja: "プログラムが右クリック メニューに追加する項目", pt: "O que os programas adicionam ao menu do botão direito", zh: "程序添加到右键菜单的项目", es: "Lo que los programas añaden al menú contextual", de: "Was Programme zum Rechtsklick-Menü hinzufügen", fr: "Quels programmes ajoutent des éléments au menu contextuel", tr: "Programların sağ tık menüsüne ekledikleri", tw: "程式新增至右鍵選單的項目").into()),
        Row::Info(t!("Когда подействует", "Takes effect", ja: "反映されるタイミング", pt: "Quando vale", zh: "生效时间", es: "Se aplica", de: "Wirksam", fr: "Prise en compte", tr: "Şu zaman uygulanır", tw: "生效時機").into(), t!("после перезапуска проводника или входа", "after the file manager restarts or you sign in again", ja: "ファイル マネージャーの再起動か再サインイン後", pt: "após reiniciar o gerenciador de arquivos ou entrar de novo", zh: "重启文件管理器或重新登录后", es: "cuando se reinicia el administrador de archivos o vuelves a iniciar sesión", de: "nach einem Neustart des Dateimanagers oder erneuter Anmeldung", fr: "après le redémarrage du gestionnaire de fichiers ou une nouvelle ouverture de session", tr: "dosya yöneticisi yeniden başlayınca veya tekrar oturum açınca", tw: "重新啟動檔案管理器或重新登入後").into()),
    ];
    rows.extend(list.into_iter().map(Row::Menu));
    rows
}

pub(super) fn shortcuts_rows() -> Vec<Row> {
    use winrust_common::shortcuts::{self as sc, TOOLS};
    let installed = sc::tool_exe().is_some();
    let custom = sc::ALL.iter().filter(|&&a| sc::get(a) != a.default()).count();
    let status = if custom == 0 {
        t!("По умолчанию", "Defaults", ja: "既定", pt: "Padrão", zh: "默认").into()
    } else {
        tf!("Изменено: {}", "Modified: {}", ja: "変更: {}", pt: "Alterados: {}", zh: "已修改：{}", custom)
    };
    let action_label = if installed {
        t!("Открыть настройку клавиш…", "Open WinRust Shortcuts…", ja: "ショートカット設定を開く…", pt: "Abrir Atalhos da WinRust…", zh: "打开快捷键设置工具…")
    } else {
        t!("Открыть shortcuts.txt в Блокноте…", "Edit shortcuts.txt in Notepad…", ja: "メモ帳で shortcuts.txt を編集…", pt: "Editar shortcuts.txt no Bloco de Notas…", zh: "用记事本编辑 shortcuts.txt…")
    };
    let mut rows = vec![
        Row::Item(action_label.into(), status, Cmd::OpenShortcuts(None)),
        Row::Info(
            t!("Когда подействует", "Takes effect", ja: "反映されるタイミング", pt: "Quando vale", zh: "生效时间").into(),
            t!("сразу в запущенных инструментах, перезапуск не нужен", "immediately in running tools, no restart needed", ja: "実行中のツールに即座に反映（再起動不要）", pt: "imediatamente nas ferramentas abertas, sem reiniciar", zh: "在运行中的工具里立即生效，无需重启").into(),
        ),
    ];
    let tools: Vec<_> = TOOLS.into_iter().filter(|t| t.is_installed()).collect();
    if tools.is_empty() {
        rows.push(Row::Info(t!("Установленные инструменты", "Installed tools", ja: "インストール済みツール", pt: "Ferramentas instaladas", zh: "已安装工具").into(), t!("Не найдены", "None found", ja: "見つかりません", pt: "Nenhuma encontrada", zh: "未找到").into()));
        return rows;
    }
    for tool in tools {
        rows.push(Row::Header(tool.name().into()));
        for &act in &sc::ALL {
            if act.tool() == tool {
                rows.push(Row::Item(act.label().into(), sc::get(act).display(), Cmd::OpenShortcuts(Some(tool.id()))));
            }
        }
    }
    rows
}

/// Startup apps: every Run/Startup-folder entry with its StartupApproved switch, then the honest
/// note that scheduled tasks and services start programs too and no Settings page switches those.
pub(super) fn startup_rows() -> Vec<Row> {
    let mut rows = vec![Row::Header(t!("При входе в систему", "At sign-in").into())];
    let list = startup::entries();
    if list.is_empty() {
        rows.push(Row::Info(t!("Программ автозапуска нет", "No startup programs").into(), String::new()));
    }
    rows.extend(list.into_iter().map(Row::Startup));
    rows.push(Row::Header(t!("Вне этого списка", "Outside this list").into()));
    rows.push(Row::Info(
        t!("Задачи планировщика и службы", "Scheduled tasks and services").into(),
        t!("запускаются сами, здесь не выключаются", "start on their own, not switched here").into(),
    ));
    rows
}

/// The rows of the pages that change by themselves; the others are built once.
pub(super) fn dynamic(page: usize, apps: &mut Option<Vec<ext::App>>) -> Option<Vec<Row>> {
    match page {
        0 => Some(display_rows()),
        1 => Some(sound_rows()),
        2 => Some(power_rows()),
        NET_PAGE => Some(network_rows()),
        BT_PAGE => Some(bt_rows()),
        APPS_PAGE => match apps {
            // the list itself is read in the background (input::load_apps_async); until it
            // lands the page says so instead of freezing on the registry enumeration
            Some(list) => Some(APP.with_borrow(|a| apps_rows(list, &a.app_query, BY_DATE.load(std::sync::atomic::Ordering::Relaxed)))),
            None => Some(vec![
                Row::Header(t!("Установленные программы", "Installed programs", ja: "インストール済みのプログラム", pt: "Programas instalados", zh: "已安装程序", es: "Programas instalados", de: "Installierte Programme", fr: "Programmes installés", tr: "Kurulu programlar", tw: "已安裝程式").into()),
                Row::Info(t!("Загрузка списка…", "Loading the list…", ja: "一覧を読み込んでいます…", pt: "Carregando a lista…", zh: "正在加载列表…", es: "Cargando la lista…", de: "Liste wird geladen …", fr: "Chargement de la liste…", tr: "Liste yükleniyor…", tw: "正在載入清單…").into(), String::new()),
            ]),
        },
        WU_PAGE => Some(wu_rows()),
        MENU_PAGE => Some(menu_rows()),
        SECURITY_PAGE => Some(security::rows()),
        SHORTCUTS_PAGE => Some(shortcuts_rows()),
        STARTUP_PAGE => Some(startup_rows()),
        // 7/19/20/21 (Taskbar & dock, Theme, Wallpaper, Widgets) are read in
        // the background in stages, see input::load_pers_async
        11 => Some(about_rows()),
        NOTIF_PAGE => Some(extra::notifications_rows()),
        ACCOUNTS_PAGE => Some(extra::accounts_rows()),
        TIME_PAGE => Some(extra::time_rows()),
        ACCESS_PAGE => Some(extra::access_rows()),
        GAMING_PAGE => Some(extra::gaming_rows()),
        CLIP_PAGE => Some(extra::clipboard_rows()),
        _ => None,
    }
}

/// The processor model from the registry ("" when Windows does not say).
pub(super) fn cpu_name() -> String {
    sys::string(HKEY_LOCAL_MACHINE, r"HARDWARE\DESCRIPTION\System\CentralProcessor\0", "ProcessorNameString").map(|s| s.trim().to_string()).unwrap_or_default()
}

/// RelationProcessorCore records among the relationships of a GetLogicalProcessorInformationEx buffer.
pub(super) fn core_records(rels: &[i32]) -> u32 {
    rels.iter().filter(|&&r| r == RelationProcessorCore).count() as u32
}

/// Physical cores, counted from the RelationProcessorCore records (0 when the call fails).
pub(super) fn cpu_cores() -> u32 {
    let mut len = 0u32;
    unsafe { GetLogicalProcessorInformationEx(RelationProcessorCore, std::ptr::null_mut(), &mut len) };
    if len == 0 {
        return 0;
    }
    let mut buf = vec![0u8; len as usize];
    if unsafe { GetLogicalProcessorInformationEx(RelationProcessorCore, buf.as_mut_ptr().cast(), &mut len) } == 0 {
        return 0;
    }
    // records are as long as their Size says, shorter than the struct (a core's is 48 bytes, the struct 80): read only the
    // Relationship and Size at the head of each, or the last core is lost
    let (mut rels, mut off) = (vec![], 0usize);
    let field = |o: usize| u32::from_le_bytes(buf[o..o + 4].try_into().unwrap());
    while off + 8 <= len as usize {
        let size = field(off + 4) as usize;
        if size < 8 || off + size > len as usize {
            break;
        }
        rels.push(field(off) as i32);
        off += size;
    }
    core_records(&rels)
}

/// Logical processors on the machine, across all processor groups (0 when the call fails).
pub(super) fn logical_processors() -> u32 {
    use windows_sys::Win32::System::Threading::{ALL_PROCESSOR_GROUPS, GetActiveProcessorCount};
    unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) }
}

/// "Intel Core i7 (ядер: 8, логических процессоров: 16)"; a count the system did not give is left out.
pub(super) fn cpu_text(name: &str, cores: u32, logical: u32) -> String {
    let name = if name.trim().is_empty() { "?" } else { name };
    match (cores, logical) {
        (0, 0) => name.to_string(),
        (c, 0) => tf!("{} (ядер: {})", "{} (cores: {})", ja: "{} (コア: {})", pt: "{} (núcleos: {})", zh: "{}（核心：{}）", es: "{} (núcleos: {})", de: "{} (Kerne: {})", fr: "{} (cœurs : {})", tr: "{} (çekirdek: {})", tw: "{}（核心：{}）", name, c),
        (0, l) => tf!("{} (логических процессоров: {})", "{} (logical processors: {})", ja: "{} (論理プロセッサ: {})", pt: "{} (processadores lógicos: {})", zh: "{}（逻辑处理器：{}）", es: "{} (procesadores lógicos: {})", de: "{} (logische Prozessoren: {})", fr: "{} (processeurs logiques : {})", tr: "{} (mantıksal işlemci: {})", tw: "{}（邏輯處理器：{}）", name, l),
        (c, l) => tf!("{} (ядер: {}, логических процессоров: {})", "{} (cores: {}, logical processors: {})", ja: "{} (コア: {}、論理プロセッサ: {})", pt: "{} (núcleos: {}, processadores lógicos: {})", zh: "{}（核心：{}，逻辑处理器：{}）", es: "{} (núcleos: {}, procesadores lógicos: {})", de: "{} (Kerne: {}, logische Prozessoren: {})", fr: "{} (cœurs : {}, processeurs logiques : {})", tr: "{} (çekirdek: {}, mantıksal işlemci: {})", tw: "{}（核心：{}，邏輯處理器：{}）", name, c, l),
    }
}

/// "Диск C:", the name of a drive's row (System and About).
fn drive_name(l: char) -> String {
    tf!("Диск {}:", "Drive {}:", ja: "ドライブ {}:", pt: "Unidade {}:", zh: "驱动器 {}:", es: "Unidad {}:", de: "Laufwerk {}:", fr: "Lecteur {}\u{00a0}:", tr: "Sürücü {}:", tw: "磁碟機 {}:", l)
}

/// "300.0 GB из 500.0 GB занято" for one fixed drive.
pub(super) fn drive_used(free: u64, total: u64) -> String {
    tf!("{} из {} занято", "{} of {} used", ja: "{} 中 {} を使用", pt: "{} de {} usado", zh: "已用 {} / 共 {}", es: "{} de {} en uso", de: "{} von {} belegt", fr: "{} sur {} utilisés", tr: "{} dolu / {} toplam", tw: "已用 {} / 共 {}", power::size(total.saturating_sub(free)), power::size(total))
}

/// The Storage section of About: one row per fixed drive with how much of it is used.
pub(super) fn about_storage_rows() -> Vec<Row> {
    let drives = power::drives();
    if drives.is_empty() {
        return vec![];
    }
    let mut rows = vec![Row::Header(t!("Хранилище", "Storage", ja: "ストレージ", pt: "Armazenamento", zh: "存储", es: "Almacenamiento", de: "Speicher", fr: "Stockage", tr: "Depolama", tw: "儲存空間").into())];
    rows.extend(drives.into_iter().map(|(l, free, total)| Row::Info(drive_name(l), drive_used(free, total))));
    rows
}

/// One stage of the four look pages (Taskbar & dock, Theme, Wallpaper,
/// Widgets), read in the background: stage 1 is everything but the live
/// wallpapers (their folders take the time), stage 2 is the whole set.
/// `base` is where the live section starts in `wallpaper`, so stage 1 can
/// land over the old page without dropping the live rows already on screen.
pub(super) struct PersStage {
    pub generation: u32,
    pub stage: u8,
    pub base: usize,
    pub taskbar: Vec<Row>,
    pub theme: Vec<Row>,
    pub wallpaper: Vec<Row>,
    pub widgets: Vec<Row>,
    pub shown: (Option<std::path::PathBuf>, Option<std::time::SystemTime>),
    /// The playing videos, lower-case paths; stage 1 does not know them yet.
    pub chosen: Option<std::collections::HashSet<String>>,
    /// Paint's look snapshot, read with stage 1 in the background.
    pub look: Option<look::Snapshot>,
}

fn loading_live_row() -> Row {
    Row::Info(t!("Загружаем живые обои…", "Loading live wallpapers…", ja: "ライブ壁紙を読み込んでいます…", pt: "Carregando planos de fundo animados…", zh: "正在加载动态壁纸…", cs: "Načítáme živé tapety…", es: "Cargando fondos animados…", de: "Live-Hintergründe werden geladen …", fr: "Chargement des fonds animés…", tr: "Canlı duvar kâğıtları yükleniyor…", tw: "正在載入動態桌布…", ko: "라이브 배경 화면을 불러오는 중…").into(), String::new())
}

/// A look page before anything is read: its shape only, nothing from disk, so
/// opening it never waits on a folder. The stages replace it.
pub(super) fn personalization_skeleton(page: usize) -> Vec<Row> {
    let head = |s: &str| Row::Header(s.into());
    match page {
        THEME_PAGE => {
            let mut rows = vec![head(t!("Шаблон стиля", "Template Style", ja: "スタイル テンプレート", pt: "Modelo de estilo", zh: "样式模板", cs: "Šablona stylu", es: "Plantilla de estilo", de: "Stilvorlage", fr: "Modèle de style", tr: "Stil şablonu", tw: "樣式範本", ko: "스타일 템플릿"))];
            rows.extend((0..4).map(Row::Templates));
            rows.push(head(t!("Свои цвета", "Your colors", ja: "カスタム カラー", pt: "Suas cores", zh: "自定义颜色", cs: "Vlastní barvy", es: "Tus colores", de: "Eigene Farben", fr: "Vos couleurs", tr: "Renkleriniz", tw: "自訂色彩", ko: "사용자 색상")));
            rows.extend((0..2).map(Row::Swatches));
            rows
        }
        WALLPAPER_PAGE => {
            let mut rows = vec![head(t!("Фон рабочего стола", "Desktop background", ja: "デスクトップの背景", pt: "Plano de fundo", zh: "桌面背景", cs: "Pozadí plochy", es: "Fondo de escritorio", de: "Desktophintergrund", fr: "Arrière-plan du bureau", tr: "Masaüstü arka planı", tw: "桌面背景", ko: "바탕 화면 배경"))];
            rows.extend((0..4).map(Row::Preview));
            rows.push(loading_live_row());
            rows
        }
        WIDGETS_PAGE => vec![head(t!("Виджеты", "Widgets", ja: "ウィジェット", pt: "Widgets", zh: "小组件", cs: "Widgety", es: "Widgets", de: "Widgets", fr: "Widgets", tr: "Widget'lar", tw: "小工具", ko: "위젯"))],
        _ => vec![head("Dock"), Row::DockPreview(0), Row::DockPreview(1)],
    }
}

/// The preview picture of the Wallpaper page: the playing video's still, else
/// the desktop picture. Read with the page, in the background, never in paint.
fn personalization_shown() -> (Option<std::path::PathBuf>, Option<std::time::SystemTime>) {
    let playing = winrust_common::live_wallpaper::Live::load();
    shown_for(&playing)
}

fn shown_for(playing: &winrust_common::live_wallpaper::Live) -> (Option<std::path::PathBuf>, Option<std::time::SystemTime>) {
    live::shown(playing).unwrap_or_else(winrust_common::wallpaper::stamp)
}

/// The four look pages above the live wallpapers. Theme is the one place for
/// the theme gallery, the style, your colours, appearance and the taskbar
/// material; Wallpaper holds the picture, slideshow and (in stage 2) the
/// live wallpapers; Widgets holds every widget and Dynamic Island; the
/// Taskbar & dock page holds the bar itself and the macOS surfaces. The
/// interface language lives on Time & language, not here.
fn look_pages() -> (Vec<Row>, Vec<Row>, Vec<Row>, Vec<Row>) {
    let head = |s: &str| Row::Header(s.into());
    crashnote::note("personalization", "reading-themes");
    let mut theme = personal::template_rows();
    theme.push(head(t!("Свои цвета", "Your colors", ja: "カスタム カラー", pt: "Suas cores", zh: "自定义颜色", cs: "Vlastní barvy", es: "Tus colores", de: "Eigene Farben", fr: "Vos couleurs", tr: "Renkleriniz", tw: "自訂色彩", ko: "사용자 색상")));
    theme.extend((0..2).map(Row::Swatches));
    theme.push(Row::Item(t!("Вернуть цвета темы", "Back to the theme's colors", ja: "テーマの色に戻す", pt: "Voltar às cores do tema", zh: "恢复主题颜色", cs: "Vrátit barvy motivu", es: "Volver a los colores del tema", de: "Zurück zu den Farben des Designs", fr: "Rétablir les couleurs du thème", tr: "Temanın renklerine dön", tw: "還原為佈景主題色彩", ko: "테마 색상으로 되돌리기").into(), String::new(), Cmd::ResetColors));
    theme.extend([
        head(t!("Оформление", "Appearance", ja: "外観", pt: "Aparência", zh: "外观", cs: "Vzhled", es: "Apariencia", de: "Darstellung", fr: "Apparence", tr: "Görünüm", tw: "外觀", ko: "모양")),
        toggle_row(t!("Тёмная тема для приложений", "Dark theme for apps", ja: "アプリのダーク テーマ", pt: "Tema escuro para apps", zh: "应用深色主题", cs: "Tmavý motiv pro aplikace", es: "Tema oscuro para las aplicaciones", de: "Dunkles Design für Apps", fr: "Thème sombre pour les applications", tr: "Uygulamalar için koyu tema", tw: "應用程式深色主題", ko: "앱에 어두운 테마 사용"), PERSONALIZE, "AppsUseLightTheme", 0, 1),
        toggle_row(t!("Тёмная тема для системы", "Dark theme for the system", ja: "システムのダーク テーマ", pt: "Tema escuro para o sistema", zh: "系统深色主题", cs: "Tmavý motiv pro systém", es: "Tema oscuro para el sistema", de: "Dunkles Design für das System", fr: "Thème sombre pour le système", tr: "Sistem için koyu tema", tw: "系統深色主題", ko: "시스템에 어두운 테마 사용"), PERSONALIZE, "SystemUsesLightTheme", 0, 1),
        toggle_row(t!("Эффекты прозрачности", "Transparency effects", ja: "透明効果", pt: "Efeitos de transparência", zh: "透明效果", cs: "Efekty průhlednosti", es: "Efectos de transparencia", de: "Transparenzeffekte", fr: "Effets de transparence", tr: "Saydamlık efektleri", tw: "透明效果", ko: "투명 효과"), PERSONALIZE, "EnableTransparency", 1, 1),
        toggle_row(t!("Акцентный цвет на заголовках окон", "Accent color on title bars", ja: "タイトル バーにアクセント カラーを表示", pt: "Cor de destaque nas barras de título", zh: "标题栏上的强调色", cs: "Barva zvýraznění v záhlavích oken", es: "Color de énfasis en las barras de título", de: "Akzentfarbe auf Titelleisten", fr: "Couleur d’accentuation des barres de titre", tr: "Başlık çubuklarında vurgu rengi", tw: "標題列上的輔色", ko: "제목 표시줄에 강조 색상 표시"), r"Software\Microsoft\Windows\DWM", "ColorPrevalence", 1, 0),
    ]);
    crashnote::note("personalization", "reading-personal");
    let (personal_taskbar, widgets, material) = personal::pages();
    theme.extend(material);
    theme.extend(look::advanced_rows());
    crashnote::note("personalization", "reading-wallpaper");
    let mut wallpaper = vec![head(t!("Фон рабочего стола", "Desktop background", ja: "デスクトップの背景", pt: "Plano de fundo", zh: "桌面背景", cs: "Pozadí plochy", es: "Fondo de escritorio", de: "Desktophintergrund", fr: "Arrière-plan du bureau", tr: "Masaüstü arka planı", tw: "桌面背景", ko: "바탕 화면 배경"))];
    wallpaper.extend((0..4).map(Row::Preview));
    wallpaper.push(Row::Item(t!("Выбрать картинку…", "Choose a picture…", ja: "画像を選択…", pt: "Escolher imagem…", zh: "选择图片…", cs: "Vybrat obrázek…", es: "Elegir una imagen…", de: "Bild auswählen …", fr: "Choisir une image…", tr: "Bir resim seç…", tw: "選擇圖片…", ko: "사진 선택…").into(), String::new(), Cmd::Wallpaper));
    wallpaper.extend(gallery::rows());
    wallpaper.extend(look::wallpaper_rows());
    let taskbar = personal_taskbar;
    (taskbar, theme, wallpaper, widgets)
}

/// Stage 1: the four pages but the live wallpapers, with a loading row where
/// they will land on the Wallpaper page.
pub(super) fn personalization_stage1(generation: u32) -> PersStage {
    let (taskbar, theme, mut wallpaper, widgets) = look_pages();
    let base = wallpaper.len();
    wallpaper.push(loading_live_row());
    crashnote::note("personalization", "reading-snapshot");
    let shown = personalization_shown();
    let look = look::build_snapshot();
    PersStage { generation, stage: 1, base, taskbar, theme, wallpaper, widgets, shown, chosen: None, look: Some(look) }
}

/// Stage 2: the four pages, live wallpapers and all. Enumerating their
/// folders (the user's own and the Steam Workshop subscriptions) is the slow
/// part this staging keeps off the window.
pub(super) fn personalization_stage2(generation: u32) -> PersStage {
    let (taskbar, theme, mut wallpaper, widgets) = look_pages();
    let base = wallpaper.len();
    wallpaper.extend(live::rows());
    let playing = winrust_common::live_wallpaper::Live::load();
    // the display key is read once, not enumerated again per video row
    let screen = live::screen_key();
    let chosen = wallpaper
        .iter()
        .filter_map(|r| match r {
            Row::Item(_, _, Cmd::Video(v)) if live::chosen_on(&playing, &v.path, screen.as_deref()) => Some(v.path.to_lowercase()),
            _ => None,
        })
        .collect();
    PersStage { generation, stage: 2, base, taskbar, theme, wallpaper, widgets, shown: shown_for(&playing), chosen: Some(chosen), look: None }
}

fn about_rows() -> Vec<Row> {
    let reg = |n| sys::string(HKEY_LOCAL_MACHINE, NT, n).unwrap_or_default();
    let build: u32 = reg("CurrentBuild").parse().unwrap_or(0);
    let mut mem: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    mem.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    let ram = if unsafe { GlobalMemoryStatusEx(&mut mem) } != 0 { gb(mem.ullTotalPhys) } else { "?".into() };
    let cpu = cpu_text(&cpu_name(), cpu_cores(), logical_processors());
    let head = |s: &str| Row::Header(s.into());
    let mut rows = vec![
        head(t!("Устройство", "Device", ja: "デバイス", pt: "Dispositivo", zh: "设备", es: "Dispositivo", de: "Gerät", fr: "Appareil", tr: "Aygıt", tw: "裝置")),
        Row::Info(t!("Имя компьютера", "Computer name", ja: "コンピューター名", pt: "Nome do computador", zh: "计算机名", es: "Nombre del equipo", de: "Computername", fr: "Nom de l’ordinateur", tr: "Bilgisayar adı", tw: "電腦名稱").into(), std::env::var("COMPUTERNAME").unwrap_or_default()),
        Row::Info(t!("Процессор", "Processor", ja: "プロセッサ", pt: "Processador", zh: "处理器", es: "Procesador", de: "Prozessor", fr: "Processeur", tr: "İşlemci", tw: "處理器").into(), cpu),
        Row::Info(t!("Оперативная память", "Memory", ja: "メモリ", pt: "Memória", zh: "内存", es: "Memoria", de: "Arbeitsspeicher", fr: "Mémoire", tr: "Bellek", tw: "記憶體").into(), ram),
    ];
    rows.extend(about_storage_rows());
    rows.extend([
        head("Windows"),
        Row::Info(t!("Выпуск", "Edition", ja: "エディション", pt: "Edição", zh: "发行版", es: "Edición", fr: "Édition", tr: "Sürüm", tw: "發行版本").into(), os_name(&reg("ProductName"), build)),
        Row::Info(t!("Версия", "Version", ja: "バージョン", pt: "Versão", zh: "版本", es: "Versión", tr: "Versiyon", tw: "版本").into(), reg("DisplayVersion")),
        Row::Info(t!("Сборка", "Build", ja: "ビルド", pt: "Compilação", zh: "内部版本", es: "Compilación", fr: "Numéro de build", tr: "Derleme", tw: "組建").into(), reg("CurrentBuild")),
    ]);
    rows.extend(extra::activation_rows());
    rows.extend([
        head("WinRust"),
        Row::Info(t!("Версия", "Version", ja: "バージョン", pt: "Versão", zh: "版本", es: "Versión", tr: "Versiyon", tw: "版本").into(), winrust_version()),
        Row::Switch(t!("Автообновление", "Auto-update", ja: "自動更新", pt: "Atualização automática", zh: "自动更新").into(), winrust_autoupdate_on(), Op::WinRustAutoUpdate),
        Row::Item(t!("Проверить обновления WinRust", "Check for WinRust updates", ja: "WinRust の更新を確認", pt: "Procurar atualizações do WinRust", zh: "检查 WinRust 更新", es: "Buscar actualizaciones de WinRust", de: "Nach WinRust-Updates suchen", fr: "Rechercher des mises à jour de WinRust", tr: "WinRust güncellemelerini denetle", tw: "檢查 WinRust 更新", ko: "WinRust 업데이트 확인").into(), t!("нужны права администратора", "needs administrator rights", ja: "管理者権限が必要です", pt: "requer direitos de administrador", zh: "需要管理员权限", es: "necesita permisos de administrador", de: "erfordert Administratorrechte", fr: "droits d’administrateur requis", tr: "yönetici izni gerekiyor", tw: "需要系統管理員權限").into(), Cmd::WinRustUpdate),
        head(t!("Благодарности", "Credits", ja: "クレジット", pt: "Créditos", zh: "致谢", cs: "Poděkování", es: "Créditos", de: "Danksagungen", fr: "Remerciements", tr: "Teşekkürler", tw: "致謝", ko: "크레딧", id: "Kredit")),
        Row::Info("Tepi (odlaver)".into(), t!("образец поведения, MIT; код и ресурсы не копировались", "behaviour reference, MIT; no code or assets copied", ja: "挙動の参考、MIT。コードや素材は未使用", pt: "referência de comportamento, MIT; sem código ou recursos copiados", zh: "行为参考，MIT；未复制代码或素材", cs: "vzor chování, MIT; žádný kód ani prostředky nekopírovány", es: "referencia de comportamiento, MIT; sin código ni recursos copiados", de: "Verhaltensvorbild, MIT; kein Code und keine Assets kopiert", fr: "référence de comportement, MIT ; aucun code ni ressource copié", tr: "davranış referansı, MIT; kod veya varlık kopyalanmadı", tw: "行為參考，MIT；未複製程式碼或素材", ko: "동작 참고, MIT; 코드나 자산 복사 없음", id: "referensi perilaku, MIT; tanpa menyalin kode atau aset").into()),
        Row::Info("GeoNames".into(), t!("данные городов, CC BY 4.0 (geonames.org)", "city data, CC BY 4.0 (geonames.org)", ja: "都市データ、CC BY 4.0 (geonames.org)", pt: "dados de cidades, CC BY 4.0 (geonames.org)", zh: "城市数据，CC BY 4.0 (geonames.org)", cs: "data měst, CC BY 4.0 (geonames.org)", es: "datos de ciudades, CC BY 4.0 (geonames.org)", de: "Städtedaten, CC BY 4.0 (geonames.org)", fr: "données des villes, CC BY 4.0 (geonames.org)", tr: "şehir verileri, CC BY 4.0 (geonames.org)", tw: "城市資料，CC BY 4.0 (geonames.org)", ko: "도시 데이터, CC BY 4.0 (geonames.org)", id: "data kota, CC BY 4.0 (geonames.org)").into()),
    ]);
    rows
}

/// The pages with their titles only: building every page's rows at startup (adapters, Wi-Fi,
/// Bluetooth, Defender, startup entries, the live-video folder...) was the slow open; `dynamic`
/// builds the one page that is opened.
pub(super) fn pages() -> Vec<Page> {
    [
        t!("Экран", "Display", ja: "ディスプレイ", pt: "Tela", zh: "显示器", es: "Pantalla", de: "Bildschirm", fr: "Écran", tr: "Ekran", tw: "顯示器", ko: "디스플레이"),
        t!("Звук", "Sound", ja: "サウンド", pt: "Som", zh: "声音", es: "Sonido", fr: "Son", tr: "Ses", tw: "音效", ko: "소리"),
        t!("Питание и диски", "Power & storage", ja: "電源とストレージ", pt: "Energia e armazenamento", zh: "电源和存储", es: "Energía y almacenamiento", de: "Energie und Speicher", fr: "Alimentation et stockage", tr: "Güç ve depolama", tw: "電源與儲存空間", ko: "전원 및 저장소"),
        t!("Сеть", "Network", ja: "ネットワーク", pt: "Rede", zh: "网络", es: "Red", de: "Netzwerk", fr: "Réseau", tr: "Ağ", tw: "網路", ko: "네트워크"),
        "Bluetooth",
        t!("Приложения", "Apps", ja: "アプリ", pt: "Apps", zh: "应用", es: "Aplicaciones", fr: "Applications", tr: "Uygulamalar", tw: "應用程式", ko: "앱"),
        t!("Центр обновления", "Windows Update", ja: "Windows Update", pt: "Windows Update", zh: "Windows 更新", ko: "Windows 업데이트"),
        t!("Панель задач и док", "Taskbar & dock", ja: "タスクバーと Dock", pt: "Barra de tarefas e dock", zh: "任务栏和 Dock", es: "Barra de tareas y dock", de: "Taskleiste und Dock", fr: "Barre des tâches et dock", tr: "Görev çubuğu ve dock", tw: "工作列與 Dock", ko: "작업 표시줄 및 Dock"),
        t!("Меню правой кнопки", "Right-click menu", ja: "右クリック メニュー", pt: "Menu do botão direito", zh: "右键菜单", es: "Menú contextual", de: "Kontextmenü", fr: "Menu contextuel", tr: "Sağ tık menüsü", tw: "右鍵選單", ko: "마우스 오른쪽 버튼 메뉴"),
        t!("Безопасность", "Security", ja: "セキュリティ", pt: "Segurança", zh: "安全", es: "Seguridad", de: "Sicherheit", fr: "Sécurité", tr: "Güvenlik", tw: "安全性", ko: "보안"),
        t!("Горячие клавиши", "Shortcuts", ja: "ショートカット", pt: "Atalhos", zh: "快捷键"),
        t!("О системе", "About", ja: "バージョン情報", pt: "Sobre", zh: "关于", es: "Acerca de", de: "Info", fr: "À propos", tr: "Hakkında", tw: "關於", ko: "정보"),
        t!("Автозагрузка", "Startup apps", ja: "スタートアップ アプリ", pt: "Apps de inicialização", zh: "启动应用", cs: "Aplikace po spuštění", es: "Aplicaciones de inicio", de: "Autostart-Apps", fr: "Applications au démarrage", tr: "Başlangıç uygulamaları", tw: "啟動應用程式", ko: "시작 앱"),
        t!("Уведомления", "Notifications", ja: "通知", pt: "Notificações", zh: "通知", cs: "Oznámení", es: "Notificaciones", de: "Benachrichtigungen", fr: "Notifications", tr: "Bildirimler", tw: "通知", ko: "알림"),
        t!("Учётные записи", "Accounts", ja: "アカウント", pt: "Contas", zh: "帐户", cs: "Účty", es: "Cuentas", de: "Konten", fr: "Comptes", tr: "Hesaplar", tw: "帳戶", ko: "계정"),
        t!("Время и язык", "Time & language", ja: "時刻と言語", pt: "Hora e idioma", zh: "时间和语言", cs: "Čas a jazyk", es: "Hora e idioma", de: "Zeit und Sprache", fr: "Heure et langue", tr: "Saat ve dil", tw: "時間與語言", ko: "시간 및 언어"),
        t!("Специальные возможности", "Accessibility", ja: "アクセシビリティ", pt: "Acessibilidade", zh: "辅助功能", cs: "Usnadnění přístupu", es: "Accesibilidad", de: "Barrierefreiheit", fr: "Accessibilité", tr: "Erişilebilirlik", tw: "協助工具", ko: "접근성"),
        t!("Игры", "Gaming", ja: "ゲーム", pt: "Jogos", zh: "游戏", cs: "Hraní", es: "Juegos", de: "Spiele", fr: "Jeux", tr: "Oyun", tw: "遊戲", ko: "게임"),
        t!("Буфер обмена", "Clipboard", ja: "クリップボード", pt: "Área de transferência", zh: "剪贴板", cs: "Schránka", es: "Portapapeles", de: "Zwischenablage", fr: "Presse-papiers", tr: "Pano", tw: "剪貼簿", ko: "클립보드"),
        t!("Тема", "Theme", ja: "テーマ", pt: "Tema", zh: "主题", cs: "Motiv", es: "Tema", de: "Design", fr: "Thème", tr: "Tema", tw: "佈景主題", ko: "테마"),
        t!("Обои", "Wallpaper", ja: "壁紙", pt: "Plano de fundo", zh: "壁纸", cs: "Tapeta", es: "Fondo de pantalla", de: "Hintergrundbild", fr: "Fond d'écran", tr: "Duvar kâğıdı", tw: "桌布", ko: "배경 화면"),
        t!("Виджеты", "Widgets", ja: "ウィジェット", pt: "Widgets", zh: "小组件", cs: "Widgety", es: "Widgets", de: "Widgets", fr: "Widgets", tr: "Widget'lar", tw: "小工具", ko: "위젯"),
    ]
    .into_iter()
    .map(|title| Page { title: title.into(), rows: vec![] })
    .collect()
}

/// The topbar is installed: only it reads the list of displays without a taskbar.
fn topbar_installed() -> bool {
    std::path::PathBuf::from(std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into())).join(r"topbar\topbar.exe").is_file()
}

pub(super) fn winrust_version() -> String {
    winrust_common::install::installed_version().unwrap_or_else(|| "-".into())
}

pub(super) fn winrust_autoupdate_on() -> Option<bool> {
    winrust_common::install::autoupdate_state()
}

pub(super) fn set_winrust_autoupdate(on: bool) {
    run_winrust(if on { "autoupdate on" } else { "autoupdate off" });
}

/// The installed WinRust.exe with `args`, elevated.
pub(super) fn run_winrust(args: &'static str) {
    let exe = winrust_common::install::self_exe();
    if !exe.is_file() {
        return;
    }
    std::thread::spawn(move || {
        use windows_sys::Win32::{
            System::Threading::{INFINITE, WaitForSingleObject},
            UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW},
        };
        let verb = wide("runas");
        let file = wide(&exe.to_string_lossy());
        let args = wide(args);
        let mut sei: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
        sei.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        sei.fMask = SEE_MASK_NOCLOSEPROCESS;
        sei.lpVerb = verb.as_ptr();
        sei.lpFile = file.as_ptr();
        sei.lpParameters = args.as_ptr();
        sei.nShow = SW_HIDE;
        if unsafe { ShellExecuteExW(&mut sei) } != 0 && !sei.hProcess.is_null() {
            unsafe {
                WaitForSingleObject(sei.hProcess, INFINITE);
                CloseHandle(sei.hProcess);
            }
        }
        ping();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_text_shows_the_counts_that_are_known() {
        assert_eq!(cpu_text("Intel Core i7", 8, 16), "Intel Core i7 (ядер: 8, логических процессоров: 16)");
        assert_eq!(cpu_text("Intel Core i7", 8, 0), "Intel Core i7 (ядер: 8)");
        assert_eq!(cpu_text("Intel Core i7", 0, 16), "Intel Core i7 (логических процессоров: 16)");
        assert_eq!(cpu_text("Intel Core i7", 0, 0), "Intel Core i7");
        assert_eq!(cpu_text("", 0, 0), "?");
    }

    #[test]
    fn core_records_count_only_processor_cores() {
        assert_eq!(core_records(&[RelationProcessorCore, RelationProcessorCore, 2, RelationProcessorCore]), 3);
        assert_eq!(core_records(&[]), 0);
    }

    #[test]
    fn drive_used_reports_the_used_share() {
        assert_eq!(drive_used(200 << 30, 500 << 30), "300.0 GB из 500.0 GB занято");
        assert_eq!(drive_used(600 << 30, 500 << 30), "0.0 GB из 500.0 GB занято");
    }
}
