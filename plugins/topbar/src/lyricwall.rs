//! Karaoke lyrics on the desktop: the current line large with a progress
//! sweep through it, the next line quiet underneath. The words come only
//! from the user's own local `.lrc` file (`winrust_common::live_wallpaper::
//! Lrc`, synced by the caller to the media session's position); a track
//! without one shows an honest empty state, never invented lines. The
//! layout arithmetic is pure and host-tested; only the paint at the bottom
//! touches Windows.

/// Where the pieces of the karaoke card sit inside a `w`x`h` box:
/// (x, y, width, height) each. The current line takes the upper middle,
/// the next line sits under it, and the progress bar runs along the bottom.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[cfg_attr(not(test), allow(dead_code))] // until desk.rs calls paint_lyrics (hook in the slice report)
pub(crate) struct KaraokeLayout {
    pub current: (i32, i32, i32, i32),
    pub next: (i32, i32, i32, i32),
    pub bar: (i32, i32, i32, i32),
    pub current_px: i32, // font size of the current line
    pub next_px: i32,
}

#[cfg_attr(not(test), allow(dead_code))] // until desk.rs calls paint_lyrics (hook in the slice report)
pub(crate) fn karaoke_layout(w: i32, h: i32) -> KaraokeLayout {
    let (w, h) = (w.max(80), h.max(60));
    let pad = (w / 16).clamp(10, 40);
    let inner = (w - 2 * pad).max(40);
    let bar_h = 4;
    let bar_y = h - pad.min(24) - bar_h;
    let current_h = (h * 42 / 100).max(28);
    let current_y = (h - current_h) / 3;
    let next_h = (h * 24 / 100).max(18);
    let next_y = (current_y + current_h + 6).min(bar_y - next_h).max(current_y + current_h);
    KaraokeLayout {
        current: (pad, current_y, inner, current_h),
        next: (pad, next_y, inner, next_h),
        bar: (pad, bar_y, inner, bar_h),
        current_px: (current_h * 62 / 100).clamp(16, 72),
        next_px: (next_h * 58 / 100).clamp(12, 40),
    }
}

/// The swept width of the progress bar / line highlight at `progress` 0..1.
#[cfg_attr(not(test), allow(dead_code))] // until desk.rs calls paint_lyrics (hook in the slice report)
pub(crate) fn sweep_w(full_w: i32, progress: f32) -> i32 {
    (full_w.max(0) as f32 * progress.clamp(0.0, 1.0)).round() as i32
}

/// Which plain (untimed) lines fit a box of `h` px at `line_px` each,
/// centred on the middle of the song block: (first index, count).
#[cfg_attr(not(test), allow(dead_code))] // until desk.rs calls paint_lyrics (hook in the slice report)
pub(crate) fn plain_window(total: usize, h: i32, line_px: i32) -> (usize, usize) {
    if total == 0 || line_px <= 0 {
        return (0, 0);
    }
    let fit = ((h.max(line_px)) / line_px).max(1) as usize;
    if total <= fit {
        return (0, total);
    }
    (0, fit) // untimed text has no position: the start of it, honestly
}


/// The one empty-state line for a track without lyrics, shared by the
/// karaoke card and the island's Music tab so the two never drift apart.
pub(crate) fn lyrics_empty_text() -> &'static str {
    t!(
        "Файла текста (.lrc) нет в папках музыки",
        "No lyrics file (.lrc) in your Music folders",
        ja: "ミュージックフォルダに歌詞ファイル (.lrc) がありません",
        pt: "Sem arquivo de letra (.lrc) nas pastas de música",
        zh: "音乐文件夹中没有歌词文件 (.lrc)",
        cs: "Ve složkách hudby není soubor s textem (.lrc)",
        es: "No hay archivo de letra (.lrc) en tus carpetas de música",
        de: "Keine Textdatei (.lrc) in den Musikordnern",
        fr: "Aucun fichier de paroles (.lrc) dans vos dossiers musique",
        tr: "Müzik klasörlerinde söz dosyası (.lrc) yok",
        tw: "音樂資料夾中沒有歌詞檔案 (.lrc)",
        ko: "음악 폴더에 가사 파일 (.lrc)이 없습니다"
    )
}

#[cfg(not(test))]
use super::*;
#[cfg(not(test))]
use winrust_common::live_wallpaper::LyricView;

#[cfg(not(test))]
#[cfg_attr(not(test), allow(dead_code))] // until desk.rs calls paint_lyrics (hook in the slice report)
unsafe fn font(px: i32, weight: i32) -> HFONT {
    CreateFontW(-px.max(1), 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 5, 0, wide(ui_face()).as_ptr())
}

#[cfg(not(test))]
#[cfg_attr(not(test), allow(dead_code))] // until desk.rs calls paint_lyrics (hook in the slice report)
unsafe fn line(dc: HDC, s: &str, r: RECT, c: u32, px: i32, weight: i32) {
    let f = font(px, weight);
    let old = SelectObject(dc, f);
    winrust_common::dwrite::draw_text(dc, s, r, c, DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS);
    SelectObject(dc, old);
    DeleteObject(f);
}

/// Paints the karaoke view into `r`. `title` is the track's name (shown in
/// the empty state so the card still says what is playing); `accent` is the
/// sweep colour (0 = the theme accent). The caller owns the card's
/// background and the repaint timer (250 ms while playing, none while
/// paused or switched off).
#[cfg(not(test))]
#[cfg_attr(not(test), allow(dead_code))] // until desk.rs calls paint_lyrics (hook in the slice report)
pub(crate) unsafe fn paint_lyrics(dc: HDC, r: RECT, view: &LyricView, title: &str, accent: u32) {
    let p = pal();
    let acc = if accent == 0 { p.accent } else { accent };
    // the bar's corner and the quiet parts' alpha follow the shared glass
    // tokens (radius 2 and full alpha at the defaults, so the card is
    // unchanged until a theme squares the corners or fades the bar)
    let tokens = winrust_common::style::glass_tokens();
    let bar_rad = (tokens.radius as f32 * 0.25).min(2.0);
    let quiet_a = tokens.surface_alpha as f32 / 255.0;
    let (w, h) = ((r.right - r.left).max(1), (r.bottom - r.top).max(1));
    let lay = karaoke_layout(w, h);
    let at = |b: (i32, i32, i32, i32)| RECT { left: r.left + b.0, top: r.top + b.1, right: r.left + b.0 + b.2, bottom: r.top + b.1 + b.3 };
    match view {
        LyricView::None => {
            // honest empty state: what is playing, and that no local lyrics
            // file was found for it (the fix is the user's own .lrc beside it)
            if !title.is_empty() {
                line(dc, title, at(lay.current), p.text, lay.next_px + 4, 600);
            }
            line(dc, lyrics_empty_text(), at(lay.next), p.dim, lay.next_px, 400);
        }
        LyricView::Plain(lines) => {
            let (first, count) = plain_window(lines.len(), h - 32, lay.next_px + 8);
            let step = lay.next_px + 8;
            let top = r.top + (h - step * count as i32) / 2;
            for (i, s) in lines.iter().skip(first).take(count).enumerate() {
                let y = top + step * i as i32;
                line(dc, s, RECT { left: r.left + 16, top: y, right: r.right - 16, bottom: y + step }, p.text, lay.next_px, 400);
            }
        }
        LyricView::BeforeFirst { next, .. } => {
            // the intro: the first line waits, dimmed, with an empty bar
            line(dc, next, at(lay.current), p.dim, lay.current_px, 600);
            mac::fill_round(dc, (r.left + lay.bar.0) as f32, (r.top + lay.bar.1) as f32, lay.bar.2 as f32, lay.bar.3 as f32, bar_rad, p.dim, 0.35 * quiet_a);
        }
        LyricView::Line { current, next, progress, .. } => {
            if current.is_empty() {
                // an instrumental gap in the file: three quiet dots, drawn
                let cy = r.top + lay.current.1 + lay.current.3 / 2;
                let cx = r.left + w / 2;
                for i in -1..=1 {
                    mac::fill_round(dc, (cx + i * 18 - 4) as f32, (cy - 4) as f32, 8.0, 8.0, 4.0, p.dim, 0.7 * quiet_a);
                }
            } else {
                // the sung part in the accent, the rest in the text colour:
                // the same line twice, the accent copy clipped to the sweep
                line(dc, current, at(lay.current), p.text, lay.current_px, 700);
                let swept = sweep_w(lay.current.2, *progress);
                if swept > 0 {
                    let saved = SaveDC(dc);
                    IntersectClipRect(dc, r.left + lay.current.0, r.top + lay.current.1, r.left + lay.current.0 + swept, r.top + lay.current.1 + lay.current.3);
                    line(dc, current, at(lay.current), acc, lay.current_px, 700);
                    RestoreDC(dc, saved);
                }
            }
            if let Some(next) = next {
                if !next.is_empty() {
                    line(dc, next, at(lay.next), p.dim, lay.next_px, 400);
                }
            }
            // the progress bar under it all
            mac::fill_round(dc, (r.left + lay.bar.0) as f32, (r.top + lay.bar.1) as f32, lay.bar.2 as f32, lay.bar.3 as f32, bar_rad, p.dim, 0.35 * quiet_a);
            let done = sweep_w(lay.bar.2, *progress);
            if done > 0 {
                mac::fill_round(dc, (r.left + lay.bar.0) as f32, (r.top + lay.bar.1) as f32, done as f32, lay.bar.3 as f32, bar_rad, acc, 1.0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_fits_the_box() {
        for (w, h) in [(340, 150), (800, 300), (1920, 1080), (80, 60), (10, 10)] {
            let l = karaoke_layout(w, h);
            for b in [l.current, l.next, l.bar] {
                assert!(b.0 >= 0 && b.1 >= 0 && b.2 > 0 && b.3 > 0, "{w}x{h}: {b:?}");
                assert!(b.0 + b.2 <= w.max(80) && b.1 + b.3 <= h.max(60), "{w}x{h}: {b:?}");
            }
            assert!(l.current.1 + l.current.3 <= l.next.1 + l.next.3);
            assert!(l.current_px >= l.next_px && l.next_px >= 12);
        }
        // a wallpaper-sized box gets wallpaper-sized type, capped
        assert_eq!(karaoke_layout(1920, 1080).current_px, 72);
        assert!(karaoke_layout(340, 150).current_px >= 24);
    }

    #[test]
    fn sweep_and_plain_window() {
        assert_eq!(sweep_w(200, 0.0), 0);
        assert_eq!(sweep_w(200, 0.5), 100);
        assert_eq!(sweep_w(200, 1.0), 200);
        assert_eq!(sweep_w(200, 2.0), 200); // clamped, never past the bar
        assert_eq!(sweep_w(-5, 0.5), 0);
        assert_eq!(plain_window(0, 300, 24), (0, 0));
        assert_eq!(plain_window(3, 300, 24), (0, 3));
        assert_eq!(plain_window(100, 120, 24), (0, 5));
        assert_eq!(plain_window(100, 10, 24), (0, 1)); // at least one line
    }
}
