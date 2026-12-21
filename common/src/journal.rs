//! The installer's change journal, one file per plugin: every system value a plugin changes is written down, old value first,
//! BEFORE the change; uninstall plays it back newest first. So the oldest line of a value holds the original (an update records
//! nothing new) and one playback restores everything. One change per line, the last field may contain `|`:
//!   reg|<key>|<name>|-              the value did not exist: undo deletes it
//!   reg|<key>|<name>|<TYPE>|<data>  undo writes it back (reg add /t TYPE /d data)
//!   svc|<name>|<mode>               undo: sc config <name> start= <mode>

#[derive(Debug, PartialEq, Clone)]
pub enum Entry {
    Reg { key: String, name: String, old: Option<(String, String)> },
    Svc { name: String, mode: String },
}

/// Types reg.exe writes back exactly from what `reg query` printed (DWORD data is kept as decimal).
const TYPES: [&str; 4] = ["REG_SZ", "REG_EXPAND_SZ", "REG_DWORD", "REG_BINARY"];

impl Entry {
    /// The journal line; None when the entry cannot be stored faithfully (then the change must not be made).
    pub fn line(&self) -> Option<String> {
        let ok = |s: &str| !s.contains(['\r', '\n']);
        match self {
            Entry::Reg { key, name, old } => {
                // shortcut: no default values ((Default) prints localized text when unset), add them when a plugin needs one
                if name.is_empty() || !ok(key) || !ok(name) || key.contains('|') || name.contains('|') {
                    return None;
                }
                match old {
                    None => Some(format!("reg|{key}|{name}|-")),
                    // REG_BINARY data is hex (what `reg add /t REG_BINARY /d` takes back)
                    Some((ty, d)) if TYPES.contains(&ty.as_str()) && ok(d) && (ty != "REG_BINARY" || (!d.is_empty() && d.len() % 2 == 0 && d.bytes().all(|c| c.is_ascii_hexdigit()))) => Some(format!("reg|{key}|{name}|{ty}|{d}")),
                    Some(_) => None,
                }
            }
            Entry::Svc { name, mode } => (ok(name) && !name.contains('|') && ["auto", "delayed-auto", "demand", "disabled"].contains(&mode.as_str())).then(|| format!("svc|{name}|{mode}")),
        }
    }

    pub fn parse(l: &str) -> Option<Entry> {
        let f: Vec<&str> = l.trim_end_matches(['\r', '\n']).splitn(5, '|').collect();
        let s = |i: usize| f[i].to_string();
        match f.as_slice() {
            ["reg", _, n, "-"] if !n.is_empty() => Some(Entry::Reg { key: s(1), name: s(2), old: None }),
            ["reg", _, n, ty, _] if !n.is_empty() && TYPES.contains(ty) => Some(Entry::Reg { key: s(1), name: s(2), old: Some((s(3), s(4))) }),
            ["svc", _, _] => Some(Entry::Svc { name: s(1), mode: s(2) }).filter(|e| e.line().is_some()),
            _ => None,
        }
    }

    /// Both describe the same value or service: the later one is not recorded.
    pub fn same(&self, o: &Entry) -> bool {
        match (self, o) {
            (Entry::Reg { key: a, name: b, .. }, Entry::Reg { key: c, name: d, .. }) => a.eq_ignore_ascii_case(c) && b.eq_ignore_ascii_case(d),
            (Entry::Svc { name: a, .. }, Entry::Svc { name: b, .. }) => a.eq_ignore_ascii_case(b),
            _ => false,
        }
    }
}

/// Every entry, oldest first. Returns the one-based line number if a record is malformed or incomplete.
pub fn parse_all(text: &str) -> Result<Vec<Entry>, usize> {
    text.split_inclusive('\n')
        .enumerate()
        .map(|(i, line)| line.strip_suffix('\n').and_then(Entry::parse).ok_or(i + 1))
        .collect()
}

/// `sc config` start mode from a service's Start and DelayedAutostart values. None = boot/system driver or unknown: never touched.
pub fn svc_mode(start: Option<u32>, delayed: Option<u32>) -> Option<&'static str> {
    match (start?, delayed.unwrap_or(0)) {
        (2, 0) => Some("auto"),
        (2, _) => Some("delayed-auto"),
        (3, _) => Some("demand"),
        (4, _) => Some("disabled"),
        _ => None,
    }
}

/// The HKCU values rust-settings' own pages write (key, name). Its backup file lives in the
/// user's profile, so the elevated uninstaller restores only these: anything else in that file
/// is ignored, never written. Per-app notification switches are the one pattern entry
/// (`Notifications\Settings\<app>` + `Enabled`), checked in `settings_restorable`.
const SETTINGS_VALUES: &[(&str, &str)] = &[
    (r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "AppsUseLightTheme"),
    (r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "SystemUsesLightTheme"),
    (r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "EnableTransparency"),
    (r"HKCU\Software\Microsoft\Windows\DWM", "ColorPrevalence"),
    (r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings", "ProxyEnable"),
    (r"HKCU\Software\Microsoft\Windows\CurrentVersion\StorageSense\Parameters\StoragePolicy", "01"),
    (r"HKCU\Software\Microsoft\Windows\CurrentVersion\PushNotifications", "ToastEnabled"),
    (r"HKCU\Software\Microsoft\Windows\CurrentVersion\Notifications\Settings", "NOC_GLOBAL_SETTING_ALLOW_NOTIFICATION_SOUND"),
    (r"HKCU\Software\Microsoft\GameBar", "AutoGameModeEnabled"),
    (r"HKCU\Software\Microsoft\GameBar", "AllowAutoGameMode"),
    (r"HKCU\Software\Microsoft\GameBar", "UseNexusForGameBarEnabled"),
    (r"HKCU\Software\Microsoft\Windows\CurrentVersion\GameDVR", "AppCaptureEnabled"),
    (r"HKCU\Software\Microsoft\Windows\CurrentVersion\GameDVR", "HistoricalCaptureEnabled"),
    (r"HKCU\System\GameConfigStore", "GameDVR_Enabled"),
    (r"HKCU\Software\Microsoft\Clipboard", "EnableClipboardHistory"),
    (r"HKCU\Software\Microsoft\Clipboard", "EnableCloudClipboard"),
    (r"HKCU\Software\Microsoft\Clipboard", "CloudClipboardAutomaticUpload"),
    (r"HKCU\Control Panel\Mouse", "MouseSensitivity"),
    (r"HKCU\Control Panel\Mouse", "SwapMouseButtons"),
    (r"HKCU\Control Panel\Desktop", "WheelScrollLines"),
    (r"HKCU\Control Panel\Accessibility\HighContrast", "Flags"),
    (r"HKCU\Control Panel\Desktop", "DelayLockInterval"),
    (r"HKCU\Control Panel\Desktop", "UserPreferencesMask"),
    (r"HKCU\Software\Microsoft\Windows NT\CurrentVersion\Winlogon", "RestartApps"),
    (r"HKCU\Software\Microsoft\Accessibility", "TextScaleFactor"),
    (r"HKCU\Control Panel\Accessibility", "DynamicScrollbars"),
    (r"HKCU\Control Panel\Accessibility\StickyKeys", "Flags"),
    (r"HKCU\Control Panel\Accessibility\Keyboard Response", "Flags"),
    (r"HKCU\Control Panel\International", "sShortDate"),
    (r"HKCU\Control Panel\International", "sTimeFormat"),
    (r"HKCU\Control Panel\International", "iTime"),
    // multitasking (snap, Alt+Tab tabs, virtual-desktop filters)
    (r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced", "WindowArrangementActive"),
    (r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced", "SnapAssist"),
    (r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced", "EnableSnapAssistFlyout"),
    (r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced", "JointResize"),
    (r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced", "DisallowShaking"),
    (r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced", "MultiTaskingAltTabFilter"),
    (r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced", "VirtualDesktopTaskbarFilter"),
    (r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced", "VirtualDesktopAltTabFilter"),
    // accessibility: colour filters and mono audio
    (r"HKCU\Software\Microsoft\ColorFiltering", "Active"),
    (r"HKCU\Software\Microsoft\ColorFiltering", "FilterType"),
    (r"HKCU\Software\Microsoft\Multimedia\Audio", "AccessibilityMonoMixState"),
    // precision touchpad switches and cursor speed
    (r"HKCU\Software\Microsoft\Windows\CurrentVersion\PrecisionTouchPad", "TapsEnabled"),
    (r"HKCU\Software\Microsoft\Windows\CurrentVersion\PrecisionTouchPad", "TwoFingerTapEnabled"),
    (r"HKCU\Software\Microsoft\Windows\CurrentVersion\PrecisionTouchPad", "TapAndDrag"),
    (r"HKCU\Software\Microsoft\Windows\CurrentVersion\PrecisionTouchPad", "RightClickZoneEnabled"),
    (r"HKCU\Software\Microsoft\Windows\CurrentVersion\PrecisionTouchPad", "PanEnabled"),
    (r"HKCU\Software\Microsoft\Windows\CurrentVersion\PrecisionTouchPad", "ZoomEnabled"),
    (r"HKCU\Software\Microsoft\Windows\CurrentVersion\PrecisionTouchPad", "LeaveOnWithMouse"),
    (r"HKCU\Software\Microsoft\Windows\CurrentVersion\PrecisionTouchPad", "CursorSpeed"),
    // the two administrator switches: fast startup and the Windows Update pause times
    (r"HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Power", "HiberbootEnabled"),
    (r"HKLM\SOFTWARE\Microsoft\WindowsUpdate\UX\Settings", "PauseUpdatesStartTime"),
    (r"HKLM\SOFTWARE\Microsoft\WindowsUpdate\UX\Settings", "PauseUpdatesExpiryTime"),
    (r"HKLM\SOFTWARE\Microsoft\WindowsUpdate\UX\Settings", "PauseFeatureUpdatesStartTime"),
    (r"HKLM\SOFTWARE\Microsoft\WindowsUpdate\UX\Settings", "PauseFeatureUpdatesEndTime"),
    (r"HKLM\SOFTWARE\Microsoft\WindowsUpdate\UX\Settings", "PauseQualityUpdatesStartTime"),
    (r"HKLM\SOFTWARE\Microsoft\WindowsUpdate\UX\Settings", "PauseQualityUpdatesEndTime"),
];

/// Whether the elevated uninstaller may restore this entry from rust-settings' user-writable
/// backup file: an exact allowlisted HKCU value (or a per-app notification switch), with data
/// of the shape that value holds. Everything else is refused.
pub fn settings_restorable(e: &Entry) -> bool {
    let Entry::Reg { key, name, old } = e else { return false };
    let per_app = name.eq_ignore_ascii_case("Enabled")
        && key.len() > r"HKCU\Software\Microsoft\Windows\CurrentVersion\Notifications\Settings\".len()
        && key.to_ascii_lowercase().starts_with(r"hkcu\software\microsoft\windows\currentversion\notifications\settings\")
        && !key[r"HKCU\Software\Microsoft\Windows\CurrentVersion\Notifications\Settings\".len()..].contains('\\');
    let listed = SETTINGS_VALUES.iter().any(|(k, n)| k.eq_ignore_ascii_case(key) && n.eq_ignore_ascii_case(name));
    // a privacy capability switch: ConsentStore\<capability> (and its NonPackaged child for
    // desktop apps), the value always the text Allow or Deny
    let consent_prefix = r"hkcu\software\microsoft\windows\currentversion\capabilityaccessmanager\consentstore\";
    let consent = name.eq_ignore_ascii_case("Value")
        && key.to_ascii_lowercase().starts_with(consent_prefix)
        && {
            let rest = &key[consent_prefix.len()..];
            let cap = rest.strip_suffix(r"\NonPackaged").unwrap_or(rest);
            !cap.is_empty() && cap.len() <= 64 && cap.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.')
        };
    // a StartupApproved on/off word the Startup page switched (either hive): the key is one of
    // the three fixed subkeys and the name a plain Run value / Startup-folder file name
    let startup_word = [r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run",
        r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run32",
        r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\StartupFolder",
        r"HKLM\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run",
        r"HKLM\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run32",
        r"HKLM\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\StartupFolder"]
        .iter().any(|k| k.eq_ignore_ascii_case(key))
        && !name.is_empty() && name.len() <= 255 && !name.chars().any(|c| c.is_control() || matches!(c, '\\' | '/' | '|'));
    // one adapter's DNS servers: Tcpip/Tcpip6 interface key named by its {GUID}, the NameServer
    // value only, and the data a plain list of IP addresses (checked below)
    let dns = name.eq_ignore_ascii_case("NameServer") && {
        let lower = key.to_ascii_lowercase();
        [r"hklm\system\currentcontrolset\services\tcpip\parameters\interfaces\", r"hklm\system\currentcontrolset\services\tcpip6\parameters\interfaces\"]
            .iter()
            .any(|prefix| {
                lower.strip_prefix(prefix).is_some_and(|guid| {
                    guid.len() == 38
                        && guid.starts_with('{')
                        && guid.ends_with('}')
                        && guid[1..37].bytes().enumerate().all(|(i, b)| if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_hexdigit() })
                })
            })
    };
    if !listed && !per_app && !startup_word && !consent && !dns {
        return false;
    }
    // the type each value actually holds: a planted entry of another type is refused too
    let text_value = [
        "sShortDate", "sTimeFormat", "iTime", "Flags", "MouseSensitivity", "SwapMouseButtons", "WheelScrollLines",
        "PauseUpdatesStartTime", "PauseUpdatesExpiryTime", "PauseFeatureUpdatesStartTime", "PauseFeatureUpdatesEndTime",
        "PauseQualityUpdatesStartTime", "PauseQualityUpdatesEndTime",
    ]
    .iter()
    .any(|n| n.eq_ignore_ascii_case(name));
    match old {
        None => true,
        Some((ty, d)) => match ty.as_str() {
            "REG_DWORD" => !text_value && !consent && !dns && d.parse::<u32>().is_ok(),
            "REG_BINARY" => (name.eq_ignore_ascii_case("UserPreferencesMask") || (startup_word && d.len() == 24)) && e.line().is_some(),
            "REG_SZ" | "REG_EXPAND_SZ" => {
                if consent {
                    matches!(d.as_str(), "Allow" | "Deny") && e.line().is_some()
                } else if dns {
                    // an empty text (automatic) or addresses separated by commas/spaces, nothing else
                    d.len() <= 200
                        && d.split([',', ' ']).filter(|p| !p.is_empty()).all(|p| p.parse::<std::net::IpAddr>().is_ok())
                        && e.line().is_some()
                } else {
                    text_value && e.line().is_some()
                }
            }
            _ => false,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reg(old: Option<(&str, &str)>) -> Entry {
        Entry::Reg { key: r"HKLM\SOFTWARE\X".into(), name: "Debugger".into(), old: old.map(|(t, d)| (t.into(), d.into())) }
    }

    #[test]
    fn lines_round_trip() {
        for e in [reg(None), reg(Some(("REG_SZ", r#""C:\a|b.exe" /x"#))), reg(Some(("REG_DWORD", "26"))), Entry::Svc { name: "WSearch".into(), mode: "delayed-auto".into() }] {
            assert_eq!(Entry::parse(&e.line().unwrap()), Some(e));
        }
    }

    #[test]
    fn reads_empty_journal_and_crlf_records_in_order() {
        assert_eq!(parse_all(""), Ok(vec![]));
        assert_eq!(parse_all("reg|K|V|REG_SZ|a|b\r\nsvc|S|auto\r\n").unwrap(), vec![
            Entry::Reg { key: "K".into(), name: "V".into(), old: Some(("REG_SZ".into(), "a|b".into())) },
            Entry::Svc { name: "S".into(), mode: "auto".into() },
        ]);
    }

    #[test]
    fn rejects_the_entire_journal_when_a_record_is_invalid_or_incomplete() {
        assert_eq!(parse_all("reg|K|V|-\r\ngarbage\nsvc|S|auto\n"), Err(2));
        assert_eq!(parse_all("svc|S|boot\n"), Err(1));
        assert_eq!(parse_all("svc|S|auto\nreg|K|V|REG_SZ|partial"), Err(2));
    }

    #[test]
    fn refuses_what_it_cannot_restore() {
        assert_eq!(reg(Some(("REG_BINARY", "00ff"))).line().as_deref(), Some(r"reg|HKLM\SOFTWARE\X|Debugger|REG_BINARY|00ff")); // hex, for UserPreferencesMask
        assert_eq!(reg(Some(("REG_BINARY", "0f0"))).line(), None); // odd length is not bytes
        assert_eq!(reg(Some(("REG_BINARY", "zz"))).line(), None);
        assert_eq!(reg(Some(("REG_SZ", "a\nb"))).line(), None);
        assert_eq!(Entry::Reg { key: "K".into(), name: "".into(), old: None }.line(), None);
        assert_eq!(Entry::Svc { name: "S".into(), mode: "boot".into() }.line(), None);
        assert_eq!(Entry::parse("svc|S|boot"), None);
        assert_eq!(Entry::parse("reg|K|V|REG_BINARY|00").and_then(|e| e.line()).as_deref(), Some("reg|K|V|REG_BINARY|00"));
    }

    #[test]
    fn startup_approved_words_are_restorable_only_in_shape() {
        let word = |key: &str, name: &str, old: Option<(&str, &str)>| Entry::Reg { key: key.into(), name: name.into(), old: old.map(|(t, d)| (t.into(), d.into())) };
        let hklm = r"HKLM\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run32";
        assert!(settings_restorable(&word(hklm, "SunJavaUpdateSched", None)));
        assert!(settings_restorable(&word(hklm, "SunJavaUpdateSched", Some(("REG_BINARY", "030000000000000000000000")))));
        assert!(!settings_restorable(&word(hklm, "SunJavaUpdateSched", Some(("REG_BINARY", "03"))))); // not a 12-byte word
        assert!(!settings_restorable(&word(hklm, "..\\evil", None)));
        assert!(!settings_restorable(&word(r"HKLM\Software\Microsoft\Windows\CurrentVersion\Run", "X", None)));
    }

    #[test]
    fn dns_and_admin_switches_are_restorable_only_in_shape() {
        let ok = |key: &str, name: &str, old: Option<(&str, &str)>| settings_restorable(&Entry::Reg { key: key.into(), name: name.into(), old: old.map(|(t, d)| (t.into(), d.into())) });
        let iface = r"HKLM\SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces\{12345678-9ABC-DEF0-1234-56789ABCDEF0}";
        assert!(ok(iface, "NameServer", None));
        assert!(ok(iface, "NameServer", Some(("REG_SZ", "1.1.1.1,1.0.0.1"))));
        assert!(ok(iface, "NameServer", Some(("REG_SZ", "")))); // automatic
        assert!(!ok(iface, "NameServer", Some(("REG_SZ", "calc.exe"))));
        assert!(!ok(iface, "NameServer", Some(("REG_DWORD", "1"))));
        assert!(!ok(iface, "IPAddress", Some(("REG_SZ", "1.2.3.4")))); // only the DNS value
        assert!(!ok(r"HKLM\SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces\evil", "NameServer", None));
        assert!(ok(r"HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Power", "HiberbootEnabled", Some(("REG_DWORD", "1"))));
        assert!(ok(r"HKLM\SOFTWARE\Microsoft\WindowsUpdate\UX\Settings", "PauseUpdatesExpiryTime", Some(("REG_SZ", "2026-12-28T09:30:00Z"))));
        assert!(!ok(r"HKLM\SOFTWARE\Microsoft\WindowsUpdate\UX\Settings", "PauseUpdatesExpiryTime", Some(("REG_DWORD", "1"))));
        assert!(ok(r"HKCU\Software\Microsoft\ColorFiltering", "Active", Some(("REG_DWORD", "0"))));
        assert!(ok(r"HKCU\Software\Microsoft\Windows\CurrentVersion\PrecisionTouchPad", "TapsEnabled", Some(("REG_DWORD", "1"))));
    }

    #[test]
    fn same_value_any_case() {
        let other = Entry::Reg { key: r"hklm\software\x".into(), name: "DEBUGGER".into(), old: Some(("REG_SZ".into(), "y".into())) };
        assert!(reg(None).same(&other));
        assert!(!reg(None).same(&Entry::Svc { name: "Debugger".into(), mode: "auto".into() }));
    }

    #[test]
    fn service_modes() {
        assert_eq!(svc_mode(Some(2), None), Some("auto"));
        assert_eq!(svc_mode(Some(2), Some(1)), Some("delayed-auto"));
        assert_eq!(svc_mode(Some(4), Some(1)), Some("disabled"));
        assert_eq!(svc_mode(Some(1), None), None);
        assert_eq!(svc_mode(None, None), None);
    }

    #[test]
    fn settings_backup_restores_only_allowlisted_values() {
        let ok = |key: &str, name: &str, old: Option<(&str, &str)>| settings_restorable(&Entry::Reg { key: key.into(), name: name.into(), old: old.map(|(t, d)| (t.into(), d.into())) });
        assert!(ok(r"HKCU\Software\Microsoft\GameBar", "AutoGameModeEnabled", Some(("REG_DWORD", "1"))));
        assert!(ok(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Notifications\Settings\Microsoft.WindowsStore_8wekyb3d8bbwe!App", "Enabled", None));
        assert!(ok(r"HKCU\Control Panel\Desktop", "UserPreferencesMask", Some(("REG_BINARY", "9e3e"))));
        assert!(!ok(r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon", "Shell", Some(("REG_SZ", "calc.exe"))));
        assert!(!ok(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run", "Evil", Some(("REG_SZ", "calc.exe"))));
        assert!(!ok(r"HKCU\Software\Microsoft\GameBar", "AutoGameModeEnabled", Some(("REG_SZ", "1"))));
        assert!(!ok(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Notifications\Settings\a\b", "Enabled", None));
        assert!(!settings_restorable(&Entry::Svc { name: "WSearch".into(), mode: "auto".into() }));
        // Fase 9 values: clipboard sync, mouse, high contrast and privacy capabilities
        assert!(ok(r"HKCU\Software\Microsoft\Clipboard", "EnableCloudClipboard", Some(("REG_DWORD", "0"))));
        assert!(ok(r"HKCU\Control Panel\Mouse", "MouseSensitivity", Some(("REG_SZ", "10"))));
        assert!(ok(r"HKCU\Control Panel\Accessibility\HighContrast", "Flags", Some(("REG_SZ", "126"))));
        let consent = r"HKCU\Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\webcam";
        assert!(ok(consent, "Value", Some(("REG_SZ", "Allow"))));
        assert!(ok(&format!(r"{consent}\NonPackaged"), "Value", Some(("REG_SZ", "Deny"))));
        assert!(!ok(consent, "Value", Some(("REG_SZ", "calc.exe")))); // only Allow/Deny ever restore
        assert!(!ok(&format!(r"{consent}\evil\deep"), "Value", Some(("REG_SZ", "Allow"))));
        // a binary journal line round-trips
        let e = Entry::Reg { key: r"HKCU\Control Panel\Desktop".into(), name: "UserPreferencesMask".into(), old: Some(("REG_BINARY".into(), "9e3e".into())) };
        assert_eq!(Entry::parse(&e.line().unwrap()), Some(e));
    }
}
