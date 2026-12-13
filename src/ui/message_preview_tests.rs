use std::sync::Arc;

use image::{DynamicImage, ImageBuffer, Rgba};
use ratatui::{
    Terminal,
    backend::TestBackend,
    crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers, MouseEvent, MouseEventKind},
    layout::{Rect, Size},
    style::Color,
};
use ratatui_image::{
    FontSize,
    picker::{Picker, ProtocolType},
    protocol::Protocol,
};
use whatsrust as wr;

use super::message_preview_cache::{StackPreviewCache, bounded_source};
use crate::app::{
    FileMeta, Metadata,
    actions::{ConversationMode, FocusPane},
    events::MediaRenderPlan,
    read_receipts::VisibilityPlan,
    test_support::{FixedClock, RecordingNotifier, TestApp},
};

fn pixels(rgb: [u8; 3]) -> DynamicImage {
    ImageBuffer::from_pixel(240, 240, Rgba([rgb[0], rgb[1], rgb[2], 255])).into()
}

fn fixture(sent: bool, count: usize) -> TestApp {
    let mut app = TestApp::new();
    let chat: wr::JID = "stack@example.test".to_owned().into();
    let colors = [[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 0]];
    for (index, color) in colors.into_iter().take(count).enumerate() {
        let id: wr::MessageId = format!("item-{index}").into();
        let path: Arc<str> = format!("{index}.png").into();
        app.add_message(wr::Message {
            info: wr::MessageInfo {
                id: id.clone(),
                chat: chat.clone(),
                sender: "alice@example.test".to_owned().into(),
                timestamp: 1_700_000_000 + index as i64,
                is_from_me: sent,
                mentions_self: false,
                quote_id: None,
                read_by: 0,
                forwarding: Default::default(),
            },
            message: wr::MessageContent::File(wr::FileContent {
                path: path.clone(),
                kind: if index % 2 == 0 {
                    wr::FileKind::Image
                } else {
                    wr::FileKind::Video
                },
                caption: Some(format!("caption-{index}").into()),
                ..Default::default()
            }),
        });
        let source = bounded_source(&pixels(color));
        app.cache_file_preview(
            id,
            path.clone(),
            Picker::halfblocks().new_resize_protocol((*source).clone()),
        );
        app.stack_previews.install(path, source);
    }
    app.open_chat = Some(chat);
    app.focus_pane = FocusPane::Conversation;
    app.conversation_mode = ConversationMode::MessageNavigation;
    app.message_list_state.select(Some(0));
    app
}

fn draw(app: &mut TestApp, width: u16, height: u16) -> (ratatui::buffer::Buffer, VisibilityPlan) {
    draw_with_picker(app, width, height, &mut Picker::halfblocks())
}

fn draw_with_picker(
    app: &mut TestApp,
    width: u16,
    height: u16,
    picker: &mut Picker,
) -> (ratatui::buffer::Buffer, VisibilityPlan) {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    let mut visibility = VisibilityPlan::default();
    terminal
        .draw(|frame| {
            super::render_messages_with_plan(
                frame,
                app,
                &mut MediaRenderPlan::default(),
                &mut visibility,
                Rect::new(0, 0, width, height),
            );
        })
        .unwrap();
    // Deterministically complete only worker preparation, never bypass rendering.
    while let Some(work) = app.stack_previews.take_work() {
        let results = work.prepare(picker);
        app.stack_previews.finish(results);
    }
    terminal
        .draw(|frame| {
            super::render_messages_with_plan(
                frame,
                app,
                &mut MediaRenderPlan::default(),
                &mut visibility,
                Rect::new(0, 0, width, height),
            );
        })
        .unwrap();
    (terminal.backend().buffer().clone(), visibility)
}

#[test]
fn whatsapp_style_message_alignment_is_opt_in() {
    for (settings, enabled, width) in [
        (None, false, 80),
        (Some("whatsapp_style_messages=disable\n"), false, 80),
        (Some("whatsapp_style_messages=invalid\n"), false, 80),
        (Some("whatsapp_style_messages=enable\n"), true, 80),
        (Some("whatsapp_style_messages=enable\n"), true, 8),
    ] {
        let mut app = TestApp::with_settings_and_ports(
            settings,
            FixedClock::new(1_700_000_000),
            RecordingNotifier::default(),
        );
        let chat: wr::JID = "alignment@example.test".to_owned().into();
        for (index, (name, text, sent)) in [
            ("outgoing", "◊ outgoing", true),
            ("incoming", "◆ incoming", false),
        ]
        .into_iter()
        .enumerate()
        {
            app.add_message(wr::Message {
                info: wr::MessageInfo {
                    id: name.to_owned().into(),
                    chat: chat.clone(),
                    sender: format!("{name}@example.test").into(),
                    timestamp: 1_700_000_000 + index as i64,
                    is_from_me: sent,
                    mentions_self: false,
                    quote_id: None,
                    read_by: 0,
                    forwarding: Default::default(),
                },
                message: wr::MessageContent::Text(text.into()),
            });
        }
        app.open_chat = Some(chat);
        let (buffer, _) = draw(&mut app, width, 20);
        for (name, marker, sent) in [("outgoing", "◊", true), ("incoming", "◆", false)] {
            let id: wr::MessageId = name.to_owned().into();
            let area = app
                .mouse_hit_map
                .messages
                .iter()
                .find(|hit| hit.id == id)
                .expect("both messages are visible")
                .area;
            let (x, y) = (0..buffer.area.height)
                .flat_map(|y| (0..width).map(move |x| (x, y)))
                .find(|&cell| buffer[cell].symbol() == marker)
                .unwrap_or_else(|| panic!("missing rendered message: {name}"));
            assert!((area.left()..area.right()).contains(&x), "{name}: {area:?}");
            assert!((area.top()..area.bottom()).contains(&y), "{name}: {area:?}");
            if enabled && sent {
                assert!(area.left() > 0, "outgoing message must shift right");
                assert_eq!(area.right(), width);
            } else {
                assert_eq!(area.left(), 0);
                assert_eq!(area.right() < width, enabled, "{name}: {settings:?}");
            }
        }
    }
}

#[test]
fn whatsapp_message_layout_action_applies_immediately_and_persists() {
    let unrelated = "# keep this comment\nmouse=disable\nnotifications=enable\ncustom=keep\n";
    let mut app = TestApp::with_settings_and_ports(
        Some(unrelated),
        FixedClock::new(1_700_000_000),
        RecordingNotifier::default(),
    );
    let chat: wr::JID = "alignment@example.test".to_owned().into();
    for (id, text, sent, timestamp) in [
        ("outgoing", "◊ outgoing", true, 1_700_000_000),
        ("incoming", "◆ incoming", false, 1_700_000_001),
    ] {
        let mut message = crate::app::test_support::message(&chat, id, timestamp);
        message.info.is_from_me = sent;
        message.message = wr::MessageContent::Text(text.into());
        app.add_message(message);
    }
    app.open_chat = Some(chat);
    app.focus_pane = FocusPane::SectionRail;

    let press = |app: &mut TestApp, key| {
        app.on_terminal_event(Event::Key(KeyEvent::new(
            KeyCode::Char(key),
            KeyModifiers::NONE,
        )));
    };
    let open_actions = |app: &mut TestApp, label: &str| {
        press(app, ' ');
        press(app, 'a');
        let (rows, _) = app.contextual_menu.as_ref().expect("Space+a opens Actions");
        let trailing_shortcuts: Vec<_> = rows
            .iter()
            .rev()
            .take(3)
            .map(|row| row.display_shortcut)
            .collect();
        assert_eq!(
            trailing_shortcuts,
            ['w', 't', 'q'],
            "keep Quit and Themes before the new row"
        );
        let mut rows = rows.iter().filter(|row| row.display_shortcut == 'w');
        let row = rows
            .next()
            .expect("Actions must offer the WhatsApp message layout on w");
        assert!(rows.next().is_none(), "w must identify exactly one action");
        assert_eq!(row.display_label, label);
        assert_eq!(
            row.row_style,
            crate::app::contextual_actions::RowStyle::Enabled
        );
    };
    let columns = |app: &mut TestApp| {
        let (buffer, _) = draw(app, 80, 20);
        ["◊", "◆"].map(|marker| {
            (0..buffer.area.width)
                .find(|&x| (0..buffer.area.height).any(|y| buffer[(x, y)].symbol() == marker))
                .unwrap_or_else(|| panic!("missing painted message marker {marker}"))
        })
    };

    let original = columns(&mut app);
    let path = app.preferences_path.clone();
    press(&mut app, 'w');
    assert!(app.contextual_menu.is_none());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), unrelated);
    assert_eq!(columns(&mut app), original, "bare w must not toggle layout");
    for (label, setting) in [
        ("WhatsApp message layout: Off", "enable"),
        ("WhatsApp message layout: On", "disable"),
    ] {
        open_actions(&mut app, label);
        press(&mut app, 'w');
        assert!(app.contextual_menu.is_none());
        assert_eq!(app.focus_pane, FocusPane::SectionRail);
        let painted = columns(&mut app);
        if setting == "enable" {
            assert!(
                painted[0] > original[0],
                "outgoing message must shift right"
            );
            assert_eq!(painted[1], original[1], "incoming message must stay left");
        } else {
            assert_eq!(painted, original, "disabling must restore the prior layout");
        }
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            format!("{unrelated}whatsapp_style_messages={setting}\n")
        );
    }
    open_actions(&mut app, "WhatsApp message layout: Off");
    // The fixture's settings directory is not a writable settings file.
    app.preferences_path = path.parent().unwrap().to_path_buf();
    press(&mut app, 'w');
    assert!(matches!(
        &app.action_notice,
        Some(crate::app::actions::ActionNotice::Unavailable(text))
            if text.starts_with("Could not persist WhatsApp message layout:")
    ));
    assert_eq!(columns(&mut app), original);
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        format!("{unrelated}whatsapp_style_messages=disable\n")
    );
    open_actions(&mut app, "WhatsApp message layout: Off");
}

#[test]
fn whatsapp_message_layout_action_keeps_mouse_scrolled_history_visible() {
    let mut app = TestApp::with_settings_and_ports(
        Some("whatsapp_style_messages=enable\n"),
        FixedClock::new(1_700_000_000),
        RecordingNotifier::default(),
    );
    let chat: wr::JID = "wrapped@example.test".to_owned().into();
    for index in 0..24 {
        let mut message = crate::app::test_support::message(
            &chat,
            &format!("wrapped-{index}"),
            1_700_000_000 + index,
        );
        message.message = wr::MessageContent::Text("word ".repeat(30).into());
        app.add_message(message);
    }
    app.open_chat = Some(chat.clone());
    app.focus_pane = FocusPane::Conversation;
    let redraw = |app: &mut TestApp| {
        app.mouse_hit_map = Default::default();
        app.mouse_hit_map.chat = Some(chat.clone());
        draw(app, 20, 12).0
    };
    redraw(&mut app);
    for _ in 0..150 {
        if app.mouse_hit_map.scroll_up_remaining == Some(0) {
            break;
        }
        app.on_terminal_event(Event::Mouse(MouseEvent {
            kind: MouseEventKind::ScrollUp,
            column: 5,
            row: 5,
            modifiers: KeyModifiers::NONE,
        }));
        redraw(&mut app);
    }
    assert_eq!(app.mouse_hit_map.scroll_up_remaining, Some(0));
    let visible = app
        .mouse_hit_map
        .messages
        .first()
        .expect("scrolled message is visible")
        .id
        .clone();
    assert_ne!(visible.as_ref(), "wrapped-23", "must be scrolled back");
    for key in [' ', 'a', 'w'] {
        app.on_terminal_event(Event::Key(KeyEvent::new(
            KeyCode::Char(key),
            KeyModifiers::NONE,
        )));
    }
    let painted = redraw(&mut app);
    assert!(
        app.mouse_hit_map
            .messages
            .iter()
            .any(|hit| hit.id == visible),
        "reflow must keep the scrolled message visible"
    );
    assert!(
        painted
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>()
            .contains("word")
    );
    assert_eq!(
        std::fs::read_to_string(&app.preferences_path).unwrap(),
        "whatsapp_style_messages=disable\n",
    );
}

#[test]
fn whatsapp_style_preserves_clipped_link_hits_and_gutter() {
    let mut app = TestApp::with_settings_and_ports(
        Some("whatsapp_style_messages=enable\n"),
        FixedClock::new(1_700_000_000),
        RecordingNotifier::default(),
    );
    let chat: wr::JID = "alignment@example.test".to_owned().into();
    let url = "https://example.test/path";
    let mut message = crate::app::test_support::message(&chat, "outgoing", 1_700_000_000);
    message.info.is_from_me = true;
    message.message =
        wr::MessageContent::Text(format!("{}\n[anchor]({url})", "wrap ".repeat(50)).into());
    app.add_message(message);
    app.open_chat = Some(chat);

    let viewport = Rect::new(7, 3, 32, 4);
    let gutter_color = Color::Rgb(8, 16, 24);
    let mut terminal = Terminal::new(TestBackend::new(50, 10)).unwrap();
    terminal
        .draw(|frame| {
            frame
                .buffer_mut()
                .set_style(viewport, ratatui::style::Style::default().bg(gutter_color));
            super::render_messages_with_plan(
                frame,
                &mut app,
                &mut MediaRenderPlan::default(),
                &mut VisibilityPlan::default(),
                viewport,
            );
        })
        .unwrap();
    let message = &app.mouse_hit_map.messages[0];
    assert_eq!(message.area.top(), viewport.top());
    assert_eq!(message.area.bottom(), viewport.bottom());
    assert!(message.area.left() > viewport.left());
    assert_eq!(message.area.right(), viewport.right());

    let buffer = terminal.backend().buffer();
    for y in viewport.top()..viewport.bottom() {
        assert_eq!(buffer[(viewport.left(), y)].bg, gutter_color);
    }
    let mut hits: Vec<_> = app.mouse_hit_map.urls.iter().collect();
    hits.sort_by_key(|hit| (hit.area.y, hit.area.x));
    let mut painted = String::new();
    for hit in hits {
        assert_eq!(hit.id, message.id);
        assert_eq!(hit.url, url);
        assert_eq!(hit.area.intersection(message.area), hit.area);
        painted.push_str(buffer[(hit.area.x, hit.area.y)].symbol());
    }
    assert_eq!(painted, "anchor");
}

fn colored_run(buffer: &ratatui::buffer::Buffer, color: Color) -> Vec<u16> {
    (0..buffer.area.width)
        .filter(|x| {
            (0..buffer.area.height)
                .any(|y| buffer[(*x, y)].fg == color || buffer[(*x, y)].bg == color)
        })
        .collect()
}

// Read transmitted pixels, never protocol cell metadata or expected rectangles.
// Sixel can omit raster attributes; declared sizes must not hide painted overflow.
fn native_payload_dimensions(payload: &str) -> Option<(u32, u32)> {
    if let Some((_, graphics)) = payload.split_once("\x1b_G") {
        let (header, _) = graphics.split_once(';')?;
        let mut width = None;
        let mut height = None;
        for field in header.split(',') {
            if let Some(value) = field.strip_prefix("s=") {
                width = value.parse::<u32>().ok();
            } else if let Some(value) = field.strip_prefix("v=") {
                height = value.parse::<u32>().ok();
            }
        }
        return Some((width?, height?));
    }
    sixel_payload_dimensions(payload)
}

fn sixel_number(bytes: &[u8], index: &mut usize) -> Option<u32> {
    let start = *index;
    let mut value = 0_u32;
    while let Some(digit @ b'0'..=b'9') = bytes.get(*index).copied() {
        value = value
            .checked_mul(10)?
            .checked_add(u32::from(digit - b'0'))?;
        *index += 1;
    }
    (*index > start).then_some(value)
}

// Extents only: no pixel allocation or repeat expansion, checked arithmetic,
// and unsupported/truncated commands fail closed instead of guessing a size.
fn sixel_payload_dimensions(payload: &str) -> Option<(u32, u32)> {
    let (_, dcs) = payload.split_once("\x1bP")?;
    let (sixel, _) = dcs.split_once("\x1b\\")?;
    let (header, body) = sixel.split_once('q')?;
    if !header
        .bytes()
        .all(|byte| byte.is_ascii_digit() || byte == b';')
    {
        return None;
    }
    let bytes = body.as_bytes();
    let mut index = 0;
    let (mut x, mut band, mut width, mut height) = (0_u32, 0_u32, 0_u32, 0_u32);
    let (mut declared_width, mut declared_height) = (0_u32, 0_u32);
    while let Some(&byte) = bytes.get(index) {
        index += 1;
        let (columns, mask) = match byte {
            b'?'..=b'~' => (1, byte - b'?'),
            b'!' => {
                let columns = sixel_number(bytes, &mut index)?;
                let data = *bytes.get(index)?;
                if columns == 0 || !(b'?'..=b'~').contains(&data) {
                    return None;
                }
                index += 1;
                (columns, data - b'?')
            }
            b'$' => {
                x = 0;
                continue;
            }
            b'-' => {
                x = 0;
                band = band.checked_add(6)?;
                continue;
            }
            b'#' => {
                sixel_number(bytes, &mut index)?;
                if bytes.get(index) == Some(&b';') {
                    index += 1;
                    if !matches!(sixel_number(bytes, &mut index)?, 1 | 2) {
                        return None;
                    }
                    for _ in 0..3 {
                        if bytes.get(index) != Some(&b';') {
                            return None;
                        }
                        index += 1;
                        sixel_number(bytes, &mut index)?;
                    }
                }
                continue;
            }
            b'"' => {
                let mut attributes = [0_u32; 4];
                for (position, value) in attributes.iter_mut().enumerate() {
                    if position > 0 {
                        if bytes.get(index) != Some(&b';') {
                            return None;
                        }
                        index += 1;
                    }
                    if bytes.get(index).is_some_and(u8::is_ascii_digit) {
                        *value = sixel_number(bytes, &mut index)?;
                    } else if position >= 2 {
                        return None;
                    }
                }
                declared_width = declared_width.max(attributes[2]);
                declared_height = declared_height.max(attributes[3]);
                continue;
            }
            _ => return None,
        };
        x = x.checked_add(columns)?;
        if mask != 0 {
            width = width.max(x);
            // A final band can paint fewer than six rows; '-' alone paints none.
            let painted_rows = u8::BITS - mask.leading_zeros();
            height = height.max(band.checked_add(painted_rows)?);
        }
    }
    Some((width.max(declared_width), height.max(declared_height)))
}

#[test]
fn native_dimension_headers_allow_sixel_aspect_and_kitty_field_order_variants() {
    for payload in [
        "\x1bPq\"1;1;32;48#0;2;100;0;0!32~\x1b\\",
        "\x1bPq\"1;2;32;48#0;2;100;0;0!32~\x1b\\",
        "\x1bPq\";;32;48#0;2;100;0;0!32~\x1b\\",
        "\x1b_Gv=48,s=32,f=32;AAAA\x1b\\",
    ] {
        assert_eq!(native_payload_dimensions(payload), Some((32, 48)));
    }
    assert_eq!(native_payload_dimensions("plain text"), None);
}

#[test]
fn sixel_dimensions_measure_painted_pixels_and_partial_final_bands() {
    let captured = "\x1b[4X\x1b[1B\x1b[4X\x1b[1B\x1b[4X\x1b[1B\x1b[3A\x1bP9;1;0q#0;2;100;0;0#0!32~$-#0!32~$-#0!32~$-#0!32~$-#0!32~$-#0!32~$-#0!32~$-#0!32~$-\x1b\\";
    let full_bands = "#0!240~$-".repeat(16);
    let partial = format!("\x1bP9;1;0q{full_bands}#0!240N$-\x1b\\");
    let overflow = format!("\x1bPq\"1;1;240;100{full_bands}#0!240~$-\x1b\\");
    for (payload, expected) in [
        (captured, Some((32, 48))),
        (partial.as_str(), Some((240, 100))),
        (overflow.as_str(), Some((240, 102))),
        ("\x1bPq!2@-!3A\x1b\\", Some((3, 8))),
        ("\x1bPq#0;2;100;0;0!5@$#1;2;0;100;0!3A\x1b\\", Some((5, 2))),
        ("\x1bPq!3?@\x1b\\", Some((4, 1))),
        ("\x1bPq~-??$--\x1b\\", Some((1, 6))),
        ("\x1bPq!32?--\x1b\\", Some((0, 0))),
        ("\x1bPq\"1;1;2;1!3@\x1b\\", Some((3, 1))),
        ("\x1bPq!32~", None),
        ("\x1bPq!~\x1b\\", None),
        ("\x1bPq!0~\x1b\\", None),
        ("\x1bPq!4294967296~\x1b\\", None),
        ("\x1bPq!4294967295@@\x1b\\", None),
        ("\x1bPq#0;2;100;0~\x1b\\", None),
        ("\x1bPq\"1;1;32\x1b\\", None),
        ("\x1bPq>\x1b\\", None),
    ] {
        assert_eq!(native_payload_dimensions(payload), expected);
    }
}

#[test]
fn real_right_hand_strips_shift_with_original_selection_and_reverse() {
    for sent in [false, true] {
        let mut app = fixture(sent, 4);
        let (first, _) = draw(&mut app, 80, 40);
        let yellow = colored_run(&first, Color::Rgb(255, 255, 0));
        let blue = colored_run(&first, Color::Rgb(0, 0, 255));
        let green = colored_run(&first, Color::Rgb(0, 255, 0));
        assert!(yellow.len() > blue.len() && !blue.is_empty());
        assert!(blue.len() <= 4 && green.len() <= 4);
        assert!(yellow.last().unwrap() < blue.first().unwrap());
        assert!(blue.last().unwrap() < green.first().unwrap());
        let text = first
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>();
        assert!(text.contains("4 photos/videos"));
        assert!(text.contains("caption-3") && !text.contains("caption-2"));
        assert!(!text.contains("┌─"));
        app.on_terminal_event(Event::Key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE)));
        let (moved, visibility) = draw(&mut app, 80, 40);
        assert_eq!(
            colored_run(&moved, Color::Rgb(0, 0, 255)).first(),
            yellow.first()
        );
        assert!(colored_run(&moved, Color::Rgb(0, 0, 255)).len() > 4);
        assert!(colored_run(&moved, Color::Rgb(255, 255, 0)).len() <= 4);
        assert_eq!(
            app.message_list_state.get_selected_message().as_deref(),
            Some("item-2")
        );
        app.apply_visibility_plan(visibility);
        let receipts = std::iter::from_fn(|| app.read_receipts.take_staged())
            .map(|item| item.message_id)
            .collect::<Vec<_>>();
        if !sent {
            assert!(!receipts.is_empty());
        }
        assert!(receipts.iter().all(|id| id == "item-2"));
        app.on_terminal_event(Event::Key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)));
        let (reversed, _) = draw(&mut app, 80, 40);
        assert_eq!(colored_run(&reversed, Color::Rgb(255, 255, 0)), yellow);
        assert_eq!(colored_run(&reversed, Color::Rgb(0, 0, 255)), blue);
    }
}

#[test]
#[allow(deprecated)] // Deterministic font size without querying the test terminal.
fn native_crop_payloads_match_the_final_rectangle() {
    let mut observations = Vec::new();
    let mut parsed_dimensions = Vec::new();
    for protocol in [ProtocolType::Kitty, ProtocolType::Sixel] {
        let mut cache = StackPreviewCache::default();
        let path: Arc<str> = "native.png".into();
        cache.install(path.clone(), bounded_source(&pixels([255, 0, 0])));
        let key = cache
            .key(&path, Size::new(24, 12), Rect::new(20, 5, 4, 3))
            .unwrap();
        assert!(cache.request(key.clone()));
        let mut picker = Picker::from_fontsize(FontSize::new(8, 16));
        picker.set_protocol_type(protocol);
        let work = cache.take_work().unwrap();
        cache.finish(work.prepare(&mut picker));
        let image = cache.get(&key).unwrap();
        assert_eq!(image.size(), Size::new(4, 3));
        let mut buffer = ratatui::buffer::Buffer::empty(Rect::new(0, 0, 12, 8));
        ratatui::widgets::Widget::render(
            ratatui_image::Image::new(image),
            Rect::new(2, 2, 4, 3),
            &mut buffer,
        );
        let payload = buffer[(2, 2)].symbol();
        assert!(payload.contains('\x1b'));
        assert!(matches!(image, Protocol::Kitty(_) | Protocol::Sixel(_)));
        let variant = match image {
            Protocol::Kitty(_) => "Kitty",
            Protocol::Sixel(_) => "Sixel",
            _ => "non-native",
        };
        let prefix = payload
            .chars()
            .flat_map(char::escape_debug)
            .take(512)
            .collect::<String>();
        let dimensions = native_payload_dimensions(payload);
        observations.push(format!(
            "requested={protocol:?} actual={variant} rect={:?} bytes={} dimensions={dimensions:?} prefix={prefix}",
            Rect::new(2, 2, image.size().width, image.size().height),
            payload.len(),
        ));
        parsed_dimensions.push(dimensions);
        assert_eq!(buffer[(6, 2)].symbol(), " ");
        assert_eq!(buffer[(2, 5)].symbol(), " ");
        assert!(
            !cache.request(key.clone()),
            "ready payloads are not re-encoded each frame"
        );
        assert!(cache.take_work().is_none());
    }
    for dimensions in parsed_dimensions {
        assert_eq!(dimensions, Some((32, 48)), "{}", observations.join("\n"));
    }
}

#[test]
fn native_stacks_clip_payload_pixels_to_the_actual_visible_rows_and_columns() {
    let mut observations = Vec::new();
    let mut outcomes = Vec::new();
    let mut dimensions_by_protocol = Vec::new();
    for protocol in [ProtocolType::Kitty, ProtocolType::Sixel] {
        let mut app = fixture(false, 4);
        let mut picker = Picker::halfblocks();
        picker.set_protocol_type(protocol);
        let font = picker.font_size();
        let (buffer, _) = draw_with_picker(&mut app, 80, 8, &mut picker);
        let mut payloads = 0;
        let mut main_payload = false;
        let mut neighbor_payload = false;
        let mut escaped_cells = Vec::new();
        let mut painted_rectangles = Vec::new();
        for y in 0..8 {
            for x in 0..80 {
                let symbol = buffer[(x, y)].symbol();
                if symbol.contains('\x1b') && escaped_cells.len() < 8 {
                    let prefix = symbol
                        .chars()
                        .flat_map(char::escape_debug)
                        .take(192)
                        .collect::<String>();
                    let tail = symbol.chars().rev().take(96).collect::<String>();
                    let tail = tail
                        .chars()
                        .rev()
                        .flat_map(char::escape_debug)
                        .take(192)
                        .collect::<String>();
                    escaped_cells.push((x, y, symbol.len(), prefix, tail));
                }
                if let Some((width, height)) = native_payload_dimensions(symbol) {
                    payloads += 1;
                    painted_rectangles.push((x, y, width, height));
                    assert!(width > 0 && height > 0);
                    assert!(
                        width <= u32::from(80 - x) * u32::from(font.width),
                        "{protocol:?} cell=({x},{y}) pixels=({width},{height}) cells={escaped_cells:?}"
                    );
                    assert!(
                        height <= u32::from(8 - y) * u32::from(font.height),
                        "{protocol:?} cell=({x},{y}) pixels=({width},{height}) cells={escaped_cells:?}"
                    );
                    assert!(
                        height < 240,
                        "the 240-pixel source must actually be clipped"
                    );
                    if width > 4 * u32::from(font.width) {
                        main_payload = true;
                    } else {
                        neighbor_payload = true;
                    }
                }
            }
        }
        observations.push(format!(
            "protocol={protocol:?} font={font:?} viewport={:?} payloads={payloads} main={main_payload} neighbor={neighbor_payload} cells(x,y,bytes,escaped_prefix,escaped_tail)={escaped_cells:?}",
            buffer.area,
        ));
        outcomes.push((payloads, main_payload, neighbor_payload));
        dimensions_by_protocol.push(painted_rectangles);
    }
    for (payloads, main_payload, neighbor_payload) in outcomes {
        assert!(
            payloads >= 2,
            "main and neighboring real native payloads\n{}",
            observations.join("\n")
        );
        assert!(
            main_payload && neighbor_payload,
            "main and neighbor payloads\n{}",
            observations.join("\n")
        );
    }
    // These opaque fixtures fill each crop. Compare actual Sixel paint with
    // Kitty's transmitted dimensions, so a 102-row band cannot pass for 100.
    assert_eq!(
        dimensions_by_protocol[0],
        dimensions_by_protocol[1],
        "{}",
        observations.join("\n")
    );
}

#[test]
#[allow(deprecated)] // Reproduce the verifier's font without querying a terminal.
fn landscape_stack_previews_prepare_main_and_neighbor_within_resource_limits() {
    let font = FontSize::new(16, 32);
    let available = Size::new(77, 12);
    let mut failures = Vec::new();
    for dimensions in [(1600_u32, 800_u32), (1600, 400)] {
        let original: DynamicImage =
            ImageBuffer::from_pixel(dimensions.0, dimensions.1, Rgba([255_u8, 0, 0, 255])).into();
        let source = bounded_source(&original);
        for protocol in [ProtocolType::Kitty, ProtocolType::Sixel] {
            let mut cache = StackPreviewCache::default();
            let path: Arc<str> = "landscape.png".into();
            cache.install_original(path.clone(), source.clone(), dimensions);
            let canvas = cache.fit_for(&path, font, available).unwrap();
            let main = Rect::new(0, 0, canvas.width, canvas.height);
            let neighbor = Rect::new(
                canvas.width.saturating_sub(4),
                0,
                canvas.width.min(4),
                canvas.height,
            );
            let main_key = cache.key(&path, canvas, main).unwrap();
            let neighbor_key = cache.key(&path, canvas, neighbor).unwrap();
            assert!(cache.request(main_key.clone()));
            assert!(cache.request(neighbor_key.clone()));
            let mut picker = Picker::from_fontsize(font);
            picker.set_protocol_type(protocol);
            let work = cache.take_work().unwrap();
            cache.finish(work.prepare(&mut picker));

            let width = u32::from(canvas.width) * u32::from(font.width);
            let height = u32::from(canvas.height) * u32::from(font.height);
            // Pin the existing private CropWork::prepare guards, never raise them.
            let bounded = width > 0
                && height > 0
                && width <= 1024
                && height <= 512
                && width.saturating_mul(height) <= 262_144;
            let fits = canvas.width > neighbor.width
                && canvas.height > 0
                && canvas.width <= available.width
                && canvas.height <= available.height
                && canvas.width + 1 + neighbor.width <= available.width;
            let content = bounded.then(|| {
                // Opaque source pixels can leave transparent whole-cell padding.
                // Measure their fitted content separately from the encoded canvas.
                let fitted = source.resize(width, height, image::imageops::FilterType::Nearest);
                (fitted.width(), fitted.height())
            });
            for (name, key, crop) in [
                ("main", main_key, main),
                ("neighbor", neighbor_key, neighbor),
            ] {
                let area = Rect::new(0, 0, crop.width, crop.height);
                let output = (
                    u32::from(crop.width) * u32::from(font.width),
                    u32::from(crop.height) * u32::from(font.height),
                );
                let expected = match protocol {
                    ProtocolType::Kitty => Some(output),
                    ProtocolType::Sixel => content.map(|(content_width, content_height)| {
                        (
                            content_width
                                .min(u32::from(crop.right()) * u32::from(font.width))
                                .saturating_sub(u32::from(crop.x) * u32::from(font.width)),
                            content_height
                                .min(u32::from(crop.bottom()) * u32::from(font.height))
                                .saturating_sub(u32::from(crop.y) * u32::from(font.height)),
                        )
                    }),
                    _ => unreachable!("native protocol cases only"),
                };
                let image = cache.get(&key);
                let mut actual = None;
                let mut native = false;
                let mut exact_size = false;
                if let Some(image) = image {
                    native = matches!(
                        (protocol, image),
                        (ProtocolType::Kitty, Protocol::Kitty(_))
                            | (ProtocolType::Sixel, Protocol::Sixel(_))
                    );
                    exact_size = image.size() == Size::new(crop.width, crop.height);
                    let mut buffer = ratatui::buffer::Buffer::empty(area);
                    ratatui::widgets::Widget::render(
                        ratatui_image::Image::new(image),
                        area,
                        &mut buffer,
                    );
                    actual = native_payload_dimensions(buffer[(0, 0)].symbol());
                }
                let positive_and_contained = match actual {
                    Some((w, h)) => w > 0 && h > 0 && w <= output.0 && h <= output.1,
                    None => false,
                };
                if !(bounded
                    && fits
                    && image.is_some()
                    && native
                    && exact_size
                    && positive_and_contained
                    && actual == expected)
                {
                    failures.push(format!(
                        "source={dimensions:?} protocol={protocol:?} crop={name} canvas={canvas:?} pixels={width}x{height} bounded={bounded} fits={fits} ready={} native={native} exact_size={exact_size} expected={expected:?} actual={actual:?}",
                        image.is_some(),
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn strips_are_real_fitted_pixel_crops_not_squeezed_whole_images() {
    let source: DynamicImage = ImageBuffer::from_fn(240, 240, |x, _| {
        if x < 120 {
            Rgba([255_u8, 0, 0, 255])
        } else {
            Rgba([0, 255, 0, 255])
        }
    })
    .into();
    let mut cache = StackPreviewCache::default();
    let path: Arc<str> = "split.png".into();
    cache.install(path.clone(), bounded_source(&source));
    let key = cache
        .key(&path, Size::new(24, 12), Rect::new(20, 0, 4, 12))
        .unwrap();
    cache.request(key.clone());
    let work = cache.take_work().unwrap();
    cache.finish(work.prepare(&mut Picker::halfblocks()));
    let mut buffer = ratatui::buffer::Buffer::empty(Rect::new(0, 0, 4, 12));
    ratatui::widgets::Widget::render(
        ratatui_image::Image::new(cache.get(&key).unwrap()),
        Rect::new(0, 0, 4, 12),
        &mut buffer,
    );
    assert_eq!(colored_run(&buffer, Color::Rgb(0, 255, 0)).len(), 4);
    assert!(colored_run(&buffer, Color::Rgb(255, 0, 0)).is_empty());
}

#[test]
fn crop_cache_is_bounded_and_stale_sources_cannot_repopulate_it() {
    let mut cache = StackPreviewCache::default();
    let path: Arc<str> = "source.png".into();
    let source = bounded_source(&DynamicImage::new_rgba8(2048, 2048));
    assert!(source.width() <= 512 && source.height() <= 256);
    assert!(source.as_bytes().len() <= 512 * 256 * 4);
    cache.install(path.clone(), source);
    for x in 0..100 {
        let key = cache
            .key(&path, Size::new(120, 12), Rect::new(x, 0, 1, 12))
            .unwrap();
        cache.request(key);
    }
    assert_eq!(cache.len(), 64);
    let work = cache.take_work().unwrap();
    cache.remove(&path);
    cache.install(path, bounded_source(&pixels([0, 255, 0])));
    cache.finish(work.prepare(&mut Picker::halfblocks()));
    assert_eq!(cache.len(), 0);
}

#[test]
#[allow(deprecated)] // Exercise extreme font bounds without querying a terminal.
fn crop_jobs_and_pixel_scratch_are_bounded_and_failures_are_stable() {
    let mut cache = StackPreviewCache::default();
    let path: Arc<str> = "source.png".into();
    cache.install(path.clone(), bounded_source(&pixels([255, 0, 0])));
    let mut keys = Vec::new();
    for x in 0..20 {
        let key = cache
            .key(&path, Size::new(120, 12), Rect::new(x, 0, 1, 12))
            .unwrap();
        cache.request(key.clone());
        keys.push(key);
    }
    let work = (0..4)
        .map(|_| cache.take_work().unwrap())
        .collect::<Vec<_>>();
    assert!(cache.take_work().is_none(), "at most four jobs at once");
    let mut picker = Picker::from_fontsize(FontSize::new(1000, 1000));
    for batch in work {
        cache.finish(batch.prepare(&mut picker));
    }
    assert!(cache.get(&keys[0]).is_none());
    assert!(
        !cache.request(keys[0].clone()),
        "oversized geometry is not retried per frame"
    );
    let remaining = cache
        .take_work()
        .expect("four batches prepare only sixteen of twenty keys");
    cache.finish(remaining.prepare(&mut picker));
    assert!(cache.take_work().is_none());
}

#[test]
fn narrow_and_clipped_stacks_keep_pixels_inside_the_viewport() {
    for width in [1, 4, 12, 30, 80] {
        let mut app = fixture(false, 4);
        let (buffer, _) = draw(&mut app, width, 8);
        assert_eq!(buffer.area, Rect::new(0, 0, width, 8));
        assert_eq!(
            app.message_list_state.get_selected_message().as_deref(),
            Some("item-3")
        );
        assert!(colored_run(&buffer, Color::Rgb(0, 0, 255)).len() <= 4);
    }
}

#[test]
fn bounded_sources_preserve_original_fit_geometry_without_upscaling_tiny_images() {
    let mut cache = StackPreviewCache::default();
    let path: Arc<str> = "wide.png".into();
    let original = DynamicImage::new_rgba8(2048, 512);
    let font = FontSize::new(10, 20);
    let available = Size::new(80, 12);
    let expected = ratatui_image::Resize::Fit(None).size_for(&original, font, available);
    cache.install_original(path.clone(), bounded_source(&original), (2048, 512));
    assert_eq!(cache.fit_for(&path, font, available), Some(expected));
    assert!(cache.was_downsampled(&path));
    let tiny = bounded_source(&DynamicImage::new_rgba8(2, 2));
    assert_eq!((tiny.width(), tiny.height()), (2, 2));
}

#[test]
fn under_limit_fits_keep_their_original_geometry() {
    for (dimensions, font, available) in [
        ((1600, 800), FontSize::new(10, 20), Size::new(77, 12)),
        ((1600, 400), FontSize::new(10, 20), Size::new(77, 12)),
        ((1600, 400), FontSize::new(16, 32), Size::new(64, 8)),
        ((2, 2), FontSize::new(16, 32), Size::new(77, 12)),
    ] {
        let original = DynamicImage::new_rgba8(dimensions.0, dimensions.1);
        let expected = ratatui_image::Resize::Fit(None).size_for(&original, font, available);
        let mut cache = StackPreviewCache::default();
        let path: Arc<str> = "under-limit.png".into();
        cache.install_original(path.clone(), bounded_source(&original), dimensions);
        assert_eq!(cache.fit_for(&path, font, available), Some(expected));
    }
}

#[test]
fn singleton_keeps_its_original_colored_preview_and_caption_without_a_strip() {
    let mut app = fixture(false, 1);
    let (buffer, _) = draw(&mut app, 80, 40);
    assert!(colored_run(&buffer, Color::Rgb(255, 0, 0)).len() > 4);
    assert!(colored_run(&buffer, Color::Rgb(0, 255, 0)).is_empty());
    let text = buffer
        .content()
        .iter()
        .map(|cell| cell.symbol())
        .collect::<String>();
    assert!(text.contains("caption-0"));
    assert!(!text.contains("photos/videos"));
    assert_eq!(app.stack_previews.len(), 0);
}
