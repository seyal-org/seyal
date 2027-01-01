use super::*;

#[test]
fn wide_lead_reserves_only_its_empty_next_cell() {
    let lead = Cell {
        text: "界".into(),
        flags: WIDE,
        ..Default::default()
    };
    let row = vec![lead, Cell::default(), Cell::default()];
    assert!(!is_wide_continuation(&row, 0));
    assert!(is_wide_continuation(&row, 1));
    assert!(!is_wide_continuation(&row, 2));
}

#[test]
fn old_wide_snapshot_is_clipped_after_horizontal_shrink() {
    let row = vec![Cell::default(); 100];
    assert_eq!(clipped_row(&row, 40).len(), 40);
    assert!(clipped_row(&row, 0).is_empty());
}

#[test]
fn font_family_uses_configured_fallback_when_primary_is_missing() {
    let mut db = fontdb::Database::new();
    assert_eq!(
        choose_font_family("Missing Face", "missing", &db),
        "monospace"
    );
    db.load_system_fonts();
    let fallback = db
        .faces()
        .flat_map(|face| face.families.iter().map(|(name, _)| name.clone()))
        .next()
        .unwrap_or_else(|| "monospace".into());
    assert_eq!(choose_font_family("Missing Face", &fallback, &db), fallback);
}

#[test]
fn a_long_cell_run_stays_on_one_unwrapped_line() {
    let mut fonts = FontSystem::new();
    let mut buffer = Buffer::new(&mut fonts, Metrics::new(12.0, 14.0));
    buffer.set_size(Some(8.0), Some(14.0));
    buffer.set_wrap(Wrap::None);
    buffer.set_text(
        "MMMM",
        &Attrs::new().family(Family::Monospace),
        Shaping::Advanced,
        None,
    );
    buffer.shape_until_scroll(&mut fonts, false);
    let runs = buffer.layout_runs().collect::<Vec<_>>();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].glyphs.len(), 4);
}

#[test]
fn shaped_wide_glyph_rasterizes_through_swash() {
    let mut db = fontdb::Database::new();
    db.load_system_fonts();
    remove_bitmap_only_faces(&mut db);
    let mut fonts = FontSystem::new_with_locale_and_db("en-US".to_owned(), db);
    let mut buffer = Buffer::new(&mut fonts, Metrics::new(14.04, 18.0));
    buffer.set_size(Some(16.8), Some(18.0));
    buffer.set_text(
        "界",
        &Attrs::new().family(Family::Monospace),
        Shaping::Advanced,
        None,
    );
    buffer.shape_until_scroll(&mut fonts, false);
    let run = buffer.layout_runs().next().unwrap();
    let glyph = run.glyphs[0].physical((0.0, run.line_y), 1.0);
    assert!(
        glyph.y > 0,
        "glyph was not placed on the baseline: {glyph:?}"
    );
    let image = SwashCache::new()
        .get_image(&mut fonts, glyph.cache_key)
        .clone();
    assert!(image.is_some(), "failed to rasterize {:?}", glyph.cache_key);
}

#[test]
fn emoji_uses_color_glyph_image() {
    let mut db = fontdb::Database::new();
    db.load_system_fonts();
    remove_bitmap_only_faces(&mut db);
    // The family the painter draws cells with under the default settings, not the bare alias: the
    // alias tries every monospaced face first, and some of those hold outline emoji.
    let family = choose_font_family("monospace", "", &db);
    let mut fonts = FontSystem::new_with_locale_and_db("en-US".to_owned(), db);
    let mut buffer = Buffer::new(&mut fonts, Metrics::new(14.04, 18.0));
    buffer.set_size(Some(16.8), Some(18.0));
    buffer.set_text(
        "🦀",
        &Attrs::new().family(terminal_family(&family)),
        Shaping::Advanced,
        None,
    );
    buffer.shape_until_scroll(&mut fonts, false);
    let glyph = buffer.layout_runs().next().unwrap().glyphs[0].physical((0.0, 0.0), 1.0);
    let image = SwashCache::new()
        .get_image(&mut fonts, glyph.cache_key)
        .clone();
    assert!(
        image.is_some(),
        "failed to rasterize emoji {:?}",
        glyph.cache_key
    );
    assert_eq!(image.unwrap().content, SwashContent::Color);
}

#[test]
fn atlas_shelves_pack_rows_and_reject_overflow() {
    let mut shelf = Shelf {
        x: 1,
        y: 1,
        height: 0,
    };
    assert_eq!(GlyphAtlas::allocate(&mut shelf, 10, 5), Some((1, 1)));
    assert_eq!(
        GlyphAtlas::allocate(&mut shelf, GlyphAtlas::SIZE - 4, 5),
        Some((1, 7))
    );
    assert_eq!(GlyphAtlas::allocate(&mut shelf, GlyphAtlas::SIZE, 1), None);
}

#[test]
fn instance_builder_preserves_cell_geometry_and_selection_colors() {
    let cell = Cell {
        text: "界".into(),
        fg: Rgb(1, 2, 3),
        bg: Rgb(4, 5, 6),
        flags: WIDE | SELECTED,
    };
    let instance = make_instance(3, 2, (8.0, 16.0), &cell, Rgb(0, 0, 0));
    assert_eq!(instance.rect, [24.0, 32.0, 8.0, 16.0]);
    assert_eq!(instance.background, rgba(Rgb(58, 73, 118), 1.0));
    assert_eq!(instance.foreground, rgba(Rgb(248, 249, 255), 1.0));
    assert_eq!(instance.flags, (WIDE | SELECTED) as u32);
}

#[test]
fn faint_foreground_is_lighter_on_light_and_darker_on_dark_backgrounds() {
    let luma = |c: Rgb| u32::from(c.0) + u32::from(c.1) + u32::from(c.2);
    for (fg, bg) in [
        (Rgb(20, 20, 20), Rgb(250, 250, 250)),
        (Rgb(230, 230, 230), Rgb(10, 10, 10)),
    ] {
        let cell = |flags| Cell {
            text: "a".into(),
            fg,
            bg,
            flags,
        };
        let plain = make_instance(0, 0, (8.0, 16.0), &cell(0), bg);
        let faint = make_instance(0, 0, (8.0, 16.0), &cell(FAINT), bg);
        assert_eq!(plain.foreground, rgba(fg, 1.0));
        let dimmed = faint_fg(fg, bg);
        // The colour the glyph is drawn in is the same shared derivation.
        assert_eq!(text_fg(&cell(FAINT), bg), dimmed);
        assert_eq!(text_fg(&cell(0), bg), fg);
        assert_eq!(faint.foreground, rgba(dimmed, 1.0));
        // Closer to the background than the plain foreground, roughly half way.
        let gap = |c: Rgb| luma(c).abs_diff(luma(bg));
        assert!(gap(dimmed) < gap(fg) && gap(dimmed).abs_diff(gap(fg) / 2) <= 3);
    }
}

#[test]
fn pixel_scene_composites_with_positioned_terminal_on_gpu() {
    let (mut painter, adapter, hardware) = match pollster::block_on(create_headless()) {
        Ok(gpu) => gpu,
        Err(error) => {
            crate::test_support::skipped(&format!("pixel UI GPU test: {error}"));
            return;
        }
    };
    eprintln!(
        "pixel UI adapter: {} ({:?}, hardware={hardware})",
        adapter.name, adapter.backend
    );
    let size = (72, 60);
    painter.resize(size.0, size.1, 2.0, 2, 1);
    let high_dpi = painter.cell_px;
    let normal = painter.measure_cells(1.0);
    assert!(high_dpi.0 > normal.0 && high_dpi.1 > normal.1);
    assert_eq!((high_dpi.0.fract(), high_dpi.1.fract()), (0.0, 0.0));
    painter.measure_cells(2.0);

    let red = Rgb(160, 32, 32);
    let backdrop = [30, 95, 60, 255];
    let blue = [40, 60, 180, 255];
    let screen = Screen {
        cols: 2,
        rows: vec![vec![
            Cell {
                text: "X".into(),
                fg: Rgb(255, 255, 255),
                bg: red,
                flags: seyal_protocol::screen::HYPERLINK,
            },
            Cell::default(),
        ]],
        cursor: Some(seyal_protocol::screen::Cursor { x: 0, y: 0 }),
        cursor_style: CursorStyle::Bar,
        ..Screen::default()
    };
    painter.upload_rows_positioned(&screen, &[0], &[Some([16.0, 4.0]), None]);

    let mut underlay = UiScene::default();
    underlay.shape(UiShape {
        rect: [0.0, 0.0, 36.0, 30.0],
        fill: backdrop,
        ..UiShape::default()
    });
    painter.set_underlay(&underlay, 2.0);

    let mut ui = UiScene::default();
    ui.shape(UiShape {
        rect: [3.0, 4.0, 10.0, 8.0],
        fill: blue,
        border: [230, 220, 40, 255],
        radii: [3.0, 0.0, 0.0, 0.0],
        ..UiShape::default()
    });
    ui.shape(UiShape {
        rect: [20.0, 8.0, 10.0, 7.0],
        radii: [2.0; 4],
        shadow: 2.0,
        ..UiShape::default()
    });
    ui.start_overlay();
    ui.start_popover();
    ui.set_pane_transform([0.0, 0.0, 1.0, 1.0]);
    crate::app::tokens::with_small_text(|| {
        ui.text(UiText {
            rect: [18.0, 20.0, 15.0, 7.0],
            text: "Wide text needs ellipsis".into(),
            color: [255; 4],
            size: 9.0,
            weight: true,
            align_right: true,
            caret: true,
            must_fit: false,
            ..Default::default()
        })
    });
    painter.set_ui(&ui, 2.0);
    let rgba = painter.render_rgba(size, &screen).unwrap();
    let pixel = |x, y| {
        let start = ((y * size.0 + x) * 4) as usize;
        &rgba[start..start + 4]
    };

    // The cell starts at y = 4 and is `cell_px.1` tall (it depends on the font: taller on macOS
    // than with DejaVu Sans Mono), so sample two rows above its bottom edge.
    let row = 4 + high_dpi.1 as u32 - 2;
    let col = 16 + high_dpi.0 as u32 - 4;
    assert!(row < size.1);
    assert_eq!(pixel(1, 35), backdrop);
    assert_eq!(pixel(col, row), [red.0, red.1, red.2, 255]);
    assert_ne!(pixel(17, row), [red.0, red.1, red.2, 255]);
    assert!((8..32).any(|y| (21..30).any(|x| pixel(x, y)[1] > 60)));
    assert_eq!(pixel(21, 20), blue);
    assert_eq!(pixel(13, 8), [230, 220, 40, 255]);
    assert_ne!(pixel(6, 8), [230, 220, 40, 255]);
    assert_eq!(pixel(48, 22), backdrop);
    assert!(pixel(38, 22)[1] < backdrop[1]);
    assert!((40..54).any(|y| (36..66).any(|x| pixel(x, y)[0] > 120)));
    assert!((36..66).all(|x| pixel(x, 54) == backdrop));
    assert!((40..54).all(|y| pixel(66, y) == backdrop));

    painter.set_ui(&ui.clone(), 2.0);
    assert_eq!(rgba, painter.render_rgba(size, &screen).unwrap());
    painter.rebuild_terminal_atlas(&screen);
    assert_eq!(rgba, painter.render_rgba(size, &screen).unwrap());
}

#[test]
fn blank_instance_uses_background_without_a_glyph() {
    let instance = blank_instance(Rgb(7, 8, 9));
    assert_eq!(instance.rect, [0.0; 4]);
    assert_eq!(instance.background, rgba(Rgb(7, 8, 9), 1.0));
    assert_eq!(instance.foreground, instance.background);
    assert_eq!(instance.flags, 0);
}

fn approval_scene(rect: UiRect, text: &str) -> UiScene {
    let mut ui = UiScene::default();
    ui.start_popover();
    ui.set_pane_transform([0.0, 0.0, 1.0, 1.0]);
    ui.text(UiText {
        rect,
        text: text.into(),
        color: [255; 4],
        size: crate::app::approval::SIZE,
        must_fit: true,
        ..UiText::default()
    });
    ui
}

/// The approval layout is only as safe as its width assumption. The renderer measures the face
/// it loaded (wiring checked here), and approval text it still has to cut is reported, so the
/// request cannot be approved from that frame.
#[test]
fn approval_text_is_measured_at_start_up_and_a_cut_row_is_reported() {
    let (mut painter, _adapter, _hardware) = match pollster::block_on(create_headless()) {
        Ok(gpu) => gpu,
        Err(error) => {
            crate::test_support::skipped(&format!("approval GPU test: {error}"));
            return;
        }
    };
    // After construction the advance covers the widest glyph of the face the UI draws with.
    let family = painter.ui.family().map(str::to_owned);
    let widest = ui_gpu::widest_ascii_em(&mut painter.font_system, family.as_deref()).0;
    assert!(
        crate::app::approval::advance() >= crate::app::approval::SIZE * widest,
        "advance {} for a face with a widest glyph of {widest} em",
        crate::app::approval::advance()
    );
    painter.resize(400, 60, 1.0, 2, 1);
    let screen = Screen {
        cols: 2,
        rows: vec![vec![Cell::default(), Cell::default()]],
        ..Screen::default()
    };
    painter.upload_rows_positioned(&screen, &[0], &[None, None]);
    let size = (400, 60);
    painter.set_ui(&approval_scene([4.0, 4.0, 380.0, 20.0], "short row"), 1.0);
    painter.render_rgba(size, &screen).unwrap();
    assert!(
        !painter.approval_clipped(),
        "a row that fits is not reported"
    );
    painter.set_ui(
        &approval_scene(
            [4.0, 4.0, 40.0, 20.0],
            "this approval row is far too wide for it",
        ),
        1.0,
    );
    painter.render_rgba(size, &screen).unwrap();
    assert!(painter.approval_clipped(), "a cut approval row is reported");
}

#[test]
fn block_glyphs_follow_the_cell_size_and_the_ui_keeps_baseline_glyphs() {
    let (mut painter, _adapter, _hardware) = match pollster::block_on(create_headless()) {
        Ok(gpu) => gpu,
        Err(error) => {
            crate::test_support::skipped(&format!("block glyph size GPU test: {error}"));
            return;
        }
    };
    let block = |text: &str| Cell {
        text: text.into(),
        fg: Rgb(255, 255, 255),
        bg: Rgb(0, 0, 0),
        flags: 0,
    };
    let key = painter.shape_cluster(&block("\u{2588}"), false).unwrap()[0].cache_key;
    let draw = |painter: &mut GpuPainter, size: (i32, i32), exact: bool, ch: char| {
        painter
            .glyph_atlas
            .rasterize(
                &painter.queue,
                &mut painter.font_system,
                &mut painter.swash_cache,
                key,
                ch,
                CellFit { size, exact },
            )
            .unwrap()
    };
    // A line-height change keeps the font size, so the atlas is not rebuilt: each block glyph must
    // still come out at the cell size it was asked for, never the size it was first drawn at.
    let tall = draw(&mut painter, (10, 22), true, '\u{2588}');
    let short = draw(&mut painter, (10, 18), true, '\u{2588}');
    assert_eq!((tall.width, tall.height), (10, 22));
    assert_eq!((short.width, short.height), (10, 18));
    assert_eq!(draw(&mut painter, (10, 22), true, '\u{2588}').height, 22);
    // Text the UI lays out on a baseline never takes the cell-aligned drawing while the font has
    // the glyph; the Find bar caret is one of these.
    let ui_key = painter.shape_cluster(&block("\u{258f}"), false).unwrap()[0].cache_key;
    let font_has_it = painter
        .font_system
        .get_font(ui_key.font_id, ui_key.font_weight)
        .is_some_and(|f| f.as_swash().charmap().map('\u{258f}') != 0);
    let caret = painter
        .glyph_atlas
        .rasterize(
            &painter.queue,
            &mut painter.font_system,
            &mut painter.swash_cache,
            ui_key,
            '\u{258f}',
            CellFit {
                size: (10, 22),
                exact: false,
            },
        )
        .unwrap();
    eprintln!(
        "font has U+258F: {font_has_it}, caret procedural: {}",
        caret.procedural
    );
    assert_eq!(
        caret.procedural, !font_has_it,
        "the UI path draws it itself only when the font has no glyph"
    );
}

/// A sweeping light and a pulse are driven by the frame clock alone: the same scene drawn at
/// two clock values differs on the GPU, with no change to the scene or a rebuild.
#[test]
fn signal_motion_is_driven_by_the_frame_clock_on_the_gpu() {
    use super::Motion;
    let (mut painter, _, _) = match pollster::block_on(create_headless()) {
        Ok(gpu) => gpu,
        Err(error) => {
            crate::test_support::skipped(&format!("signal motion GPU test: {error}"));
            return;
        }
    };
    let size = (100, 40);
    painter.resize(size.0, size.1, 1.0, 2, 1);
    let screen = Screen::default();
    let mut ui = UiScene::default();
    ui.shape(UiShape {
        rect: [0.0, 4.0, 100.0, 8.0],
        fill: [255, 255, 255, 255],
        motion: Motion::Sweep,
        ..UiShape::default()
    });
    ui.shape(UiShape {
        rect: [0.0, 20.0, 100.0, 8.0],
        fill: [255, 255, 255, 255],
        motion: Motion::Pulse,
        ..UiShape::default()
    });
    painter.set_ui(&ui, 1.0);
    let mut frame = |clock: f32| {
        let target = FrameTexture::new(&painter, size, false);
        painter
            .render_animated(
                &target.view,
                None,
                &screen,
                true,
                FrameAnimation {
                    cursor_transform: [0.0, 0.0, 1.0, 1.0, 1.0],
                    pane_progress: 1.0,
                    swap_fade: false,
                    popover_origin: [0.0; 2],
                    popover_progress: 1.0,
                    popover_opening: true,
                    popover_raw: 1.0,
                    popover_drop: false,
                    clock,
                },
            )
            .unwrap();
        target
            .readback(&painter.device, &painter.queue)
            .unwrap()
            .pixels()
            .unwrap()
    };
    let at = |rgba: &[u8], x: u32, y: u32| rgba[((y * size.0 + x) * 4) as usize];
    // Sweep: the light is at the left edge at clock 0 and the middle at clock 1.
    let start = frame(0.0);
    let middle = frame(1.0);
    assert!(
        at(&start, 3, 8) > at(&start, 50, 8) + 60,
        "light starts at the left"
    );
    assert!(
        at(&middle, 50, 8) > at(&middle, 3, 8) + 60,
        "light moves to the middle"
    );
    // Pulse: brightest a quarter period in (0.3125 s), dimmest at three quarters.
    let high = at(&frame(0.3125), 50, 24);
    let low = at(&frame(0.9375), 50, 24);
    assert!(
        high > low + 40,
        "pulse varies with the clock: {high} vs {low}"
    );
    // Same clock, same pixels: nothing else changes the frame.
    assert_eq!(frame(0.3125), frame(0.3125));
}

/// Gradient fill, the inner top highlight and offset drop shadows (design system §2, §10).
#[test]
fn raised_shapes_draw_gradient_highlight_and_offset_shadow_on_gpu() {
    let (mut painter, adapter, hardware) = match pollster::block_on(create_headless()) {
        Ok(gpu) => gpu,
        Err(error) => {
            crate::test_support::skipped(&format!("raised shape GPU test: {error}"));
            return;
        }
    };
    eprintln!(
        "raised shape adapter: {} (hardware={hardware})",
        adapter.name
    );
    let size = (120, 80);
    painter.resize(size.0, size.1, 1.0, 2, 1);
    let backdrop = [200, 200, 200, 255];
    let mut underlay = UiScene::default();
    underlay.shape(UiShape {
        rect: [0.0, 0.0, 120.0, 80.0],
        fill: backdrop,
        ..UiShape::default()
    });
    painter.set_underlay(&underlay, 1.0);
    let mut ui = UiScene::default();
    // A vertical gradient from white to black with a red top highlight and no border.
    ui.shape(UiShape {
        rect: [10.0, 10.0, 40.0, 40.0],
        fill: [255, 255, 255, 255],
        fill_end: Some([0, 0, 0, 255]),
        highlight: [255, 0, 0, 255],
        border: [0; 4],
        radii: [8.0; 4],
        ..UiShape::default()
    });
    // A flat card with one black shadow moved 10 px down and 6 px right, no blur.
    ui.shape(UiShape {
        rect: [70.0, 10.0, 30.0, 30.0],
        fill: [255, 255, 255, 255],
        border: [0; 4],
        shadows: [
            UiShadow {
                color: [0, 0, 0, 255],
                offset: [6.0, 10.0],
                blur: 0.0,
                spread: 0.0,
            },
            UiShadow::default(),
        ],
        ..UiShape::default()
    });
    painter.set_ui(&ui, 1.0);
    let screen = Screen {
        cols: 2,
        rows: vec![vec![Cell::default(), Cell::default()]],
        ..Screen::default()
    };
    let rgba = painter.render_rgba(size, &screen).unwrap();
    let pixel = |x: u32, y: u32| {
        let start = ((y * size.0 + x) * 4) as usize;
        [
            rgba[start],
            rgba[start + 1],
            rgba[start + 2],
            rgba[start + 3],
        ]
    };
    let luma = |p: [u8; 4]| u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2]);
    // Gradient: lighter near the top than near the bottom, through the middle column.
    assert!(
        luma(pixel(30, 16)) > luma(pixel(30, 30)) + 60,
        "{:?}",
        pixel(30, 16)
    );
    assert!(luma(pixel(30, 30)) > luma(pixel(30, 46)) + 60);
    // Highlight: the top inside edge is red; the bottom inside edge has no red tint.
    let top = pixel(30, 10);
    assert!(top[0] > 200 && top[1] < 120, "top edge {top:?}");
    let bottom = pixel(30, 49);
    assert!(bottom[0] < 40, "bottom edge {bottom:?}");
    // Shadow: dark below-right of the card where the card does not cover, untouched above-left.
    assert!(luma(pixel(98, 45)) < 60, "shadow {:?}", pixel(98, 45));
    assert_eq!(pixel(72, 8), backdrop, "no shadow above the card");
    assert_eq!(
        pixel(85, 25),
        [255, 255, 255, 255],
        "the card covers its own shadow"
    );
    // A flat shape with no new fields draws exactly as before: no gradient across it.
    assert_eq!(pixel(75, 12), pixel(75, 38));
}

/// The workspace orb is a lit sphere: a specular spot up and to the left of centre, a dark rim.
#[test]
fn the_workspace_orb_is_a_radial_sphere_with_a_specular_spot_on_gpu() {
    let (mut painter, _adapter, _hardware) = match pollster::block_on(create_headless()) {
        Ok(gpu) => gpu,
        Err(error) => {
            crate::test_support::skipped(&format!("orb GPU test: {error}"));
            return;
        }
    };
    let size = (176, 176);
    painter.resize(size.0, size.1, 1.0, 2, 1);
    let mut underlay = UiScene::default();
    underlay.shape(UiShape {
        rect: [0.0, 0.0, 176.0, 176.0],
        fill: [255, 255, 255, 255],
        ..UiShape::default()
    });
    painter.set_underlay(&underlay, 1.0);
    // One 88 px orb in a mid blue, drawn as the chrome draws it.
    let d = 88.0_f32;
    let mut ui = UiScene::default();
    crate::app::workspaces::orb(&mut ui, [88.0, 88.0], d, [63, 106, 246, 255]);
    painter.set_ui(&ui, 1.0);
    let screen = Screen {
        cols: 2,
        rows: vec![vec![Cell::default(), Cell::default()]],
        ..Screen::default()
    };
    let rgba = painter.render_rgba(size, &screen).unwrap();
    let luma = |x: i32, y: i32| {
        let i = ((y as u32 * size.0 + x as u32) * 4) as usize;
        0.2126 * f32::from(rgba[i])
            + 0.7152 * f32::from(rgba[i + 1])
            + 0.0722 * f32::from(rgba[i + 2])
    };
    // Peak luminance within a few pixels of (-0.16 d, -0.22 d) from the centre, and the range
    // across the disc.
    let (cx, cy) = (88, 88);
    let (sx, sy) = (cx + (-0.16 * d) as i32, cy + (-0.22 * d) as i32);
    let mut peak = 0.0_f32;
    for y in sy - 5..=sy + 5 {
        for x in sx - 5..=sx + 5 {
            peak = peak.max(luma(x, y));
        }
    }
    let mut low = 255.0_f32;
    let mut high = 0.0_f32;
    for y in 0..176 {
        for x in 0..176 {
            let (dx, dy) = ((x - cx) as f32, (y - cy) as f32);
            if (dx * dx + dy * dy).sqrt() < d * 0.5 - 2.0 {
                low = low.min(luma(x, y));
                high = high.max(luma(x, y));
            }
        }
    }
    assert!(peak >= 240.0, "specular peak {peak}");
    assert!(high - low >= 130.0, "luminance range {}", high - low);
}

/// Renders one chrome icon in dark grey on white at `scale`, returning the grey levels of a
/// 64 x 64 logical-point area (icon centred at the fractional point `centre`).
fn icon_grays(
    kind: crate::app::chrome::Icon,
    scale: f32,
    centre: [f32; 2],
) -> Option<(usize, Vec<u8>)> {
    let (mut painter, _adapter, _hardware) = match pollster::block_on(create_headless()) {
        Ok(gpu) => gpu,
        Err(error) => {
            crate::test_support::skipped(&format!("icon GPU test: {error}"));
            return None;
        }
    };
    let side = (64.0 * scale) as u32;
    painter.resize(side, side, 1.0, 2, 1);
    let mut underlay = UiScene::default();
    underlay.shape(UiShape {
        rect: [0.0, 0.0, 64.0, 64.0],
        fill: [255, 255, 255, 255],
        ..UiShape::default()
    });
    painter.set_underlay(&underlay, scale);
    let mut ui = UiScene::default();
    crate::app::chrome::icon(&mut ui, centre, kind, [40, 40, 40, 255]);
    painter.set_ui(&ui, scale);
    let screen = Screen {
        cols: 2,
        rows: vec![vec![Cell::default(), Cell::default()]],
        ..Screen::default()
    };
    let rgba = painter.render_rgba((side, side), &screen).unwrap();
    let gray = rgba.chunks(4).map(|p| p[0]).collect();
    Some((side as usize, gray))
}

fn ink(v: u8) -> f32 {
    ((255.0 - f32::from(v)) / (255.0 - 40.0)).clamp(0.0, 1.0)
}

/// A diagonal stroke (the close cross) is one instance: its width is the same on every row, at both scales and
/// at fractional centres.
#[test]
fn the_close_stroke_has_a_steady_width_on_every_row_on_gpu() {
    // Whole-scale cases only: at 1x the measured stretch is a single row.
    for scale in [2.0_f32, 3.0] {
        for centre in [[32.0, 32.0], [32.3, 31.7]] {
            let Some((side, gray)) = icon_grays(crate::app::chrome::Icon::Close, scale, centre)
            else {
                return;
            };
            // The upper-left arm of the close cross, left of the centre line, from 1.4 to 3.0
            // points above the centre: clear of the crossing and of the round end cap.
            let cx = (centre[0] * scale) as usize;
            let left = ((centre[0] - 7.0) * scale) as usize;
            let top = ((centre[1] - 3.0) * scale).ceil() as usize;
            let bottom = ((centre[1] - 1.4) * scale) as usize;
            let widths: Vec<f32> = (top..bottom)
                .map(|y| (left..cx).map(|x| ink(gray[y * side + x])).sum())
                .collect();
            assert!(widths.len() >= 2, "arm rows: {}", widths.len());
            let body = &widths[..];
            let mean = body.iter().sum::<f32>() / body.len() as f32;
            let sd =
                (body.iter().map(|w| (w - mean).powi(2)).sum::<f32>() / body.len() as f32).sqrt();
            assert!(
                sd <= 0.5,
                "scale {scale} centre {centre:?}: sd {sd:.2} of {body:?}"
            );
        }
    }
}

/// The "+" bars sit on whole device pixels: at most one partially covered column per side.
#[test]
fn the_plus_bars_land_on_device_pixels_on_gpu() {
    for scale in [1.0_f32, 2.0] {
        let Some((side, gray)) = icon_grays(crate::app::chrome::Icon::Add, scale, [32.37, 31.62])
        else {
            return;
        };
        // A row through the vertical bar, clear of the horizontal bar.
        let y = (31.62 * scale) as usize - (3.0 * scale) as usize;
        let row: Vec<f32> = (0..side).map(|x| ink(gray[y * side + x])).collect();
        let partial = row.iter().filter(|v| **v > 0.08 && **v < 0.92).count();
        assert!(
            partial <= 2,
            "scale {scale}: {partial} partial columns in {row:?}"
        );
    }
}
