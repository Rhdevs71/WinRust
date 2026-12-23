//! Who shows the volume / brightness HUD: Windows or the island.
//!
//! Research, so nobody re-litigates it: there is no supported way to
//! suppress the Windows volume/brightness flyout. It is drawn by the shell
//! (Explorer / ShellExperienceHost) in answer to the hardware keys, and
//! Microsoft exposes no API, policy or documented registry value that turns
//! it off — on Windows 10 or 11. The hacks that circulate are not usable
//! here: `EnableMtcUvc=0` under `HKLM\...\MTCUVC` only swaps the Windows 10
//! flyout for the old slider (it does not hide anything, does nothing on
//! Windows 11, and is a machine-wide change we would have to undo), and the
//! "hide OSD" tools work by injecting into or replacing shell components.
//! WinRust does none of that: it never breaks a system setting to win a
//! cosmetic fight, and everything here is reversible by deleting one
//! personal.txt key.
//!
//! So the double HUD is minimised from our side instead. The island knows
//! when Windows will show its own flyout — Explorer is up (the bar tracks
//! that as `EXPLORER_UP`) and the change came from a hardware key, which
//! the keyboard hook sees for volume and which is the only realistic source
//! of a brightness change the island did not make itself — and in `Auto`
//! mode it then stays quiet and lets the system flyout be the one HUD.
//! When Explorer is down (rs-shell, or Explorer crashed) Windows shows
//! nothing, so the island flashes as before: suppressing there would leave
//! the user with no feedback at all. A volume change no key caused (another
//! program, a mixer) also keeps the island flash in `Auto`, because the
//! shell shows nothing for those either. Changes the island or the bar made
//! themselves never reach this rule; their echo is already suppressed at
//! the source.
//!
//! `island-hud=island` restores the old always-flash behaviour (both HUDs,
//! user's choice), `island-hud=system` defers to the shell whenever
//! Explorer is up, key or not. Pure: the caller passes what it observed.

/// Which HUD the user wants for volume and brightness changes.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum HudMode {
    /// Defer to Windows exactly when Windows will show its own flyout.
    #[default]
    Auto,
    /// The island always flashes, even beside the system flyout.
    Island,
    /// The island never flashes volume/brightness while Explorer is up.
    System,
}

/// What changed. Brightness has no key hook (Fn keys are firmware/driver
/// territory and arrive as no VK the bar can see), so its rule cannot ask
/// "was it a key" the way volume's can.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HudKind {
    Volume,
    Brightness,
}

/// Reads `island-hud=auto|island|system` out of a personal.txt body.
/// Anything else (or no key) is `Auto`, the double-HUD fix. Pure.
pub fn parse_hud_mode(text: &str) -> HudMode {
    let mut mode = HudMode::Auto;
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        if k.trim() == "island-hud" {
            mode = match v.trim().to_ascii_lowercase().as_str() {
                "island" => HudMode::Island,
                "system" => HudMode::System,
                _ => HudMode::Auto,
            };
        }
    }
    mode
}

/// Should the island flash its own HUD for this change? `explorer_up`: the
/// shell that draws the system flyout exists. `key_driven`: a volume key
/// went down just before the change (always false for brightness, which
/// has no observable key). Pure.
pub fn own_flash(mode: HudMode, kind: HudKind, explorer_up: bool, key_driven: bool) -> bool {
    match mode {
        HudMode::Island => true,
        HudMode::System => !explorer_up,
        HudMode::Auto => !(explorer_up && (kind == HudKind::Brightness || key_driven)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_defaults_to_auto() {
        assert_eq!(parse_hud_mode(""), HudMode::Auto);
        assert_eq!(parse_hud_mode("island-hud=island"), HudMode::Island);
        assert_eq!(parse_hud_mode("island-hud=SYSTEM"), HudMode::System);
        assert_eq!(parse_hud_mode("island-hud=banana"), HudMode::Auto);
        assert_eq!(parse_hud_mode("island-hud=island\nisland-hud=auto"), HudMode::Auto);
    }

    #[test]
    fn auto_defers_only_when_windows_will_show() {
        // hardware volume key with Explorer up: Windows shows, island quiet
        assert!(!own_flash(HudMode::Auto, HudKind::Volume, true, true));
        // programmatic volume change: shell shows nothing, island flashes
        assert!(own_flash(HudMode::Auto, HudKind::Volume, true, false));
        // brightness with Explorer up: the Fn key's flyout is the one HUD
        assert!(!own_flash(HudMode::Auto, HudKind::Brightness, true, false));
        // no Explorer: no system flyout exists, island is the only feedback
        assert!(own_flash(HudMode::Auto, HudKind::Volume, false, true));
        assert!(own_flash(HudMode::Auto, HudKind::Brightness, false, false));
    }

    #[test]
    fn island_and_system_modes() {
        assert!(own_flash(HudMode::Island, HudKind::Volume, true, true));
        assert!(own_flash(HudMode::Island, HudKind::Brightness, true, false));
        assert!(!own_flash(HudMode::System, HudKind::Volume, true, false));
        assert!(own_flash(HudMode::System, HudKind::Volume, false, false));
    }
}
