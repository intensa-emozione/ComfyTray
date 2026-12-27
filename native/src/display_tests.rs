use super::*;

// Simulate the taskbar being to the left of or above the primary monitor.
// Includes 4:3, 16:10, 16:9, ultrawide, portrait, and UHD displays.
pub(crate) const DISPLAYS: &[(i32, i32, i32)] = &[
    (1024, 768, 96),
    (1280, 720, 96),
    (1280, 720, 192),
    (1280, 720, 216),
    (1280, 800, 120),
    (1366, 768, 144),
    (1600, 1200, 144),
    (1920, 1080, 120),
    (1920, 1200, 168),
    (2560, 1440, 168),
    (3440, 1440, 144),
    (1080, 1920, 192),
    (3840, 2160, 192),
    (3840, 2160, 288),
];

#[test]
fn taskbar_cards_fit_hd_through_uhd() {
    let items = vec![
        ("Наушники".into(), "17%!".into(), Accent::Battery(17)),
        ("Мышь".into(), "100%".into(), Accent::Battery(100)),
        ("CPU".into(), "102°C".into(), Accent::Cpu(Some(102))),
        ("GPU".into(), "84°C".into(), Accent::Gpu(Some(84))),
        ("VPN".into(), "вкл".into(), Accent::Vpn(Some(true))),
        (String::new(), "RU".into(), Accent::Language),
    ];
    for &(width, height, dpi) in DISPLAYS {
        let bar_height = px(48, dpi);
        for style in (0..settings::DESIGNS.len()).flat_map(|design| {
            (0..=appearance::ICONS).map(move |display| Style {
                design: design as u8,
                display,
                ..Style::default()
            })
        }) {
            for room in [width / 3, width - px(120, dpi)] {
                let (cards, used) =
                    unsafe { styled_layout(items.clone(), room, bar_height, dpi, style) };
                assert!(used <= room && used >= 0);
                assert!(
                    !cards.is_empty(),
                    "{width}x{height} at {dpi} dpi, {room}px available"
                );
                assert!(cards.iter().any(|card| card.accent == Accent::Language));
                let mut end = 0;
                for card in cards {
                    let b = card.bounds;
                    assert!(end <= b.left && b.left < b.right && b.right <= used);
                    assert!(b.top >= 0 && b.top < b.bottom && b.bottom <= bar_height);
                    end = b.right;
                }
            }
        }
    }
}

#[test]
fn partial_temperature_paint_matches_a_full_frame() {
    unsafe fn render(row: &[Pill], area: RECT, style: Style, dpi: i32) -> Vec<u32> {
        let w = area.right - area.left;
        let h = area.bottom - area.top;
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = w;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biHeight = -h;
        let dc = CreateCompatibleDC(None);
        let mut data = std::ptr::null_mut();
        let image = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut data, None, 0).unwrap();
        let old = SelectObject(dc, image);
        let bg = rgb(32, 34, 41);
        let _ = SetViewportOrgEx(dc, -area.left, -area.top, None);
        let brush = CreateSolidBrush(transparent_key(bg));
        FillRect(dc, &area, brush);
        draw_row(dc, row, bg, dpi, style, None);
        let _ = GdiFlush();
        let pixels = std::slice::from_raw_parts(data.cast::<u32>(), (w * h) as usize).to_vec();
        SelectObject(dc, old);
        let _ = DeleteObject(brush);
        let _ = DeleteObject(image);
        let _ = DeleteDC(dc);
        pixels
    }
    for dpi in [96, 168] {
        for design in 0..settings::DESIGNS.len() as u8 {
            let style = Style {
                display: appearance::ICONS,
                design,
                ..Style::default()
            };
            let mut values = vec![
                ("Мышь".into(), "51%".into(), Accent::Battery(51)),
                ("CPU".into(), "49°C".into(), Accent::Cpu(Some(49))),
                ("GPU".into(), "45°C".into(), Accent::Gpu(Some(45))),
            ];
            let h = px(48, dpi);
            unsafe {
                let (mut row, w) = styled_layout(values.clone(), px(600, dpi), h, dpi, style);
                let area = rect(0, 0, w, h);
                let mut pixels = render(&row, area, style, dpi);
                values[1] = ("CPU".into(), "91°C".into(), Accent::Cpu(Some(91)));
                let dirty = update_values(&mut row, &values).unwrap();
                let patch = render(&row, dirty, style, dpi);
                let stride = (dirty.right - dirty.left) as usize;
                for (i, line) in patch.chunks_exact(stride).enumerate() {
                    let start = ((dirty.top + i as i32) * w + dirty.left) as usize;
                    pixels[start..start + stride].copy_from_slice(line);
                }
                let expected = render(&row, area, style, dpi);
                let errors = pixels
                    .iter()
                    .zip(expected)
                    .filter(|(a, b)| **a != *b)
                    .count();
                assert_eq!(errors, 0, "design {design}, dpi {dpi}");
            }
        }
    }
}
