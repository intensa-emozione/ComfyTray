use super::*;

pub const ICONS: u8 = 3;

// Segoe Fluent Icons ships with Windows 11. Map the original label before
// shortening it: two peripherals can have exactly the same battery reading.
pub fn icon(title: &str, kind: Accent) -> char {
    match kind {
        Accent::Battery(p) | Accent::SavedBattery(p) => match battery_base(title) {
            "Наушники" => '\u{e7f6}',
            "Мышь" => '\u{e962}',
            "Клавиатура" => '\u{e765}',
            _ if p >= 100 => '\u{e83f}',
            _ => char::from_u32(0xe850 + u32::from(p / 10)).unwrap(),
        },
        Accent::Cpu(_) => '\u{eea1}',
        Accent::Gpu(_) => '\u{e7f4}',      // Monitor
        Accent::Internet(_) => '\u{e774}', // Globe
        Accent::Vpn(_) => '\u{e705}',      // Shield with keyhole
        Accent::Language => '\u{f2b7}',
        Accent::Clock => '\u{e917}',
    }
}

impl Style {
    pub unsafe fn icon_font(self, height: i32, dpi: i32) -> HFONT {
        // Fluent glyphs occupy a square em; make them slightly larger
        // than the text, with grayscale antialiasing on curved edges.
        let size = px(self.font + 3, dpi).min(height).max(1);
        CreateFontW(
            -size,
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            1,
            0,
            0,
            ANTIALIASED_QUALITY.0.into(),
            0,
            w!("Segoe Fluent Icons"),
        )
    }

    // Both measurement and painting must agree on exactly where groups end.
    pub fn joined(self, a: Accent, b: Accent) -> bool {
        match self.design {
            1 | 6 => false,
            2 | 3 | 5 => true,
            _ => a.group() == b.group(),
        }
    }

    pub fn accent(self, kind: Accent) -> COLORREF {
        let original = accent_color(kind);
        if self.palette == 0 || original == rgb(245, 247, 251) {
            return original;
        }
        if self.palette == 3 {
            return rgb(245, 247, 251);
        }
        let (cool, middle, hot, positive, language) = if self.palette == 1 {
            (
                rgb(145, 178, 252),
                rgb(138, 219, 224),
                rgb(244, 145, 185),
                rgb(138, 225, 199),
                rgb(192, 174, 248),
            )
        } else {
            (
                rgb(195, 184, 235),
                rgb(246, 205, 141),
                rgb(244, 134, 115),
                rgb(199, 216, 148),
                rgb(236, 179, 161),
            )
        };
        match kind {
            Accent::Battery(p) | Accent::SavedBattery(p) => {
                gradient(p.into(), &[(0, hot), (50, middle), (100, positive)])
            }
            Accent::Cpu(Some(t)) | Accent::Gpu(Some(t)) => {
                gradient(t, &[(35, cool), (65, middle), (90, hot)])
            }
            Accent::Internet(Some(false)) => hot,
            Accent::Internet(_) | Accent::Vpn(_) => positive,
            Accent::Language => language,
            Accent::Clock => {
                if self.palette == 1 {
                    cool
                } else {
                    middle
                }
            }
            _ => original,
        }
    }

    pub fn compact(self, items: &mut [Item]) {
        if self.display == 0 || self.display == ICONS {
            return;
        }
        for (title, _, kind) in items {
            if self.display == 2 {
                title.clear();
            } else {
                match kind {
                    Accent::Battery(_) | Accent::SavedBattery(_) => {
                        let base = battery_base(title);
                        let suffix = &title[base.len()..];
                        let short = match base {
                            "Наушники" => "Науш.".into(),
                            "Клавиатура" => "Клав.".into(),
                            _ => base.chars().take(5).collect::<String>(),
                        };
                        *title = short + suffix;
                    }
                    Accent::Clock => *title = title.chars().take(5).collect(),
                    _ => {}
                }
            }
        }
    }

    pub fn blend(self, color: COLORREF, bg: COLORREF) -> COLORREF {
        if self.opacity == 255 {
            color
        } else {
            mix_color(bg, color, (u32::from(self.opacity) * 100 + 127) / 255)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_centers_match_visible_text() {
        let items = vec![
            ("23.12.2026".into(), "10:35".into(), Accent::Clock),
            ("Мышь".into(), "50%".into(), Accent::Battery(50)),
            ("Клавиатура".into(), "71%".into(), Accent::Battery(71)),
            ("Наушники".into(), "69%".into(), Accent::Battery(69)),
            ("CPU".into(), "61°C".into(), Accent::Cpu(Some(61))),
            ("GPU".into(), "43°C".into(), Accent::Gpu(Some(43))),
            ("".into(), "В сети".into(), Accent::Internet(Some(true))),
            ("VPN".into(), "вкл".into(), Accent::Vpn(Some(true))),
            ("".into(), "RU".into(), Accent::Language),
        ];
        let mut errors = Vec::new();
        for dpi in [96, 120, 144, 168, 192, 240] {
            for font in 11..=16 {
                let style = Style {
                    display: ICONS,
                    font,
                    ..Style::default()
                };
                let h = px(48, dpi);
                unsafe {
                    let (row, w) = styled_layout(items.clone(), px(1500, dpi), h, dpi, style);
                    assert_eq!(row.len(), items.len());
                    let mut info = BITMAPINFO::default();
                    info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
                    info.bmiHeader.biWidth = w;
                    info.bmiHeader.biHeight = -h;
                    info.bmiHeader.biPlanes = 1;
                    info.bmiHeader.biBitCount = 32;
                    let dc = CreateCompatibleDC(None);
                    let mut bits = std::ptr::null_mut();
                    let bmp =
                        CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
                    let old = SelectObject(dc, bmp);
                    draw_row(dc, &row, rgb(28, 28, 28), dpi, style, None);
                    let _ = GdiFlush();
                    let pixels = std::slice::from_raw_parts(bits.cast::<u32>(), (w * h) as usize);
                    // Measure ink, ignoring the dark card and faint antialiasing.
                    let center = |left: i32, right: i32| {
                        let lit = |y: &i32| {
                            pixels[(y * w + left) as usize..(y * w + right) as usize]
                                .iter()
                                .any(|pixel| (pixel >> 8) & 255 > 112)
                        };
                        (0..h).find(lit).unwrap() + (0..h).rfind(lit).unwrap() + 1
                    };
                    let value_font = make_font(px(font, dpi), 600);
                    let prev = SelectObject(dc, value_font);
                    for p in &row {
                        let left = p.bounds.left + p.pad;
                        let end = left + p.icon.unwrap().1;
                        let right = p.bounds.right - p.pad;
                        let split = right - measure_text(dc, &p.value);
                        let a = center(left, end);
                        let b = center(split, right);
                        if (a - b).abs() > 2 || (a - h).abs() > 2 || (b - h).abs() > 2 {
                            errors.push((dpi, font, p.accent, a - h, b - h));
                        }
                        if p.accent == Accent::Clock {
                            let date = center(end, split);
                            // Reported case: 175% scaling, 14 pt, even pixel heights.
                            if dpi == 168 && font == 14 {
                                assert_eq!((a, date, b), (h, h, h));
                            }
                            assert!(
                                (date - h).abs() <= 2
                                    && (a - date).abs() <= 2
                                    && (b - date).abs() <= 2,
                                "{dpi} {font}: clock {a}, date {date}, time {b}"
                            );
                        }
                    }
                    SelectObject(dc, prev);
                    SelectObject(dc, old);
                    let _ = DeleteObject(value_font);
                    let _ = DeleteObject(bmp);
                    let _ = DeleteDC(dc);
                }
            }
        }
        assert!(
            errors.is_empty(),
            "DPI, font, card, icon and text offsets (half pixels): {errors:?}"
        );
    }

    #[test]
    #[ignore = "isolate process-wide GDI counts from parallel tests"]
    fn smooth_rows_release_graphics_objects() {
        use windows::Win32::System::Threading::{
            GetCurrentProcess, GetGuiResources, GR_GDIOBJECTS,
        };
        unsafe {
            let dc = CreateCompatibleDC(None);
            let bitmap = CreateBitmap(800, 144, 1, 32, None);
            let previous = SelectObject(dc, bitmap);
            let count = || GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS);
            let before = count();
            for frame in 0..500 {
                let pass = frame / settings::DESIGNS.len();
                let dpi = [96, 120, 144, 168, 192, 288][pass % 6];
                let style = Style {
                    display: ICONS,
                    design: (frame % settings::DESIGNS.len()) as u8,
                    ..Style::default()
                };
                let items = vec![
                    ("Мышь".into(), "8%!".into(), Accent::Battery(8)),
                    ("CPU".into(), "102°C".into(), Accent::Cpu(Some(102))),
                ];
                let (cards, _) = styled_layout(items, 800, px(48, dpi), dpi, style);
                let bg = if (pass / 6) % 2 == 0 {
                    rgb(32, 35, 38)
                } else {
                    rgb(240, 240, 240)
                };
                draw_row(dc, &cards, bg, dpi, style, Some(frame as u64 * 66));
            }
            let _ = GdiFlush();
            let after = count();
            SelectObject(dc, previous);
            let _ = DeleteObject(bitmap);
            let _ = DeleteDC(dc);
            assert!(
                before > 0 && after <= before + 2,
                "GDI: {before} -> {after}"
            );
        }
    }

    #[test]
    fn icon_clock_keeps_the_date() {
        let render = |date: &str| unsafe {
            styled_layout(
                vec![(date.into(), "10:35".into(), Accent::Clock)],
                600,
                84,
                168,
                Style {
                    display: ICONS,
                    font: 14,
                    ..Style::default()
                },
            )
        };
        let (clock, width) = render("23.12.2026");
        assert_eq!(clock[0].full_title, "23.12.2026");
        assert_eq!(clock[0].title, "23.12.2026");
        assert_eq!(clock[0].value, "10:35");
        assert!(clock[0].icon.is_some());
        assert!(width > render("").1 + px(50, 168));
    }

    #[test]
    fn windows_supplies_distinct_card_icons() {
        let battery = Accent::Battery(42);
        let mut codes = vec![
            icon("Мышь", battery),
            icon("Клавиатура", battery),
            icon("Наушники", battery),
            icon("CPU", Accent::Cpu(None)),
            icon("GPU", Accent::Gpu(None)),
            icon("", Accent::Internet(None)),
            icon("VPN", Accent::Vpn(None)),
            icon("", Accent::Language),
            icon("", Accent::Clock),
        ];
        codes.extend(
            (0..=100)
                .step_by(10)
                .map(|p| icon("Other", Accent::Battery(p))),
        );
        let codes: Vec<u16> = codes.into_iter().map(|c| c as u16).collect();
        let mut indices = vec![0u16; codes.len()];
        let style = Style {
            display: ICONS,
            ..Style::default()
        };
        unsafe {
            let dc = CreateCompatibleDC(None);
            let font = style.icon_font(30, 96);
            let old = SelectObject(dc, font);
            let count = GetGlyphIndicesW(
                dc,
                PCWSTR(codes.as_ptr()),
                codes.len() as i32,
                indices.as_mut_ptr(),
                GGI_MARK_NONEXISTING_GLYPHS,
            );
            SelectObject(dc, old);
            let _ = DeleteObject(font);
            let _ = DeleteDC(dc);
            assert_eq!(count as usize, codes.len());
        }
        assert!(indices.iter().all(|i| *i != 0 && *i != u16::MAX));
        indices.sort_unstable();
        indices.dedup();
        assert_eq!(indices.len(), codes.len());
    }

    #[test]
    fn compact_labels_distinguish_identical_devices() {
        let mut items = vec![
            ("Клавиатура №1".into(), "51%".into(), Accent::Battery(51)),
            ("Клавиатура №2".into(), "51%".into(), Accent::Battery(51)),
        ];
        Style {
            display: 1,
            ..Style::default()
        }
        .compact(&mut items);
        assert_eq!(items[0].0, "Клав. №1");
        assert_eq!(items[1].0, "Клав. №2");
    }

    #[test]
    fn icons_yield_to_values_before_cards_are_removed() {
        let items: Vec<Item> = ["Наушники", "Мышь", "Клавиатура"]
            .into_iter()
            .map(|s| (s.into(), "17%!".into(), Accent::Battery(17)))
            .collect();
        for dpi in [96, 120, 144, 168, 192, 240] {
            let render = |display, room| unsafe {
                styled_layout(
                    items.clone(),
                    room,
                    px(48, dpi),
                    dpi,
                    Style {
                        display,
                        ..Style::default()
                    },
                )
            };
            let (_, width) = render(2, px(500, dpi));
            let (narrow, used) = render(ICONS, width);
            assert!(used <= width);
            assert_eq!(narrow.len(), items.len());
            for (p, item) in narrow.iter().zip(&items) {
                assert!(p.title.is_empty());
                assert!(p.icon.is_none());
                assert_eq!(p.full_title, item.0);
                assert_eq!(p.value, item.1);
            }
        }
    }

    // Exercise the real GDI painter without changing profiles or moving the cursor.
    #[test]
    #[ignore = "writes a gallery of sample cards when COMFYTRAY_GALLERY is set"]
    fn design_gallery() {
        let Some(path) = std::env::var_os("COMFYTRAY_GALLERY") else {
            return;
        };
        let dpi = 144;
        let (w, h) = (px(1060, dpi), px(800, dpi));
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = w;
        info.bmiHeader.biHeight = -h;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let items = vec![
            ("Наушники".into(), "69%".into(), Accent::Battery(69)),
            ("Мышь".into(), "50%".into(), Accent::Battery(50)),
            ("Клавиатура".into(), "73%".into(), Accent::Battery(73)),
            ("CPU".into(), "68°C".into(), Accent::Cpu(Some(68))),
            ("GPU".into(), "51°C".into(), Accent::Gpu(Some(51))),
            ("".into(), "В сети".into(), Accent::Internet(Some(true))),
            ("VPN".into(), "вкл".into(), Accent::Vpn(Some(true))),
            ("".into(), "RU".into(), Accent::Language),
            ("23.12.2026".into(), "18:25".into(), Accent::Clock),
        ];
        unsafe {
            let dc = CreateCompatibleDC(None);
            let mut bits = std::ptr::null_mut();
            let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
            let old = SelectObject(dc, bmp);
            let bg = rgb(28, 29, 32);
            let brush = CreateSolidBrush(bg);
            FillRect(dc, &rect(0, 0, w, h), brush);
            let font = make_font(px(14, dpi), 600);
            let prev = SelectObject(dc, font);
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, rgb(183, 192, 209));
            for (i, (name, display)) in [
                ("Группы   ·   Стандартная палитра", 0),
                ("Отдельные карточки   ·   Холодная палитра", 0),
                ("Минимализм   ·   Тёплая палитра   ·   Короткие подписи", 1),
                ("Единая плашка   ·   Монохром   ·   Только значения", 2),
                ("Контур   ·   Стандартная палитра   ·   Значки", ICONS),
                ("Линии   ·   Холодная палитра   ·   Короткие подписи", 1),
                ("Капсулы   ·   Тёплая палитра   ·   Значки", ICONS),
                ("Метки   ·   Стандартная палитра   ·   Значки", ICONS),
            ]
            .into_iter()
            .enumerate()
            {
                let style = Style {
                    design: i as u8,
                    palette: [0, 1, 2, 3, 0, 1, 2, 0][i],
                    display,
                    ..Style::default()
                };
                let y = px(16 + 98 * i as i32, dpi);
                let x = px(24, dpi);
                SetTextColor(dc, rgb(183, 192, 209));
                let mut title: Vec<u16> = name.encode_utf16().collect();
                let heading = rect(x, y, w - x, y + px(26, dpi));
                smooth_text(dc, &mut title, heading, DT_LEFT, false);
                let (mut row, _) = styled_layout(items.clone(), w - x * 2, px(48, dpi), dpi, style);
                assert_eq!(row.len(), items.len());
                for p in &mut row {
                    p.bounds.left += x;
                    p.bounds.right += x;
                    p.bounds.top += y + px(26, dpi);
                    p.bounds.bottom += y + px(26, dpi);
                }
                draw_row(dc, &row, bg, dpi, style, None);
            }
            let _ = GdiFlush();
            let len = (w * h * 4) as u32;
            let mut bytes = b"BM".to_vec();
            for value in [
                54 + len,
                0,
                54,
                40,
                w as u32,
                (-h) as u32,
                1 | (32 << 16),
                0,
                len,
                0,
                0,
                0,
                0,
            ] {
                bytes.extend(value.to_le_bytes());
            }
            bytes.extend_from_slice(std::slice::from_raw_parts(bits.cast::<u8>(), len as usize));
            SelectObject(dc, prev);
            SelectObject(dc, old);
            let _ = DeleteObject(font);
            let _ = DeleteObject(brush);
            let _ = DeleteObject(bmp);
            let _ = DeleteDC(dc);
            fs::write(path, bytes).unwrap();
        }
    }

    #[test]
    fn custom_order_and_labels_survive_all_designs() {
        let items = vec![
            ("23.12.2026".into(), "17:35".into(), Accent::Clock),
            ("Клавиатура".into(), "17%!".into(), Accent::Battery(17)),
            ("GPU".into(), "64°C".into(), Accent::Gpu(Some(64))),
            ("Мышь".into(), "17%!".into(), Accent::Battery(17)),
            ("CPU".into(), "65°C".into(), Accent::Cpu(Some(65))),
        ];
        for dpi in [96, 120, 144, 168, 192, 240] {
            for design in 0..settings::DESIGNS.len() as u8 {
                for display in 0..=ICONS {
                    for font in [11, 16] {
                        let style = Style {
                            design,
                            display,
                            font,
                            ..Style::default()
                        };
                        for room in [25, 120, 220, 350, 1200] {
                            let available = px(room, dpi);
                            let (labels, width) = unsafe {
                                styled_layout(items.clone(), available, px(48, dpi), dpi, style)
                            };
                            assert!(width <= available);
                            if room == 1200 {
                                assert_eq!(labels.len(), items.len());
                                for (p, (name, value, kind)) in labels.iter().zip(&items) {
                                    assert_eq!(&p.full_title, name);
                                    assert_eq!(&p.value, value);
                                    assert_eq!(&p.accent, kind);
                                    if display == 2 {
                                        assert!(p.title.is_empty());
                                    } else if display == ICONS {
                                        assert_eq!(p.icon.unwrap().0, icon(name, *kind));
                                        assert_eq!(
                                            p.title,
                                            if *kind == Accent::Clock {
                                                name.as_str()
                                            } else {
                                                ""
                                            }
                                        );
                                    }
                                }
                            }
                            for pair in labels.windows(2) {
                                let gap = pair[1].bounds.left - pair[0].bounds.right;
                                assert!(gap >= 0);
                                assert_eq!(gap == 0, style.joined(pair[0].accent, pair[1].accent));
                            }
                        }
                    }
                }
            }
        }
    }
}
