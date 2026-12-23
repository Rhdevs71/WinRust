#!/usr/bin/env python3
"""Regenerate common/data/cities.tsv.deflate, the offline place picker data.

Source: GeoNames geographical database, https://www.geonames.org/
Licence: Creative Commons Attribution 4.0 (CC BY 4.0) -
https://creativecommons.org/licenses/by/4.0/ . Attribution is also carried
in the data header and in common/src/cities.rs (`ATTRIBUTION`), and must be
shown wherever the picker shows this data.

Downloads (public dumps, no key):
  cities5000.zip  - populated places with population >= 5000 (plus capitals)
  countryInfo.txt - ISO country code -> country name
  admin1CodesASCII.txt - first-order region names (shown under the city
                    name in the picker, and searchable)
  IO.zip          - British Indian Ocean Territory: no place reaches 5000,
                    so its largest populated place is taken from here.
                    That is the 246th country/territory; Antarctica,
                    Bouvet, Heard/McDonald and US Minor Outlying Islands
                    have no permanent civilian populated place in GeoNames
                    and the obsolete AN/CS codes are excluded, so 246 is
                    the honest ceiling, not a rounded claim.

Selection (deterministic, exactly TARGET_CITIES rows):
  1. every capital (PPLC), every first-order admin capital (PPLA) and
     every place with population >= 100_000;
  2. every second-order admin capital (PPLA2, kabupaten/kota seats) of
     HOME_CC, so prayer/weather places cover Indonesia below province
     level;
  3. the remaining places by population, largest first (ties broken by
     GeoNames id, so reruns are byte-identical for the same dump);
  4. the largest populated place of IO (step 3 leaves one slot for it).

Output: raw DEFLATE (zlib wbits=-15) of a UTF-8 TSV, decompressed at run
time with miniz_oxide, which winrust-common already depends on:
  #WRCITIES1 <cities> <countries> <generated-from>
  C <cc> <country name>
  <name> <ascii name or empty> <cc> <region or empty> <lat*1e5> <lon*1e5>
  <iana tz> <pop> <capital 0/1>
Cities are sorted by population descending, then name.

Usage: python3 scripts/gen_cities.py [--cache DIR] [--out PATH]
The cache defaults to a temp dir; pass a kept dir to rerun offline.
"""

import argparse
import io
import os
import sys
import tempfile
import urllib.request
import zipfile
import zlib

BASE = "https://download.geonames.org/export/dump/"
TARGET_CITIES = 10777
HOME_CC = "ID"
# GeoNames id -> search alias taken from that row's own alternate names.
# "Downtown" (Diego Garcia) is unfindable under its GeoNames name alone.
ALIAS_OVERRIDES = {"7503195": "Diego Garcia"}
# GeoNames region names are English; the picker speaks Indonesian first, so
# Indonesian provinces are shown (and searched) under their own names.
ID_REGIONS = {
    "North Sumatra": "Sumatera Utara", "South Sumatra": "Sumatera Selatan",
    "West Sumatra": "Sumatera Barat", "North Sulawesi": "Sulawesi Utara",
    "Southeast Sulawesi": "Sulawesi Tenggara",
    "Central Sulawesi": "Sulawesi Tengah", "South Sulawesi": "Sulawesi Selatan",
    "West Sulawesi": "Sulawesi Barat", "East Nusa Tenggara": "Nusa Tenggara Timur",
    "West Nusa Tenggara": "Nusa Tenggara Barat", "North Maluku": "Maluku Utara",
    "East Kalimantan": "Kalimantan Timur", "Central Kalimantan": "Kalimantan Tengah",
    "South Kalimantan": "Kalimantan Selatan", "West Kalimantan": "Kalimantan Barat",
    "North Kalimantan": "Kalimantan Utara", "East Java": "Jawa Timur",
    "Central Java": "Jawa Tengah", "West Java": "Jawa Barat",
    "Riau Islands": "Kepulauan Riau", "Bangka\u2013Belitung Islands": "Kepulauan Bangka Belitung",
    "West Papua": "Papua Barat", "Southwest Papua": "Papua Barat Daya",
    "Central Papua": "Papua Tengah", "Highland Papua": "Papua Pegunungan",
    "South Papua": "Papua Selatan",
}


def fetch(cache, name):
    path = os.path.join(cache, name)
    if not os.path.exists(path):
        print(f"download {BASE}{name}", file=sys.stderr)
        with urllib.request.urlopen(BASE + name, timeout=120) as r:
            data = r.read()
        with open(path, "wb") as f:
            f.write(data)
    with open(path, "rb") as f:
        return f.read()


def rows_from_zip(cache, name, inner):
    with zipfile.ZipFile(io.BytesIO(fetch(cache, name))) as z:
        text = z.read(inner).decode("utf-8")
    return [line.split("\t") for line in text.splitlines() if line.strip()]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--cache", default=None)
    ap.add_argument("--out", default=None)
    args = ap.parse_args()
    cache = args.cache or tempfile.mkdtemp(prefix="geonames-")
    os.makedirs(cache, exist_ok=True)
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    out = args.out or os.path.join(root, "common", "data", "cities.tsv.deflate")

    countries = {}
    for line in fetch(cache, "countryInfo.txt").decode("utf-8").splitlines():
        if line.startswith("#") or not line.strip():
            continue
        f = line.split("\t")
        countries[f[0]] = f[4]

    regions = {}
    for line in fetch(cache, "admin1CodesASCII.txt").decode("utf-8").splitlines():
        f = line.split("\t")
        if len(f) >= 2:
            regions[f[0]] = f[1]

    rows = rows_from_zip(cache, "cities5000.zip", "cities5000.txt")
    io_rows = [r for r in rows_from_zip(cache, "IO.zip", "IO.txt") if r[6] == "P"]
    io_best = max(io_rows, key=lambda r: (int(r[14] or 0), r[0]))

    def pop(r):
        return int(r[14] or 0)

    picked = {}
    for r in rows:
        if r[7] in ("PPLC", "PPLA") or pop(r) >= 100_000:
            picked[r[0]] = r
    base = len(picked)
    for r in rows:
        if r[8] == HOME_CC and r[7] == "PPLA2":
            picked[r[0]] = r
    home = len(picked) - base
    rest = sorted((r for r in rows if r[0] not in picked),
                  key=lambda r: (-pop(r), r[0]))
    fill = TARGET_CITIES - 1 - len(picked)  # one slot stays for IO
    if fill < 0:
        sys.exit(f"base selection {len(picked)} already exceeds target")
    for r in rest[:fill]:
        picked[r[0]] = r
    picked[io_best[0]] = io_best

    cities = sorted(picked.values(), key=lambda r: (-pop(r), r[1].lower(), r[0]))
    used_cc = sorted({r[8] for r in cities})
    assert len(cities) == TARGET_CITIES, len(cities)
    assert all(cc in countries for cc in used_cc), used_cc

    lines = [f"#WRCITIES1\t{len(cities)}\t{len(used_cc)}\t"
             "GeoNames cities5000+IO, CC BY 4.0, geonames.org"]
    for cc in used_cc:
        lines.append(f"C\t{cc}\t{countries[cc]}")
    for r in cities:
        name, ascii_name, cc = r[1], r[2], r[8]
        ascii_name = ALIAS_OVERRIDES.get(r[0], ascii_name)
        if ascii_name == name:
            ascii_name = ""
        lat = round(float(r[4]) * 100_000)
        lon = round(float(r[5]) * 100_000)
        capital = 1 if r[7] == "PPLC" else 0
        region = regions.get(f"{cc}.{r[10]}", "") if r[10] else ""
        if cc == HOME_CC:
            region = ID_REGIONS.get(region, region)
        if region == name:
            region = ""
        lines.append("\t".join([name, ascii_name, cc, region, str(lat),
                                str(lon), r[17], str(pop(r)), str(capital)]))
    raw = ("\n".join(lines) + "\n").encode("utf-8")
    comp = zlib.compressobj(9, zlib.DEFLATED, -15)
    blob = comp.compress(raw) + comp.flush()
    os.makedirs(os.path.dirname(out), exist_ok=True)
    with open(out, "wb") as f:
        f.write(blob)
    print(f"cities={len(cities)} countries={len(used_cc)} base={base} "
          f"home_ppla2={home} fill={fill} io={io_best[1]}")
    print(f"raw={len(raw)} deflate={len(blob)} -> {out}")


if __name__ == "__main__":
    main()
