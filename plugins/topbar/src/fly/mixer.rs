//! topbar flyouts: the volume mixer behind a right click on the speaker —
//! the sound outputs to pick from, then every app with a live session on any
//! of them, its own slider, mute and level meter. Reading runs on a
//! background thread (the ReadSlot in fly.rs); paint only looks the last
//! answer up. A session that dies mid-read is skipped, never unwrapped, and
//! an app that goes away simply leaves the list on the next read.

use super::*;
use windows::Win32::Media::Audio::{
    AudioSessionStateExpired, DEVICE_STATE_ACTIVE, Endpoints::IAudioMeterInformation, IAudioSessionControl2,
    IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator, eRender,
};
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize};
use windows::core::Interface;

pub(super) const MIX_W: i32 = 360;
const MIX_HEAD: i32 = 62; // title row
const MIX_OUT_ROW: i32 = 38;
const MIX_CAP: i32 = 30; // the "Apps" caption
const MIX_APP_ROW: i32 = 62;
const MIX_FOOT: i32 = 46;
const MIX_MAX_APPS: usize = 7; // more than that live in the full mixer (the footer button)
const MIX_MAX_OUTS: usize = 5; // ditto: a long output list must not push the apps off the screen

#[derive(Clone, PartialEq)]
pub(super) struct MixApp {
    pid: u32, // 0: system sounds
    dev: u64, // hash of the output's id: the row keeps its own output path
    name: String,
    device: String,
    vol: Option<f32>,
    muted: bool,
    peak: f32,
}

#[derive(Clone, Default, PartialEq)]
pub(super) struct MixState {
    pub(super) ready: bool, // the first read has landed
    pub(super) outputs: Vec<(String, String, bool)>, // (id, name, is default)
    pub(super) apps: Vec<MixApp>,
}

thread_local! {
    pub(super) static MIX: RefCell<MixState> = const { RefCell::new(MixState { ready: false, outputs: Vec::new(), apps: Vec::new() }) };
    pub(super) static MIX_READ: RefCell<ReadSlot<MixState>> = const { RefCell::new(ReadSlot::new()) };
    /// The app row being dragged: a fresh read must not move its slider back.
    pub(super) static MIX_DRAG: Cell<Option<usize>> = const { Cell::new(None) };
    /// One app's session volumes, kept briefly: a drag sends a move per
    /// pointer step and enumerating every session per step was the drag lag
    /// in Settings. A stale entry fails its call and is dropped.
    static MIX_IFACE: RefCell<Vec<((u32, u64), Vec<ISimpleAudioVolume>, std::time::Instant)>> = const { RefCell::new(Vec::new()) };
}

const MIX_IFACE_TTL: std::time::Duration = std::time::Duration::from_millis(1500);

/// (outputs' first row, apps caption, apps' first row, outputs shown, apps shown, panel height), logical px.
/// The app rows shrink to the room above the bar: a short screen shows fewer, the rest are in the full mixer.
pub(super) fn mix_layout() -> (i32, i32, i32, usize, usize, i32) {
    MIX.with_borrow(|m| {
        let outs_shown = m.outputs.len().min(MIX_MAX_OUTS);
        let outs = if m.ready { outs_shown.max(1) } else { 1 } as i32;
        let cap = MIX_HEAD + outs * MIX_OUT_ROW + 8;
        let apps_y = cap + MIX_CAP;
        let room = unsafe { pop_room() } * 100 / sc(100).max(1);
        let fit = ((room - apps_y - MIX_FOOT - 20) / MIX_APP_ROW).max(1) as usize;
        let shown = m.apps.len().min(MIX_MAX_APPS).min(fit);
        let rows = if m.ready && !m.apps.is_empty() { shown as i32 } else { 1 };
        let more = if m.apps.len() > shown { 20 } else { 0 };
        (MIX_HEAD, cap, apps_y, outs_shown, shown, apps_y + rows * MIX_APP_ROW + more + MIX_FOOT)
    })
}

fn dev_hash(id: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    id.hash(&mut h);
    h.finish()
}

fn render_devices() -> Vec<(u64, String, IMMDevice)> {
    unsafe {
        let Ok(e) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else { return vec![] };
        let Ok(col) = e.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else { return vec![] };
        (0..col.GetCount().unwrap_or(0))
            .filter_map(|i| col.Item(i).ok())
            .filter_map(|d| winrust_common::audio::dev_id(&d).map(|id| (dev_hash(&id), winrust_common::audio::dev_name(&d), d)))
            .collect()
    }
}

fn sessions_on(dev: &IMMDevice) -> Vec<IAudioSessionControl2> {
    unsafe {
        let Some(m) = dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None).ok() else { return vec![] };
        let Ok(list) = m.GetSessionEnumerator() else { return vec![] };
        (0..list.GetCount().unwrap_or(0)).filter_map(|i| list.GetSession(i).ok()).filter_map(|s| s.cast::<IAudioSessionControl2>().ok()).collect()
    }
}

/// "chrome.exe" -> "chrome": the name of a process from its image path.
fn proc_name(pid: u32) -> Option<String> {
    use windows_sys::Win32::{Foundation::CloseHandle, System::Threading::*};
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = [0u16; 520];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut n) != 0;
        CloseHandle(h);
        // on failure n is the size the path would need, which can exceed the buffer
        if !ok || n as usize > buf.len() {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..n as usize]);
        Some(path.rsplit('\\').next().unwrap_or(&path).trim_end_matches(".exe").to_string())
    }
}

/// One read of the outputs and every app session on them. Background thread
/// only; COM is balanced here so the thread can simply end.
pub(super) fn read_mixer() -> MixState {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let state = read_mixer_inner();
    unsafe { CoUninitialize() };
    state
}

fn read_mixer_inner() -> MixState {
    let mut outputs: Vec<(String, String, bool)> = winrust_common::audio::devices(false).into_iter().map(|d| (d.id, d.name, d.default)).collect();
    outputs.sort_by_key(|o| !o.2); // the default first: the shown cap must never hide it
    let mut apps: Vec<MixApp> = vec![];
    for (dev, device, d) in render_devices() {
        for s in sessions_on(&d) {
            // expired (or gone while we were looking): Windows' own mixer hides it too
            if unsafe { s.GetState() }.map(|st| st == AudioSessionStateExpired).unwrap_or(true) {
                continue;
            }
            let pid = unsafe { s.GetProcessId() }.unwrap_or(0);
            let pid = if unsafe { s.IsSystemSoundsSession() }.0 == 0 { 0 } else { pid };
            let vol = s.cast::<ISimpleAudioVolume>().ok().and_then(|v| unsafe { v.GetMasterVolume() }.ok());
            let muted = s.cast::<ISimpleAudioVolume>().ok().and_then(|v| unsafe { v.GetMute() }.ok()).map(|m| m.as_bool()).unwrap_or(false);
            let peak = s.cast::<IAudioMeterInformation>().ok().and_then(|m| unsafe { m.GetPeakValue() }.ok()).unwrap_or(0.0).clamp(0.0, 1.0);
            match apps.iter_mut().find(|a| a.pid == pid && a.dev == dev) {
                Some(a) => {
                    if a.vol.is_none() {
                        a.vol = vol;
                    }
                    a.peak = a.peak.max(peak);
                }
                None => {
                    let name = if pid == 0 {
                        t!("Системные звуки", "System sounds", ja: "システム サウンド", pt: "Sons do sistema", zh: "系统声音", es: "Sonidos del sistema", de: "Systemklänge", fr: "Sons système", tr: "Sistem sesleri", tw: "系統音效", cs: "Systémové zvuky", ko: "시스템 소리").to_string()
                    } else {
                        proc_name(pid).unwrap_or_else(|| t!("Приложение", "App", ja: "アプリ", pt: "App", zh: "应用", cs: "Aplikace", es: "App", de: "App", fr: "App", tr: "Uygulama", tw: "應用程式", ko: "앱").to_string())
                    };
                    apps.push(MixApp { pid, dev, name, device: device.clone(), vol, muted, peak });
                }
            }
        }
    }
    // the default output's apps first, then by name: the row the owner came for is on top
    let default_dev = outputs.iter().find(|o| o.2).map(|o| dev_hash(&o.0));
    apps.sort_by(|a, b| {
        (Some(b.dev) == default_dev).cmp(&(Some(a.dev) == default_dev)).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())).then(a.device.to_lowercase().cmp(&b.device.to_lowercase()))
    });
    MixState { ready: true, outputs, apps }
}

fn app_volumes(pid: u32, dev: u64) -> Vec<ISimpleAudioVolume> {
    if let Some(v) = MIX_IFACE.with_borrow(|c| c.iter().find(|(k, _, at)| *k == (pid, dev) && at.elapsed() < MIX_IFACE_TTL).map(|(_, v, _)| v.clone())) {
        return v;
    }
    let v: Vec<ISimpleAudioVolume> = render_devices()
        .into_iter()
        .filter(|(h, _, _)| *h == dev)
        .flat_map(|(_, _, d)| sessions_on(&d))
        .filter(|s| {
            let sys = unsafe { s.IsSystemSoundsSession() }.0 == 0;
            if pid == 0 { sys } else { !sys && unsafe { s.GetProcessId() }.ok() == Some(pid) }
        })
        .filter_map(|s| s.cast::<ISimpleAudioVolume>().ok())
        .collect();
    MIX_IFACE.with_borrow_mut(|c| {
        c.retain(|(k, _, _)| *k != (pid, dev));
        c.push(((pid, dev), v.clone(), std::time::Instant::now()));
    });
    v
}

/// Applies a slider position to app row `i` at once. false: the app's
/// sessions are gone (it closed, or its output vanished) — the next read
/// drops the row instead of pretending the change landed.
pub(super) fn mix_set_volume(i: usize, frac: f32) -> bool {
    let Some((pid, dev)) = MIX.with_borrow(|m| m.apps.get(i).map(|a| (a.pid, a.dev))) else { return false };
    MIX.with_borrow_mut(|m| {
        if let Some(a) = m.apps.get_mut(i) {
            a.vol = Some(frac.clamp(0.0, 1.0));
            if frac > 0.0 {
                a.muted = false;
            }
        }
    });
    let vols = app_volumes(pid, dev);
    let mut ok = false;
    for v in &vols {
        ok |= unsafe { v.SetMasterVolume(frac.clamp(0.0, 1.0), null()) }.is_ok();
        if frac > 0.0 {
            let _ = unsafe { v.SetMute(false, null()) };
        }
    }
    if !ok {
        MIX_IFACE.with_borrow_mut(|c| c.retain(|(k, _, _)| *k != (pid, dev)));
    }
    ok
}

pub(super) fn mix_toggle_mute(i: usize) -> bool {
    let Some((pid, dev, muted)) = MIX.with_borrow(|m| m.apps.get(i).map(|a| (a.pid, a.dev, a.muted))) else { return false };
    MIX.with_borrow_mut(|m| {
        if let Some(a) = m.apps.get_mut(i) {
            a.muted = !muted;
        }
    });
    let vols = app_volumes(pid, dev);
    let mut ok = false;
    for v in &vols {
        ok |= unsafe { v.SetMute(!muted, null()) }.is_ok();
    }
    if !ok {
        MIX_IFACE.with_borrow_mut(|c| c.retain(|(k, _, _)| *k != (pid, dev)));
    }
    ok
}

/// A fresh read landed: keep the dragged row's own slider where the pointer
/// put it, take everything else (peaks, mutes, apps that came or went).
pub(super) fn mix_apply(mut fresh: MixState) {
    if let Some(i) = MIX_DRAG.get() {
        let held = MIX.with_borrow(|m| m.apps.get(i).map(|a| (a.pid, a.dev, a.vol, a.muted)));
        if let Some((pid, dev, vol, muted)) = held {
            if let Some(a) = fresh.apps.iter_mut().find(|a| a.pid == pid && a.dev == dev) {
                a.vol = vol;
                a.muted = muted;
            }
        }
    }
    MIX.set(fresh);
}

pub(super) fn mix_rects(w: i32) -> Vec<(RECT, Act)> {
    let (outs_y, _cap, apps_y, outs_shown, shown, h) = mix_layout();
    let mut v = vec![];
    for i in 0..outs_shown {
        let y = outs_y + MIX_OUT_ROW * i as i32;
        v.push((r(12, y, w - 12, y + MIX_OUT_ROW - 2), Act::MixOut(i)));
    }
    for i in 0..shown {
        let y = apps_y + MIX_APP_ROW * i as i32;
        v.push((r(12, y + 16, 52, y + 56), Act::MixMute(i)));
        v.push((r(56, y + 22, w - 16, y + 54), Act::MixSlide(i)));
    }
    v.push((r(12, h - MIX_FOOT + 4, w - 12, h - 8), Act::MixFull));
    v
}

pub(super) unsafe fn paint_mixer(dc: HDC, w: i32, f_txt: HFONT, f_small: HFONT, f_glyph: HFONT, f_title: HFONT, f_semi: HFONT) {
    let card = card();
    let over = OVER.get();
    let hot = |a: Act| over == Some(a);
    let g = |a: Act, rc: RECT, from: u32, to: u32, rad: i32| glow(dc, rc.top * 4096 + rc.left + 1_000_000, hot(a), rc, from, to, rad);
    let (outs_y, cap_y, apps_y, outs_shown, shown, h) = mix_layout();
    // header: the speaker badge and the title, like the output list this replaces
    let badge = r(16, 14, 52, 50);
    fill(dc, badge, mix(pal().accent, card, 0.82), sc(36));
    SelectObject(dc, f_glyph);
    text(dc, "\u{E767}", badge, pal().accent, DT_CENTER);
    SelectObject(dc, f_title);
    text(dc, output_title(), r(64, 14, w - 16, 50), pal().text, DT_LEFT);
    MIX.with_borrow(|m| {
        if !m.ready {
            SelectObject(dc, f_txt);
            text(dc, t!("Ищу устройства и приложения…", "Looking for devices and apps…", ja: "デバイスとアプリを探しています…", pt: "Procurando dispositivos e apps…", zh: "正在查找设备和应用…", es: "Buscando dispositivos y aplicaciones…", de: "Geräte und Apps werden gesucht …", fr: "Recherche des appareils et des applications…", tr: "Cihazlar ve uygulamalar aranıyor…", tw: "正在尋找裝置和應用程式…", cs: "Hledám zařízení a aplikace…", ko: "장치와 앱을 찾는 중…"), r(16, outs_y, w - 16, outs_y + MIX_OUT_ROW), pal().dim, DT_LEFT);
        } else if m.outputs.is_empty() {
            SelectObject(dc, f_txt);
            text(dc, t!("Нет доступных устройств вывода", "No audio outputs available", ja: "使用可能な出力デバイスがありません", pt: "Nenhuma saída disponível", zh: "没有可用的音频输出设备", es: "No hay salidas de audio disponibles", de: "Keine Audioausgaben verfügbar", fr: "Aucune sortie audio disponible", tr: "Kullanılabilir ses çıkışı yok", tw: "沒有可用的音訊輸出裝置", cs: "Žádné zvukové výstupy nejsou k dispozici", ko: "사용 가능한 오디오 출력이 없습니다"), r(16, outs_y, w - 16, outs_y + MIX_OUT_ROW), pal().dim, DT_LEFT);
        }
        for (i, (_, name, default)) in m.outputs.iter().take(outs_shown).enumerate() {
            let y = outs_y + MIX_OUT_ROW * i as i32;
            let rc = r(12, y, w - 12, y + MIX_OUT_ROW - 2);
            if *default {
                fill(dc, rc, mix(card, pal().accent, 0.14), sc(12));
            }
            g(Act::MixOut(i), rc, if *default { mix(card, pal().accent, 0.14) } else { pal().bg }, mix(card, pal().text, 0.08), sc(12));
            SelectObject(dc, if *default { f_semi } else { f_txt });
            text(dc, name, r(24, y, w - 44, y + MIX_OUT_ROW - 2), pal().text, DT_LEFT | DT_END_ELLIPSIS);
            if *default {
                let d = sc(4);
                let (cx, cy) = (sc(w - 28), sc(y + MIX_OUT_ROW / 2));
                fill(dc, RECT { left: cx - d, top: cy - d, right: cx + d, bottom: cy + d }, pal().accent, 2 * d);
            }
        }
        SelectObject(dc, f_small);
        text(dc, t!("Приложения", "Apps", ja: "アプリ", pt: "Apps", zh: "应用", es: "Aplicaciones", de: "Apps", fr: "Applications", tr: "Uygulamalar", tw: "應用程式", cs: "Aplikace", ko: "앱"), r(16, cap_y + 4, w - 16, cap_y + MIX_CAP), pal().dim, DT_LEFT);
        if m.ready && m.apps.is_empty() {
            SelectObject(dc, f_txt);
            text(dc, t!("Сейчас ничего не звучит", "Nothing is playing right now", ja: "今は何も再生されていません", pt: "Nada está tocando agora", zh: "当前没有正在播放的声音", es: "Ahora no suena nada", de: "Gerade spielt nichts", fr: "Rien ne joue pour le moment", tr: "Şu anda hiçbir şey çalmıyor", tw: "目前沒有正在播放的聲音", cs: "Právě nic nehraje", ko: "지금 재생 중인 소리가 없습니다"), r(16, apps_y, w - 16, apps_y + MIX_APP_ROW), pal().dim, DT_LEFT);
        }
        for (i, a) in m.apps.iter().take(shown).enumerate() {
            let y = apps_y + MIX_APP_ROW * i as i32;
            // name, and which output it plays on when that is not obvious from the list above
            SelectObject(dc, f_semi);
            text(dc, &a.name, r(60, y, 196, y + 24), pal().text, DT_LEFT | DT_END_ELLIPSIS);
            SelectObject(dc, f_small);
            text(dc, &a.device, r(200, y + 1, w - 16, y + 24), pal().dim, DT_RIGHT | DT_END_ELLIPSIS);
            let mute_rc = r(12, y + 16, 52, y + 56);
            g(Act::MixMute(i), mute_rc, pal().bg, mix(card, pal().text, 0.08), sc(36));
            SelectObject(dc, f_glyph);
            text(dc, if a.muted { "\u{E74F}" } else { "\u{E767}" }, mute_rc, if a.muted { BAD } else { mix(pal().dim, pal().text, 0.5) }, DT_CENTER);
            let src = r(56, y + 22, w - 16, y + 54);
            let frac = if a.muted { 0.0 } else { a.vol.unwrap_or(0.0) };
            track(dc, src, frac);
            SelectObject(dc, f_semi);
            text(dc, &format!("{}%", (frac * 100.0).round() as i32), RECT { left: src.right - sc(SL_PCT_W), right: src.right - sc(4), ..src }, pal().dim, DT_RIGHT);
            // the level meter: a thin bar under the slider, as wide as its track
            let (l, rr) = (src.left + sc(10), src.right - sc(10 + SL_PCT_W));
            let my = sc(y + 56);
            fill(dc, RECT { left: l, top: my, right: rr, bottom: my + sc(3) }, mix(card, pal().text, 0.1), sc(3));
            if !a.muted && a.peak > 0.01 {
                let px = l + ((rr - l) as f32 * a.peak.clamp(0.0, 1.0)) as i32;
                fill(dc, RECT { left: l, top: my, right: px.max(l + sc(3)), bottom: my + sc(3) }, if a.peak > 0.92 { BAD } else { GOOD }, sc(3));
            }
        }
        if m.apps.len() > shown {
            SelectObject(dc, f_small);
            let more = tf!("Ещё {} — в полном микшере", "{} more in the full mixer", ja: "他 {} 件はフルミキサーにあります", pt: "Mais {} no mixer completo", zh: "还有 {} 个在完整混音器中", es: "{} más en el mezclador completo", de: "{} weitere im vollständigen Mixer", fr: "{} de plus dans le mélangeur complet", tr: "Tam mikserde {} tane daha var", tw: "完整混音器中還有 {} 個", cs: "Dalších {} v úplném mixéru", ko: "전체 믹서에 {}개 더 있습니다", m.apps.len() - shown);
            text(dc, &more, r(16, h - MIX_FOOT - 20, w - 16, h - MIX_FOOT), pal().dim, DT_LEFT);
        }
    });
    // footer: the full mixer in Settings (per-app output choice lives there)
    let foot = r(12, h - MIX_FOOT + 4, w - 12, h - 8);
    panel(dc, foot, card, edge(card), sc(12));
    g(Act::MixFull, inset(foot, 1), card, mix(card, pal().text, 0.08), sc(10));
    SelectObject(dc, f_txt);
    text(dc, t!("Открыть полный микшер", "Open the full mixer", ja: "フルミキサーを開く", pt: "Abrir o mixer completo", zh: "打开完整混音器", es: "Abrir el mezclador completo", de: "Vollständigen Mixer öffnen", fr: "Ouvrir le mélangeur complet", tr: "Tam mikseri aç", tw: "開啟完整混音器", cs: "Otevřít úplný mixér", ko: "전체 믹서 열기"), RECT { left: foot.left + sc(12), right: foot.right - sc(36), ..foot }, pal().text, DT_LEFT);
    SelectObject(dc, f_glyph);
    text(dc, "\u{E76C}", RECT { left: foot.right - sc(36), ..foot }, pal().dim, DT_CENTER);
}
