//! Offline world place picker data: 10,777 cities in 246 countries and
//! territories, each with region, latitude, longitude and IANA time zone,
//! for the weather and prayer place pickers. No network at run time: the
//! data is embedded compressed (`common/data/cities.tsv.deflate`, about
//! 300 KB) and inflated once with miniz_oxide, which this crate already
//! depends on. Only a program that references this module pays for it.
//!
//! Source: GeoNames geographical database (https://www.geonames.org/),
//! licensed Creative Commons Attribution 4.0 (CC BY 4.0). Show
//! [`ATTRIBUTION`] wherever the picker shows this data. Regenerate with
//! `scripts/gen_cities.py`; its header documents the selection (capitals,
//! admin capitals, population, Indonesian kabupaten/kota seats) and why
//! 246 is the honest ceiling: Antarctica and a few uninhabited territories
//! have no permanent civilian populated place in GeoNames.
//!
//! Picker flow this model is shaped for (country first, then city):
//! `catalog().search_countries("jepang")` -> pick JP ->
//! `catalog().search_in_country("JP", "tokyo", 50)`, rows show the city
//! name with [`City::subtitle`] (region, country) under it and a check on
//! the current selection. A single search box can use
//! [`Catalog::search`] across city, region and country at once.
//! The chosen place becomes a [`PlaceSelection`], which serializes to
//! tolerant `key=value` lines for personal.txt (`place-*` keys; the
//! personal.rs owner adds those keys, this module does not edit it) and
//! hands lat/lon/time zone to the existing weather and prayer code.

use std::sync::OnceLock;

/// Credit that must stay visible with this data (CC BY 4.0).
pub const ATTRIBUTION: &str = "Data kota: GeoNames (geonames.org), CC BY 4.0";

static DATA: &[u8] = include_bytes!("../data/cities.tsv.deflate");

#[derive(Clone, PartialEq, Debug)]
pub struct City {
    pub name: String,
    /// ASCII spelling or a search alias ("Diego Garcia"); empty when the
    /// name already is plain ASCII.
    pub ascii_name: String,
    pub country_code: String,
    pub country: String,
    /// First-order region (province/state); Indonesian provinces carry
    /// their Indonesian names. Empty when GeoNames has none.
    pub region: String,
    /// Latitude/longitude in degrees * 100,000 (GeoNames precision).
    pub lat_e5: i32,
    pub lon_e5: i32,
    /// IANA time zone, e.g. "Asia/Jakarta".
    pub timezone: String,
    pub population: u32,
    pub capital: bool,
}

impl City {
    pub fn lat(&self) -> f64 {
        self.lat_e5 as f64 / 100_000.0
    }
    pub fn lon(&self) -> f64 {
        self.lon_e5 as f64 / 100_000.0
    }
    /// The line under the city name in the picker: "Jawa Barat, Indonesia",
    /// or just the country when there is no region.
    pub fn subtitle(&self) -> String {
        if self.region.is_empty() || self.region == self.country {
            self.country.clone()
        } else {
            format!("{}, {}", self.region, self.country)
        }
    }
    pub fn selection(&self) -> PlaceSelection {
        PlaceSelection {
            name: self.name.clone(),
            country_code: self.country_code.clone(),
            country: self.country.clone(),
            region: self.region.clone(),
            lat_e5: self.lat_e5,
            lon_e5: self.lon_e5,
            timezone: self.timezone.clone(),
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Country {
    pub code: String,
    pub name: String,
    pub city_count: usize,
}

#[derive(Clone, Default, Debug)]
pub struct Catalog {
    countries: Vec<Country>,
    cities: Vec<City>,
}

/// The embedded catalog, parsed once. An empty catalog means the embedded
/// data failed to parse; the picker should say so instead of showing a
/// blank list (the unit tests pin the real counts).
pub fn catalog() -> &'static Catalog {
    static CATALOG: OnceLock<Catalog> = OnceLock::new();
    CATALOG.get_or_init(|| parse(DATA).unwrap_or_default())
}

fn parse(blob: &[u8]) -> Option<Catalog> {
    let raw = miniz_oxide::inflate::decompress_to_vec(blob).ok()?;
    let text = String::from_utf8(raw).ok()?;
    let mut lines = text.lines();
    let header: Vec<&str> = lines.next()?.split('\t').collect();
    if header.first() != Some(&"#WRCITIES1") {
        return None;
    }
    let want_cities: usize = header.get(1)?.parse().ok()?;
    let want_countries: usize = header.get(2)?.parse().ok()?;
    let mut names: std::collections::HashMap<String, String> = Default::default();
    let mut cities = Vec::with_capacity(want_cities);
    for line in lines {
        let f: Vec<&str> = line.split('\t').collect();
        if f.first() == Some(&"C") {
            if f.len() == 3 {
                names.insert(f[1].to_string(), f[2].to_string());
            }
            continue;
        }
        if f.len() != 9 {
            return None;
        }
        cities.push(City {
            name: f[0].to_string(),
            ascii_name: f[1].to_string(),
            country_code: f[2].to_string(),
            country: names.get(f[2]).cloned().unwrap_or_default(),
            region: f[3].to_string(),
            lat_e5: f[4].parse().ok()?,
            lon_e5: f[5].parse().ok()?,
            timezone: f[6].to_string(),
            population: f[7].parse().ok()?,
            capital: f[8] == "1",
        });
    }
    if cities.len() != want_cities || names.len() != want_countries {
        return None;
    }
    let mut countries: Vec<Country> = names
        .into_iter()
        .map(|(code, name)| {
            let city_count = cities.iter().filter(|c| c.country_code == code).count();
            Country { code, name, city_count }
        })
        .collect();
    countries.sort_by(|a, b| a.name.cmp(&b.name));
    Some(Catalog { countries, cities })
}

impl Catalog {
    pub fn countries(&self) -> &[Country] {
        &self.countries
    }
    pub fn cities(&self) -> &[City] {
        &self.cities
    }
    pub fn is_empty(&self) -> bool {
        self.cities.is_empty()
    }

    /// Countries matching `query` by name or code, for step one of the
    /// picker. Empty query: every country, name order.
    pub fn search_countries(&self, query: &str) -> Vec<&Country> {
        let q = normalize(query);
        if q.is_empty() {
            return self.countries.iter().collect();
        }
        let mut scored: Vec<(i32, &Country)> = self
            .countries
            .iter()
            .filter_map(|c| {
                let name = normalize(&c.name);
                let score = if country_alias(&c.code) == Some(q.as_str()) {
                    95
                } else if c.code.eq_ignore_ascii_case(query.trim()) {
                    100
                } else if name == q {
                    90
                } else if name.starts_with(&q) {
                    70
                } else if name.contains(&q) {
                    40
                } else {
                    return None;
                };
                Some((score, c))
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
        scored.into_iter().map(|(_, c)| c).collect()
    }

    /// Cities of one country, largest first (the data order). Empty
    /// `query` gives the largest cities, which is what the picker shows
    /// before typing.
    pub fn search_in_country(&self, code: &str, query: &str, limit: usize) -> Vec<&City> {
        self.search_where(query, limit, |c| c.country_code.eq_ignore_ascii_case(code))
    }

    /// Every city of one country, largest first, with no search limit:
    /// the picker's full list for the chosen country (the largest is
    /// China at 930, past `search_in_country`'s 500 cap). The caller
    /// bounds the UI (letter buckets, scrolling), not the data.
    pub fn cities_in_country(&self, code: &str) -> Vec<&City> {
        self.cities.iter().filter(|c| c.country_code.eq_ignore_ascii_case(code)).collect()
    }

    /// One country by code, for the picker's country row.
    pub fn country(&self, code: &str) -> Option<&Country> {
        self.countries.iter().find(|c| c.code.eq_ignore_ascii_case(code))
    }

    /// One search box over city, region, country and code. Every word of
    /// the query must match somewhere, so "bandung jawa" and
    /// "tokyo jepang"-style input narrows instead of widening (country
    /// names are GeoNames English: "tokyo japan").
    pub fn search(&self, query: &str, limit: usize) -> Vec<&City> {
        self.search_where(query, limit, |_| true)
    }

    fn search_where<F: Fn(&City) -> bool>(&self, query: &str, limit: usize, keep: F) -> Vec<&City> {
        let limit = limit.clamp(1, 500);
        let q = normalize(query);
        if q.is_empty() {
            return self.cities.iter().filter(|c| keep(c)).take(limit).collect();
        }
        let tokens: Vec<&str> = q.split(' ').filter(|t| !t.is_empty()).collect();
        let mut scored: Vec<(i32, &City)> = Vec::new();
        for city in self.cities.iter().filter(|c| keep(c)) {
            if let Some(score) = score_city(city, &q, &tokens) {
                scored.push((score, city));
            }
        }
        scored.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| b.1.capital.cmp(&a.1.capital))
                .then_with(|| b.1.population.cmp(&a.1.population))
                .then_with(|| a.1.name.cmp(&b.1.name))
        });
        scored.truncate(limit);
        scored.into_iter().map(|(_, c)| c).collect()
    }

    /// The catalog city nearest a coordinate (a "use my location" seed
    /// when the caller has coordinates but no place name yet).
    pub fn nearest(&self, lat: f64, lon: f64) -> Option<&City> {
        if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
            return None;
        }
        self.cities.iter().min_by(|a, b| {
            dist2(a, lat, lon).partial_cmp(&dist2(b, lat, lon)).unwrap_or(std::cmp::Ordering::Equal)
        })
    }
}

fn dist2(c: &City, lat: f64, lon: f64) -> f64 {
    // Equirectangular approximation: plenty for "which listed city is
    // closest", and longitude wraps at the date line.
    let dlat = c.lat() - lat;
    let mut dlon = (c.lon() - lon).abs();
    if dlon > 180.0 {
        dlon = 360.0 - dlon;
    }
    let dlon = dlon * lat.to_radians().cos();
    dlat * dlat + dlon * dlon
}

fn score_city(city: &City, q: &str, tokens: &[&str]) -> Option<i32> {
    let name = normalize(&city.name);
    let ascii = normalize(&city.ascii_name);
    let region = normalize(&city.region);
    let country = normalize(&city.country);
    let mut score = 0;
    if name == q || ascii == q {
        score += 1000;
    } else if name.starts_with(q) || ascii.starts_with(q) {
        score += 600;
    }
    for token in tokens {
        let part = if name == *token || ascii == *token {
            300
        } else if word_starts(&name, token) || word_starts(&ascii, token) {
            200
        } else if name.contains(token) || ascii.contains(token) {
            120
        } else if word_starts(&region, token) || region.contains(token) {
            60
        } else if country.contains(token)
            || city.country_code.eq_ignore_ascii_case(token)
            || country_alias(&city.country_code) == Some(*token)
        {
            40
        } else {
            return None;
        };
        score += part;
    }
    if city.capital {
        score += 5;
    }
    Some(score)
}

/// Indonesian country names the picker search understands, on top of the
/// GeoNames English names (display stays GeoNames; search is bilingual).
fn country_alias(code: &str) -> Option<&'static str> {
    Some(match code {
        "JP" => "jepang",
        "US" => "amerika",
        "GB" => "inggris",
        "KR" => "korea",
        "CN" => "tiongkok",
        "NL" => "belanda",
        "DE" => "jerman",
        "FR" => "prancis",
        "SA" => "arab",
        "EG" => "mesir",
        "TR" => "turki",
        "RU" => "rusia",
        "SG" => "singapura",
        "PH" => "filipina",
        "NZ" => "selandia",
        "CH" => "swiss",
        "ES" => "spanyol",
        "IT" => "italia",
        "GR" => "yunani",
        "PL" => "polandia",
        "SE" => "swedia",
        "NO" => "norwegia",
        "DK" => "denmark",
        "FI" => "finlandia",
        "IE" => "irlandia",
        "AT" => "austria",
        "BE" => "belgia",
        "PT" => "portugal",
        "MX" => "meksiko",
        "BR" => "brasil",
        "ZA" => "afrika",
        "AE" => "emirat",
        "QA" => "qatar",
        "KW" => "kuwait",
        "IQ" => "irak",
        "IR" => "iran",
        "AF" => "afganistan",
        "MM" => "myanmar",
        "KH" => "kamboja",
        "LA" => "laos",
        "NP" => "nepal",
        "LK" => "srilanka",
        _ => return None,
    })
}

fn word_starts(haystack: &str, token: &str) -> bool {
    haystack.split(' ').any(|w| w.starts_with(token))
}

/// Lowercase, fold Latin diacritics, punctuation to spaces: "São Paulo",
/// "sao paulo" and "SAO-PAULO" all search the same.
pub fn normalize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        for lower in ch.to_lowercase() {
            match fold(lower) {
                Some(folded) => out.push_str(folded),
                None if lower.is_alphanumeric() => out.push(lower),
                None => out.push(' '),
            }
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn fold(ch: char) -> Option<&'static str> {
    Some(match ch {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' | 'ǎ' | 'ȁ' | 'ȃ' | 'ạ' | 'ả' | 'ấ' | 'ầ'
        | 'ẩ' | 'ẫ' | 'ậ' | 'ắ' | 'ằ' | 'ẳ' | 'ẵ' | 'ặ' => "a",
        'æ' | 'ǽ' => "ae",
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => "c",
        'ď' | 'đ' | 'ð' => "d",
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' | 'ȅ' | 'ȇ' | 'ẹ' | 'ẻ' | 'ẽ' | 'ế' | 'ề'
        | 'ể' | 'ễ' | 'ệ' => "e",
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => "g",
        'ĥ' | 'ħ' => "h",
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' | 'ị' | 'ỉ' => "i",
        'ĵ' => "j",
        'ķ' => "k",
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => "l",
        'ñ' | 'ń' | 'ņ' | 'ň' => "n",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' | 'ǒ' | 'ȍ' | 'ȏ' | 'ọ' | 'ỏ' | 'ố' | 'ồ'
        | 'ổ' | 'ỗ' | 'ộ' | 'ớ' | 'ờ' | 'ở' | 'ỡ' | 'ợ' => "o",
        'œ' => "oe",
        'ŕ' | 'ŗ' | 'ř' => "r",
        'ś' | 'ŝ' | 'ş' | 'š' | 'ș' => "s",
        'ß' => "ss",
        'ţ' | 'ť' | 'ŧ' | 'ț' => "t",
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' | 'ụ' | 'ủ' | 'ứ' | 'ừ' | 'ử' | 'ữ'
        | 'ự' => "u",
        'ý' | 'ÿ' | 'ŷ' => "y",
        'þ' => "th",
        'ź' | 'ż' | 'ž' => "z",
        _ => return None,
    })
}

/// The place the user picked, as stored. Weather reads lat/lon, prayer
/// reads lat/lon plus the time zone; neither needs the catalog again.
#[derive(Clone, PartialEq, Debug)]
pub struct PlaceSelection {
    pub name: String,
    pub country_code: String,
    pub country: String,
    pub region: String,
    pub lat_e5: i32,
    pub lon_e5: i32,
    pub timezone: String,
}

impl PlaceSelection {
    pub fn lat(&self) -> f64 {
        self.lat_e5 as f64 / 100_000.0
    }
    pub fn lon(&self) -> f64 {
        self.lon_e5 as f64 / 100_000.0
    }
    pub fn is_valid(&self) -> bool {
        !self.name.trim().is_empty()
            && (-9_000_000..=9_000_000).contains(&self.lat_e5)
            && (-18_000_000..=18_000_000).contains(&self.lon_e5)
            && (self.timezone.contains('/') || self.timezone == "UTC")
    }
    /// `place-*` key=value lines for personal.txt (values escaped for the
    /// one-line format: `\` and newline).
    pub fn to_kv(&self) -> String {
        let esc = |s: &str| s.replace('\\', "\\\\").replace('\n', "\\n");
        format!(
            "place-name={}\nplace-cc={}\nplace-country={}\nplace-region={}\nplace-lat-e5={}\nplace-lon-e5={}\nplace-tz={}\n",
            esc(&self.name),
            esc(&self.country_code),
            esc(&self.country),
            esc(&self.region),
            self.lat_e5,
            self.lon_e5,
            esc(&self.timezone)
        )
    }
    /// Tolerant read of those keys out of a whole personal.txt body;
    /// unknown keys ignored, an incomplete or out-of-range place is None
    /// (the caller keeps its previous/default place).
    pub fn from_kv(text: &str) -> Option<PlaceSelection> {
        let unesc = |s: &str| s.replace("\\n", "\n").replace("\\\\", "\\");
        let mut sel = PlaceSelection {
            name: String::new(),
            country_code: String::new(),
            country: String::new(),
            region: String::new(),
            lat_e5: 0,
            lon_e5: 0,
            timezone: String::new(),
        };
        let (mut lat, mut lon) = (None, None);
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            match k.trim() {
                "place-name" => sel.name = unesc(v.trim()).chars().take(80).collect(),
                "place-cc" => sel.country_code = unesc(v.trim()).chars().take(2).collect(),
                "place-country" => sel.country = unesc(v.trim()).chars().take(80).collect(),
                "place-region" => sel.region = unesc(v.trim()).chars().take(80).collect(),
                "place-lat-e5" => lat = v.trim().parse().ok(),
                "place-lon-e5" => lon = v.trim().parse().ok(),
                "place-tz" => sel.timezone = unesc(v.trim()).chars().take(64).collect(),
                _ => {}
            }
        }
        sel.lat_e5 = lat?;
        sel.lon_e5 = lon?;
        sel.is_valid().then_some(sel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_counts_are_the_honest_ones() {
        let cat = catalog();
        assert_eq!(cat.cities().len(), 10_777);
        assert_eq!(cat.countries().len(), 246);
        assert!(ATTRIBUTION.contains("GeoNames") && ATTRIBUTION.contains("CC BY 4.0"));
        let id = cat.countries().iter().find(|c| c.code == "ID").unwrap();
        assert_eq!(id.city_count, 306);
        assert!(cat.cities().iter().all(|c| !c.timezone.is_empty() && !c.country.is_empty()));
    }

    #[test]
    fn country_then_city_flow() {
        let cat = catalog();
        assert_eq!(cat.search_countries("japan")[0].code, "JP");
        assert_eq!(cat.search_countries("jepang")[0].code, "JP");
        assert_eq!(cat.search_countries("ID")[0].code, "ID");
        let tokyo = cat.search_in_country("JP", "tokyo", 10);
        assert_eq!(tokyo[0].name, "Tokyo");
        assert_eq!(tokyo[0].timezone, "Asia/Tokyo");
        // empty query in a country: largest first, Jakarta leads Indonesia
        assert_eq!(cat.search_in_country("ID", "", 5)[0].name, "Jakarta");
        assert!(cat.search_in_country("JP", "bandung", 5).is_empty());
    }

    #[test]
    fn full_country_lists_cover_the_whole_catalog() {
        let cat = catalog();
        // every country is reachable and the full lists add up to all
        // 10,777 cities: nothing is cut by the search limit
        let total: usize = cat.countries().iter().map(|c| cat.cities_in_country(&c.code).len()).sum();
        assert_eq!(total, 10_777);
        assert_eq!(cat.cities_in_country("CN").len(), 930); // past the 500 search cap
        assert_eq!(cat.cities_in_country("id").len(), 306);
        assert_eq!(cat.cities_in_country("ID")[0].name, "Jakarta");
        assert!(cat.cities_in_country("XX").is_empty());
        assert_eq!(cat.country("jp").unwrap().name, "Japan");
        assert!(cat.country("XX").is_none());
        for c in cat.countries() {
            assert_eq!(cat.cities_in_country(&c.code).len(), c.city_count, "{}", c.code);
        }
    }

    #[test]
    fn search_by_city_region_country_and_alias() {
        let cat = catalog();
        let bandung = cat.search("bandung", 5);
        assert_eq!(bandung[0].name, "Bandung");
        assert_eq!(bandung[0].subtitle(), "Jawa Barat, Indonesia");
        assert!(cat.search("jawa barat", 50).iter().any(|c| c.name == "Bandung"));
        assert_eq!(cat.search("sao paulo", 5)[0].name, "São Paulo");
        assert_eq!(cat.search("diego garcia", 5)[0].country_code, "IO");
        assert!(cat.search("zzzzqq", 5).is_empty());
    }

    #[test]
    fn nearest_and_selection_round_trip() {
        let cat = catalog();
        let near = cat.nearest(-6.2, 106.85).unwrap();
        assert_eq!(near.name, "Jakarta");
        assert!(cat.nearest(91.0, 0.0).is_none());
        let sel = cat.search("yogyakarta", 5)[0].selection();
        assert_eq!(sel.timezone, "Asia/Jakarta");
        let back = PlaceSelection::from_kv(&format!("other=1\n{}", sel.to_kv())).unwrap();
        assert_eq!(back, sel);
        assert!(PlaceSelection::from_kv("place-name=X\nplace-lat-e5=99999999\nplace-lon-e5=0\nplace-tz=Asia/Jakarta\n").is_none());
    }
}
