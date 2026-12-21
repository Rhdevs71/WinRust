//! Weather from Open-Meteo (free, no API key) over WinHTTP, which Windows already ships: no new
//! dependency and no tracking — the place is a city name or coordinates the user typed, resolved by
//! Open-Meteo's geocoding only when it is not already coordinates. Automatic location is opt-in
//! (`weather-auto=1`, off by default): only then does the fetch ask Windows' own Geolocator, which
//! shows the system permission prompt and honours the Windows location switch; a denied permission
//! fetches nothing. Coordinates go to Open-Meteo rounded to two decimals (~1 km), never to anyone
//! else, and a typed place always wins. One background fetch at most every 30 minutes, only while
//! a weather widget is on; a failure keeps the last good reading (marked stale by the painters),
//! never a spinner or a crash.
use super::widgetcfg::{Weather, parse_coords, parse_forecast, parse_geocode, parse_weather_cache, url_encode, weather_cache};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

static NOW: Mutex<Option<Weather>> = Mutex::new(None);
static LOADED: AtomicBool = AtomicBool::new(false);
static FETCHING: AtomicBool = AtomicBool::new(false);

fn cache_file() -> Option<std::path::PathBuf> {
    std::env::var_os("APPDATA").map(|a| std::path::PathBuf::from(a).join("topbar-weather-cache.txt"))
}

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The last good reading (from the cache file on first ask) and whether it is stale.
pub(crate) fn current() -> Option<(Weather, bool)> {
    if !LOADED.swap(true, Relaxed) {
        if let Some(w) = cache_file().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|s| parse_weather_cache(&s)) {
            *NOW.lock().unwrap() = Some(w);
        }
    }
    let w = NOW.lock().unwrap().clone()?;
    let stale = w.stale(unix_now());
    Some((w, stale))
}

/// Starts one background fetch when the reading is due. Called from the 1 s bar tick and the desktop
/// weather card's minute timer; both are no-ops while a fetch runs or the cache is fresh, so an
/// enabled widget costs one request per half hour and a disabled one costs nothing (the caller
/// checks `Cfg::weather_wanted` before calling).
pub(crate) fn ensure_fresh(loc: &str) {
    let loc = loc.trim().to_string();
    if loc.is_empty() {
        return;
    }
    let due = match current() {
        Some((w, _)) => w.due(unix_now()) || w.place != loc,
        None => true,
    };
    if !due || FETCHING.swap(true, Relaxed) {
        return;
    }
    std::thread::spawn(move || {
        if let Some(w) = fetch(&loc) {
            if let Some(f) = cache_file() {
                let _ = std::fs::write(f, weather_cache(&w));
            }
            *NOW.lock().unwrap() = Some(w);
        }
        FETCHING.store(false, Relaxed);
    });
}

fn fetch(loc: &str) -> Option<Weather> {
    let (lat, lon, _name) = if loc == "auto" {
        let (lat, lon) = auto_coords()?;
        // rounded before it leaves the machine: a city-level forecast needs no street precision
        ((lat * 100.0).round() / 100.0, (lon * 100.0).round() / 100.0, String::new())
    } else {
        match parse_coords(loc) {
            Some((lat, lon)) => (lat, lon, String::new()),
            None => {
                let url = format!("/v1/search?name={}&count=1&language=en&format=json", url_encode(loc));
                parse_geocode(&get("geocoding-api.open-meteo.com", &url)?)?
            }
        }
    };
    let url = format!("/v1/forecast?latitude={lat:.4}&longitude={lon:.4}&current=temperature_2m,weather_code&timezone=auto");
    // the cache keeps the typed place (or "auto"), so editing it is what makes the next reading "due" above
    parse_forecast(&get("api.open-meteo.com", &url)?, unix_now(), loc)
}

/// Windows' own location, on the fetch thread. Reached only when the user switched automatic
/// location on; Windows shows its permission prompt and a denial (or the location switch being
/// off) returns None, so no weather is fetched and nothing is retried until the next due time.
fn auto_coords() -> Option<(f64, f64)> {
    use windows::Devices::Geolocation::{GeolocationAccessStatus, Geolocator};
    let access = Geolocator::RequestAccessAsync().ok()?.join().ok()?;
    if access != GeolocationAccessStatus::Allowed {
        return None;
    }
    let pos = Geolocator::new().ok()?.GetGeopositionAsync().ok()?.join().ok()?;
    let point = pos.Coordinate().ok()?.Point().ok()?.Position().ok()?;
    ((-90.0..=90.0).contains(&point.Latitude) && (-180.0..=180.0).contains(&point.Longitude)).then_some((point.Latitude, point.Longitude))
}

/// One HTTPS GET with WinHTTP, capped in time and size: a hung network must not hold the thread.
fn get(host: &str, path: &str) -> Option<String> {
    use windows_sys::Win32::Networking::WinHttp::*;
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    unsafe {
        let session = WinHttpOpen(wide("WinRust topbar").as_ptr(), WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, null(), null(), 0);
        if session.is_null() {
            return None;
        }
        WinHttpSetTimeouts(session, 5000, 5000, 5000, 10000);
        let conn = WinHttpConnect(session, wide(host).as_ptr(), INTERNET_DEFAULT_HTTPS_PORT, 0);
        let req = if conn.is_null() {
            null_mut()
        } else {
            WinHttpOpenRequest(conn, wide("GET").as_ptr(), wide(path).as_ptr(), null(), null(), null(), WINHTTP_FLAG_SECURE)
        };
        let mut body = None;
        if !req.is_null()
            && WinHttpSendRequest(req, null(), 0, null_mut(), 0, 0, 0) != 0
            && WinHttpReceiveResponse(req, null_mut()) != 0
        {
            let mut buf: Vec<u8> = Vec::new();
            loop {
                let mut avail = 0u32;
                if WinHttpQueryDataAvailable(req, &mut avail) == 0 || avail == 0 {
                    break;
                }
                let start = buf.len();
                buf.resize(start + avail as usize, 0);
                let mut read = 0u32;
                if WinHttpReadData(req, buf[start..].as_mut_ptr() as *mut _, avail, &mut read) == 0 || read == 0 {
                    buf.truncate(start);
                    break;
                }
                buf.truncate(start + read as usize);
                if buf.len() > 256 * 1024 {
                    break; // a forecast is a few KB; anything bigger is not one
                }
            }
            if !buf.is_empty() {
                body = String::from_utf8(buf).ok();
            }
        }
        for h in [req, conn, session] {
            if !h.is_null() {
                WinHttpCloseHandle(h);
            }
        }
        body
    }
}

use std::ptr::{null, null_mut};
