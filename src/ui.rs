pub(crate) mod bidi;
pub mod communities;
pub(crate) mod contact_info;
pub mod contact_list;
mod contacts;
pub(crate) mod layout;
pub(crate) mod markdown;
pub mod message_list;
mod native_link_preview;
mod navigation;
mod news;
mod phone_lookup_observation;
mod status;
pub mod status_list;
pub mod text_input;
pub mod theme;

pub use layout::{
    NavigationAreas, ViewerPreviewLayout, attachment_preview_lines, centered_modal_layout,
    composer_cursor_position, composer_height, composer_mention_picker_area,
    composer_visual_cursor, composer_visual_rows, conversation_areas, navigation_areas,
    viewer_preview_layout,
};
pub(crate) use layout::{
    chat_filter_areas, composer_viewport_width, composer_visual_layout_with_direction,
    truncate_with_ellipsis,
};

use crate::app::App;
use crate::app::actions::{
    ConversationMode, FocusPane, Section, StatusCompositionState, VimComposerMode,
};
use crate::app::events::{ViewerPreviewKey, ViewerPreviewState, ViewerStatus};
use crate::app::read_receipts::VisibilityPlan;
use crate::app::runtime_diagnostics::Phase;
use crate::keybindings::canonical_shortcuts;
use contacts::{render_chat_filters, render_contacts};
use message_list::{get_quoted_text, render_messages_with_plan};
use navigation::{render_logout_placeholder, render_section_rail, render_structural_placeholder};
use ratatui::{
    Frame,
    buffer::Buffer,
    layout::{Alignment, Constraint, Layout, Rect, Size},
    style::{Style, Stylize},
    symbols,
    text::{Line, Span},
    widgets::{Block, Clear, Paragraph, StatefulWidget, Widget, Wrap},
};
use ratatui_image::{Resize, StatefulImage};
use status::{render_status_contacts, render_statuses_with_plan};
use whatsrust as wr;

fn reaction_picker_lines(reactions: &[String], selected: usize) -> Vec<String> {
    reactions
        .iter()
        .enumerate()
        .map(|(index, reaction)| {
            let marker = if index == selected { ">" } else { " " };
            format!("{marker} {reaction}")
        })
        .collect()
}

pub(crate) fn show_chat_filter_header(app: &App) -> bool {
    app.selected_section == Section::Chats
        && app.community_detail.is_none()
        && app.pane_visibility.chat_list
        && !app.rail_on_logout
}

/// Draws one frame and records deferred media and visibility effects for the runtime.
pub fn draw_with_plan(
    frame: &mut Frame,
    app: &mut App,
    media_render_plan: &mut crate::app::events::MediaRenderPlan,
    visibility_plan: &mut VisibilityPlan,
) {
    app.mouse_hit_map = crate::app::mouse_input::MouseHitMap {
        section: app.selected_section,
        chat_filter: app.chat_filter,
        chat: app.open_chat(),
        status_contact: app.open_status_contact(),
        status_composition: app.status_composition,
        ..Default::default()
    };
    let content_area = frame.area();
    // Establish the canvas before composing widgets, never recolor rendered cells.
    frame.buffer_mut().set_style(content_area, app.theme.base());
    let mut inbox_area = content_area;
    if let Some(status) = app.connection_feedback.filter(|_| content_area.height > 0) {
        inbox_area.height -= 1;
        let footer = Rect::new(content_area.x, inbox_area.bottom(), content_area.width, 1);
        frame.render_widget(Paragraph::new(status.label()), footer);
    }
    let (filter_area, body_area) = chat_filter_areas(inbox_area, show_chat_filter_header(app));
    if let Some(area) = filter_area {
        render_chat_filters(frame, app, area);
    }
    let show_contact = app.contact_info.is_some()
        && matches!(app.selected_section, Section::Chats | Section::Communities)
        && !app.rail_on_logout;
    let (areas, contact_area) =
        layout::contact_navigation_areas(body_area, app.pane_visibility, show_contact);

    if let Some(area) = areas.section_rail {
        render_section_rail(frame, app, area);
    }
    if app.rail_on_logout {
        if let Some(area) = areas.chat_list {
            render_structural_placeholder(frame, app, area);
        }
        render_logout_placeholder(frame, app, areas.conversation);
    } else if app.selected_section == Section::News {
        news::render(frame, app, areas.chat_list, areas.conversation);
    } else if app.selected_section == Section::Chats {
        if let Some(area) = areas.chat_list {
            app.record_phase(Phase::ContactsChatProjectionRows, |app| {
                render_contacts(frame, app, area)
            });
        }
        render_chats_with_plan(
            frame,
            app,
            media_render_plan,
            visibility_plan,
            areas.conversation,
        );
    } else if app.selected_section == Section::Status {
        if let Some(area) = areas.chat_list {
            render_status_contacts(frame, app, area);
        }
        render_statuses_with_plan(
            frame,
            app,
            media_render_plan,
            visibility_plan,
            areas.conversation,
        );
    } else if app.selected_section == Section::Communities {
        if let Some(area) = areas.chat_list {
            if app.community_detail.is_some() {
                app.record_phase(Phase::ContactsChatProjectionRows, |app| {
                    contacts::render_contacts(frame, app, area)
                });
            } else {
                app.mouse_hit_map.chat_list = Some(Block::bordered().inner(area));
                app.record_phase(Phase::CommunityDetailList, |app| {
                    communities::render(frame, app, area)
                });
            }
        }
        render_chats_with_plan(
            frame,
            app,
            media_render_plan,
            visibility_plan,
            areas.conversation,
        );
    } else {
        if let Some(area) = areas.chat_list {
            render_structural_placeholder(frame, app, area);
        }
        render_structural_placeholder(frame, app, areas.conversation);
    }
    if let Some(area) = contact_area {
        contact_info::render(frame, app, area);
    }
    render_attachment_viewer(frame, app, media_render_plan);
    render_url_picker(frame, app);
    render_share_picker(frame, app);
    render_file_picker(frame, app);
    render_keybind_overlays(frame, app);
    phone_lookup_observation::render(frame, app);
}

fn keybind_overlay_area(frame: Rect, width: u16, rows: usize) -> Rect {
    let width = width.min(frame.width.saturating_sub(2));
    let height = (rows as u16 + 2).min(frame.height.saturating_sub(2));
    Rect::new(
        frame.x + frame.width.saturating_sub(width) / 2,
        frame.y + frame.height.saturating_sub(height) / 2,
        width,
        height,
    )
}

fn theme_selector_area(app: &App, frame: Rect) -> Rect {
    let choices_and_hint = crate::app::theme_selector::ThemeChoice::ALL.len() + 1;
    let notice = matches!(
        app.action_notice,
        Some(crate::app::actions::ActionNotice::Unavailable(_))
    );
    keybind_overlay_area(frame, 52, choices_and_hint + usize::from(notice))
}

/// Only actual painted overlays occlude native thumbnails, never keyboard focus.
fn native_image_occluded(app: &App, frame: Rect, image: Rect) -> bool {
    let overlaps = |area: Rect| !area.intersection(image).is_empty();
    if app.phone_lookup_observation.is_some() && overlaps(centered_modal_layout(frame)) {
        return true;
    }
    let keybind = if app.shortcut_popup {
        Some(keybind_overlay_area(frame, 42, canonical_shortcuts().len()))
    } else if let Some((rows, _)) = &app.reaction_picker {
        Some(keybind_overlay_area(frame, 18, rows.len()))
    } else if app.theme_selector.is_some() {
        Some(theme_selector_area(app, frame))
    } else if let Some((rows, _)) = &app.contextual_menu {
        Some(keybind_overlay_area(frame, 46, rows.len()))
    } else {
        app.leader_menu
            .as_ref()
            .map(|(rows, _)| keybind_overlay_area(frame, 42, rows.len()))
    };
    if keybind.is_some_and(overlaps) {
        return true;
    }
    if let Some(viewer) = &app.attachment_viewer {
        if overlaps(viewer_preview_layout(frame, app.viewer_zoom).modal)
            || viewer.save_as.is_some() && overlaps(centered_modal_layout(frame))
        {
            return true;
        }
    }
    if (app.url_picker.is_some() || app.share_picker.is_some() || app.file_picker.is_some())
        && overlaps(centered_modal_layout(frame))
    {
        return true;
    }
    if app.open_chat().is_some() && !app.composer_blocked() && app.composer.mention_picker_active()
    {
        let (_, body) = chat_filter_areas(frame, show_chat_filter_header(app));
        let conversation = navigation_areas(body, app.pane_visibility).conversation;
        let (chat, composer) = chat_content_areas(app, Block::bordered().inner(conversation));
        if mention_picker_area(app, chat, composer).is_some_and(overlaps) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod theme_overlay_tests {
    use super::*;
    use crate::app::test_support::TestApp;
    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};

    #[test]
    fn theme_selector_occludes_native_images_only_where_it_paints() {
        let mut app = TestApp::new();
        for key in [' ', 'a', 't'] {
            app.on_terminal_event(Event::Key(KeyEvent::new(
                KeyCode::Char(key),
                KeyModifiers::NONE,
            )));
        }
        let mut terminal = ratatui::Terminal::new(TestBackend::new(100, 30)).unwrap();
        terminal
            .draw(|frame| render_keybind_overlays(frame, &app))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let top_edge = (0..buffer.area.width)
            .map(|x| buffer[(x, 10)].symbol())
            .collect::<String>();
        assert!(top_edge.contains("Themes"));
        let image_beneath_picker = Rect::new(24, 10, 1, 1);
        let image_beside_picker = Rect::new(23, 10, 1, 1);
        assert!(native_image_occluded(
            &app,
            buffer.area,
            image_beneath_picker
        ));
        assert!(!native_image_occluded(
            &app,
            buffer.area,
            image_beside_picker
        ));
        app.on_terminal_event(Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)));
        assert!(!native_image_occluded(
            &app,
            buffer.area,
            image_beneath_picker
        ));
    }
}

fn render_keybind_overlays(frame: &mut Frame, app: &App) {
    if app.shortcut_popup {
        let entries = canonical_shortcuts();
        let lines = entries
            .iter()
            .map(|(key, action)| Line::raw(format!("{key:<12} {action}")))
            .collect::<Vec<_>>();
        let area = keybind_overlay_area(frame.area(), 42, lines.len());
        frame.render_widget(Clear, area);
        frame.render_widget(
            Paragraph::new(lines).block(
                Block::bordered()
                    .title("Keyboard shortcuts")
                    .style(app.theme.overlay()),
            ),
            area,
        );
        return;
    }
    if let Some((reactions, selected)) = &app.reaction_picker {
        let lines = reaction_picker_lines(reactions, *selected)
            .into_iter()
            .map(Line::raw)
            .collect::<Vec<_>>();
        let area = keybind_overlay_area(frame.area(), 18, lines.len());
        frame.render_widget(Clear, area);
        frame.render_widget(
            Paragraph::new(lines)
                .block(Block::bordered().title("React").style(app.theme.overlay())),
            area,
        );
        return;
    }
    if let Some(selected) = app.theme_selector {
        let mut lines = crate::app::theme_selector::ThemeChoice::ALL
            .iter()
            .enumerate()
            .map(|(index, choice)| {
                let marker = if index == selected { ">" } else { " " };
                let style = if index == selected {
                    app.theme
                        .selection(Style::default().fg(ratatui::style::Color::White))
                } else {
                    Style::default().fg(app.theme.text(ratatui::style::Color::White))
                };
                Line::styled(format!("{marker} {}", choice.label()), style)
            })
            .collect::<Vec<_>>();
        lines.push(Line::raw("Up/Down j/k: move  Enter: apply  Esc: cancel"));
        if let Some(crate::app::actions::ActionNotice::Unavailable(message)) = &app.action_notice {
            lines.push(Line::styled(
                message.clone(),
                Style::default().fg(app.theme.error(ratatui::style::Color::Red)),
            ));
        }
        let area = theme_selector_area(app, frame.area());
        frame.render_widget(Clear, area);
        frame.render_widget(
            Paragraph::new(lines)
                .block(Block::bordered().title("Themes").style(app.theme.overlay())),
            area,
        );
    } else if let Some((rows, selected)) = &app.contextual_menu {
        let lines = rows
            .iter()
            .enumerate()
            .map(|(index, row)| {
                let marker = if index == *selected { ">" } else { " " };
                let style = if row.row_style == crate::app::contextual_actions::RowStyle::Enabled {
                    Style::default().fg(app.theme.text(ratatui::style::Color::White))
                } else {
                    Style::default().fg(app.theme.muted(ratatui::style::Color::DarkGray))
                };
                let reason = row
                    .reason
                    .map(|reason| format!(" ({reason})"))
                    .unwrap_or_default();
                Line::styled(
                    format!(
                        "{marker} {}  {}{}",
                        row.display_shortcut, row.display_label, reason
                    ),
                    style,
                )
            })
            .collect::<Vec<_>>();
        let area = keybind_overlay_area(frame.area(), 46, lines.len());
        frame.render_widget(Clear, area);
        frame.render_widget(
            Paragraph::new(lines).block(
                Block::bordered()
                    .title("Actions")
                    .style(app.theme.overlay()),
            ),
            area,
        );
    } else if let Some((rows, selected)) = &app.leader_menu {
        let lines = rows
            .iter()
            .enumerate()
            .map(|(index, row)| {
                let marker = if index == *selected { ">" } else { " " };
                let style = if row.row_style == crate::app::contextual_actions::RowStyle::Enabled {
                    Style::default().fg(app.theme.text(ratatui::style::Color::White))
                } else {
                    Style::default().fg(app.theme.muted(ratatui::style::Color::DarkGray))
                };
                let reason = row
                    .reason
                    .map(|reason| format!(" ({reason})"))
                    .unwrap_or_default();
                Line::styled(
                    format!(
                        "{marker} {:<8} {}{}",
                        row.display_shortcut, row.display_label, reason
                    ),
                    style,
                )
            })
            .collect::<Vec<_>>();
        let area = keybind_overlay_area(frame.area(), 42, lines.len());
        frame.render_widget(Clear, area);
        frame.render_widget(
            Paragraph::new(lines)
                .block(Block::bordered().title("Leader").style(app.theme.overlay())),
            area,
        );
    }
}

const ANDIVELI_LOGO: [&str; 19] = [
    " ⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⢠⣆⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀",
    "⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⣾⣿⡆⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀",
    "⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⣼⣿⣿⣿⡀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀",
    "⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⣰⣿⠋⢿⣿⣷⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀",
    "⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⢠⣿⡏⠀⠘⣿⣿⣧⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀",
    "⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⢀⣿⡿⠀⠀⠀⠹⣿⣿⣆⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀",
    "⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⣾⣿⠃⠀⠀⠀⠀⢹⣿⣿⡄⠀⠀⠀⠀⠀⠀⠀⠀⠀",
    "⠀⠀⠀⠀⠀⠀⠀⠀⠀⣼⣿⠇⠀⠀⠀⠀⠀⠀⢻⣿⣷⡀⠀⠀⠀⠀⠀⠀⠀⠀",
    "⠀⠀⠀⠀⠀⠀⠀⠀⣰⣿⡟⠀⠀⠀⠀⠀⠀⠀⠈⣿⣿⣧⠀⠀⠀⠀⠀⠀⠀⠀",
    "⠀⠀⠀⠀⠀⠀⠀⢠⣿⣿⠁⠀⠀⠀⠀⠀⠀⠀⠀⠘⣿⣿⣧⠀⠀⠀⠀⠀⠀⠀",
    "⠀⠀⠀⠀⠀⠀⣠⣿⣿⠇⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠹⣿⣿⣷⣄⠀⠀⠀⠀⠀",
    "⠈⣶⣦⣤⣶⣿⣿⣿⡏⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⢹⣿⣿⣿⣿⣷⣶⣾⠇",
    "⠀⢻⣿⣿⣿⣿⣿⡿⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⢿⣿⣿⣿⣿⣿⣿⠀",
    "⠀⣼⣿⣿⣿⣿⣿⠃⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠈⣿⣿⣿⣿⣿⣿⠀",
    "⠀⠛⠻⢿⣿⣿⣿⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⣸⣿⣿⡿⠟⠛⠃",
    "⠀⠀⠀⠀⠙⠿⣿⣧⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⢠⣿⡿⠋⠀⠀⠀⠀",
    "⠀⠀⠑⠄⡀⠀⠈⠙⠳⢦⣀⠀⠀⠀⠀⠀⠀⠀⠀⢀⡠⠶⠋⠁⠀⢀⡠⠊⠀⠀",
    "⠀⠀⠀⠀⠈⠒⢤⣀⠀⠀⠀⠁⠀⠀⣠⣄⠀⠀⠀⠀⠀⠀⣀⡤⠒⠁⠀⠀⠀⠀",
    "⠀⠀⠀⠀⠀⠀⠀⠈⠉⠛⠷⠶⢶⣿⣿⣿⣿⡷⠶⠾⠛⠋⠁⠀⠀⠀⠀⠀⠀⠀",
];

/// Renders the Andiveli logo and product name in the empty chat panel
/// shown before any conversation is opened.
fn render_chat_empty_state(frame: &mut Frame, app: &App, area: Rect) {
    let lines = empty_chat_lines(app.update_notice.as_deref(), app.theme);
    let total = lines.len() as u16;
    if total >= area.height {
        frame.render_widget(Paragraph::new(lines).alignment(Alignment::Center), area);
        return;
    }
    let top_pad = (area.height - total) / 2;
    let [_, body, _] = Layout::vertical([
        Constraint::Length(top_pad),
        Constraint::Length(total),
        Constraint::Min(0),
    ])
    .areas(area);
    frame.render_widget(Paragraph::new(lines).alignment(Alignment::Center), body);
}

fn empty_chat_lines(update_notice: Option<&str>, theme: theme::Theme) -> Vec<Line<'static>> {
    let mut lines: Vec<Line<'static>> = ANDIVELI_LOGO
        .iter()
        .map(|line| {
            Line::styled(
                (*line).to_string(),
                Style::default().fg(theme.muted(ratatui::style::Color::DarkGray)),
            )
        })
        .collect();
    lines.push(Line::raw(""));
    lines.push(Line::styled(
        "Andiveli",
        Style::default()
            .fg(theme.accent(ratatui::style::Color::Green))
            .bold(),
    ));
    if let Some(version) = update_notice {
        lines.push(Line::raw(""));
        lines.push(Line::styled(
            format!("Update available: v{version}"),
            Style::default().fg(theme.attention(ratatui::style::Color::Yellow)),
        ));
        lines.push(Line::styled(
            "Run wp-tui update to install",
            Style::default().fg(theme.muted(ratatui::style::Color::DarkGray)),
        ));
    }

    lines
}

/// Shared with native occlusion checks so mention-popup geometry is identical.
fn chat_content_areas(app: &App, inner: Rect) -> (Rect, Rect) {
    let composer_width = inner.width.saturating_sub(2);
    let blocked = app.composer_blocked();
    let layout = if blocked {
        composer_visual_layout_with_direction(&[], composer_width, app.composer_direction)
    } else {
        app.composer
            .visual_layout(app.composer_direction, composer_width)
    };
    let cursor = app
        .composer
        .visual_cursor(composer_width, app.composer_direction);
    let rows = layout.row_count().max(cursor.0 + 1);
    conversation_areas(
        inner,
        if blocked { 1 } else { rows },
        if blocked {
            0
        } else {
            usize::from(app.composer.quote.is_some())
        },
        if blocked {
            0
        } else {
            app.composer.pending.len()
                + crate::app::composer_preview::preview_rows(
                    &app.composer.pending,
                    composer_width,
                    inner.height,
                )
        },
    )
}

pub fn render_chats_with_plan(
    frame: &mut Frame,
    app: &mut App,
    media_render_plan: &mut crate::app::events::MediaRenderPlan,
    visibility_plan: &mut VisibilityPlan,
    area: Rect,
) {
    if area.is_empty() && app.contact_info.is_some() {
        return;
    }
    // Outer block wrapping messages + composer, like Concord's panel_block_owned
    let outer_title = app
        .open_chat()
        .map(|chat| app.contact_name(&chat))
        .unwrap_or_else(|| std::sync::Arc::from("Chat"));
    let outer_border_color = if app.focus_pane == FocusPane::Conversation {
        if app.conversation_mode == ConversationMode::ComposerEditing {
            app.theme.accent(ratatui::style::Color::Cyan)
        } else {
            app.theme.accent(ratatui::style::Color::Green)
        }
    } else {
        app.theme.border(ratatui::style::Color::White)
    };
    // Build the status string (action_notice, picker, menu) so we can drop it
    // on the right edge of the outer block. Keeping it here instead of painting
    // a separate Paragraph avoids it sticking around after it should disappear.
    let status = if app.logout_in_progress {
        Some("Logging out…".into())
    } else if app.pending_logout {
        // Reuse the top-right menu strip interaction (j/k + Enter/Esc),
        // mirroring the message menu format.
        Some(
            ["Confirm logout", "Cancel"]
                .iter()
                .enumerate()
                .map(|(index, label)| {
                    format!(
                        "{} {}",
                        if index == app.logout_menu_index {
                            ">"
                        } else {
                            " "
                        },
                        label
                    )
                })
                .collect::<Vec<_>>()
                .join(" | "),
        )
    } else if let Some((actions, selected)) = &app.message_menu {
        Some(
            actions
                .iter()
                .enumerate()
                .map(|(index, action)| {
                    format!(
                        "{} {:?}",
                        if index == *selected { ">" } else { " " },
                        action
                    )
                })
                .collect::<Vec<_>>()
                .join(" | "),
        )
    } else {
        action_notice_text(app)
    };
    let selected_chat = app.open_chat();
    let now = app.now();
    let marker = app.selected_presence.marker(selected_chat.as_ref(), now);
    let marker_span = marker.map(|marker| match marker {
        crate::app::presence::PresenceMarker::Online => Span::styled(
            "●",
            Style::default().fg(app.theme.unread(ratatui::style::Color::Green)),
        ),
        crate::app::presence::PresenceMarker::RecentlyOffline => Span::styled(
            "●",
            Style::default().fg(app.theme.attention(ratatui::style::Color::Yellow)),
        ),
        crate::app::presence::PresenceMarker::Offline => Span::raw("○"),
    });
    let mut title = vec![Span::raw(" ")];
    if let Some(marker) = marker_span {
        title.extend([marker, Span::raw(" ")]);
    }
    title.extend([Span::raw(outer_title.to_string()), Span::raw(" ")]);
    let mut outer_block = Block::bordered()
        .style(app.theme.base())
        .title(Line::from(title))
        .border_style(Style::default().fg(outer_border_color));
    if let Some(status) = status {
        // Reserve room for the left title plus its surrounding spaces so the
        // right-aligned notice doesn't overlap it. Truncate with "…" when it
        // doesn't fit; the contact name wins over ephemeral status text.
        let marker_width = usize::from(marker.is_some()) * 2;
        let prefix_len =
            textwrap::core::display_width(format!(" {outer_title} ").as_str()) + marker_width;
        let available = (area.width as usize).saturating_sub(prefix_len + 2);
        let truncated = truncate_with_ellipsis(&status, available);
        if !truncated.is_empty() {
            outer_block = outer_block.title(Line::from(truncated).right_aligned());
        }
    }
    let inner = outer_block.inner(area);
    frame.render_widget(outer_block, area);

    let composer_blocked = app.composer_blocked();
    let (chat_area, composer_area) = chat_content_areas(app, inner);

    let mut history_area = chat_area;

    if let Some(search) = &app.conversation_search
        && app.open_chat.as_ref() == Some(&search.chat)
        && app.focus_pane == FocusPane::Conversation
        && app.conversation_mode == ConversationMode::MessageNavigation
        && !chat_area.is_empty()
    {
        let [search_area, remaining] =
            Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(chat_area);
        let matches = app.conversation_search_matches();
        let feedback = if search.query.is_empty() {
            String::new()
        } else if matches.is_empty() {
            " · Sin coincidencias".to_owned()
        } else if let Some(position) = matches
            .iter()
            .position(|index| Some(*index) == app.message_list_state.selected)
        {
            format!(" · {}/{} coincidencias", position + 1, matches.len())
        } else {
            format!(" · {} coincidencias", matches.len())
        };
        frame.render_widget(
            Paragraph::new(format!("/{}{feedback}", search.query))
                .fg(app.theme.attention(ratatui::style::Color::Yellow)),
            search_area,
        );
        history_area = remaining;
    }
    if app.open_chat().is_none() {
        render_chat_empty_state(frame, app, history_area);
    } else {
        app.record_phase(Phase::MessageListRenderLayout, |app| {
            render_messages_with_plan(frame, app, media_render_plan, visibility_plan, history_area)
        });
    }

    if let Some(chat_jid) = app.open_chat() {
        let input_title = if composer_blocked {
            " Admin-only group "
        } else if app.conversation_mode == ConversationMode::EditingMessage {
            " Edit message (Enter save, Esc cancel) "
        } else if app.conversation_mode == ConversationMode::ComposerEditing {
            match app.vim_composer_mode {
                Some(VimComposerMode::Normal) => " Vim Normal (i insert, Esc exit) ",
                Some(VimComposerMode::Insert) => " Vim Insert (Esc normal) ",
                None => " Message input ",
            }
        } else {
            " Message input "
        };
        let navigation_hint =
            (app.conversation_mode == ConversationMode::MessageNavigation).then(|| {
                format!(
                    "Press i to write in {} (Ctrl+O attach) | Space 1 sections | Space 2 chats",
                    app.contact_name(&chat_jid)
                )
            });
        render_composer(
            frame,
            app,
            composer_area,
            input_title,
            navigation_hint.as_deref(),
            None,
        );
    }

    // Render the picker last within the conversation pane. This keeps it
    // outside the composer's clipped input rectangle and above the messages,
    // while draw() still renders higher-priority full-pane modals afterwards.
    if app.open_chat().is_some() && !app.composer_blocked() && app.composer.mention_picker_active()
    {
        render_mention_picker(frame, app, chat_area, composer_area);
    }
}

pub(super) fn action_notice_text(app: &App) -> Option<String> {
    app.action_notice.as_ref().map(|notice| match notice {
        crate::app::actions::ActionNotice::Forwarded {
            succeeded,
            failed,
            failure,
        } => {
            if *failed == 0 {
                format!("Forwarded: {succeeded}")
            } else {
                let reason = match failure {
                    whatsrust::ForwardFailure::SourceUnavailable => "Source unavailable",
                    whatsrust::ForwardFailure::InvalidSource => "Invalid source",
                    whatsrust::ForwardFailure::InvalidDestination => "Invalid destination",
                    whatsrust::ForwardFailure::SendFailed => "Send failed",
                    whatsrust::ForwardFailure::None => "Unknown failure",
                };
                format!("Forwarded: {succeeded} ok, {failed} failed ({reason})")
            }
        }
        crate::app::actions::ActionNotice::ReplyPrivatelyNamed(name) => {
            format!("Replying to {name} privately")
        }
        crate::app::actions::ActionNotice::PhoneLookup(message) => message.clone(),
        _ => format!("{notice:?}"),
    })
}

pub(super) fn render_composer(
    frame: &mut Frame,
    app: &mut App,
    area: Rect,
    title: &str,
    navigation_hint: Option<&str>,
    submission_feedback: Option<&str>,
) {
    let border_color = match (app.selected_section, app.status_composition) {
        (Section::Status, StatusCompositionState::Authoring) => ratatui::style::Color::Cyan,
        (Section::Status, StatusCompositionState::Navigating) => ratatui::style::Color::Green,
        (Section::Status, StatusCompositionState::Submitting) => ratatui::style::Color::White,
        _ if app.focus_pane == FocusPane::Conversation => {
            if app.conversation_mode == ConversationMode::ComposerEditing {
                ratatui::style::Color::Cyan
            } else {
                ratatui::style::Color::Green
            }
        }
        _ => ratatui::style::Color::White,
    };
    let border_color = if app.focus_pane == FocusPane::Conversation
        || app.status_composition != StatusCompositionState::Inactive
    {
        app.theme.accent(border_color)
    } else {
        app.theme.border(border_color)
    };
    let input_block = Block::bordered()
        .style(app.theme.base())
        .title(title)
        .border_set(symbols::border::ROUNDED)
        .border_style(Style::default().fg(border_color));
    frame.render_widget(&input_block, area);

    let mut input_area = input_block.inner(area);
    if let Some(feedback) = submission_feedback {
        frame.render_widget(Paragraph::new(feedback).fg(border_color), input_area);
    } else if app.selected_section != Section::Status && app.composer_blocked() {
        frame.render_widget(
            Paragraph::new(crate::app::ADMIN_ONLY_GROUP_MESSAGE).fg(border_color),
            input_area,
        );
    } else if let Some(hint) = navigation_hint {
        frame.render_widget(Paragraph::new(hint).fg(border_color), input_area);
    } else {
        if let Some(msg) = &app.composer.quote
            && input_area.height > 1
        {
            let [quote_area, remaining] =
                Layout::vertical([Constraint::Length(1), Constraint::Percentage(100)])
                    .areas(input_area);
            input_area = remaining;
            frame.render_widget(
                Paragraph::new(format!("> {}", get_quoted_text(msg)))
                    .fg(app.theme.muted(ratatui::style::Color::DarkGray)),
                quote_area,
            );
        }

        use crate::app::composer_preview::{MAX_PREVIEWS, PREVIEW_HEIGHT, PREVIEW_WIDTH, eligible};
        if input_area.width >= PREVIEW_WIDTH
            && input_area.height >= PREVIEW_HEIGHT + 2
            && app.composer.pending.iter().any(eligible)
        {
            let [previews, remaining] =
                Layout::vertical([Constraint::Length(PREVIEW_HEIGHT), Constraint::Min(1)])
                    .areas(input_area);
            input_area = remaining;
            for (index, attachment) in app
                .composer
                .pending
                .iter()
                .filter(|item| eligible(item))
                .take(MAX_PREVIEWS.min(usize::from(previews.width / PREVIEW_WIDTH)))
                .enumerate()
            {
                let cell = Rect::new(
                    previews.x + index as u16 * PREVIEW_WIDTH,
                    previews.y,
                    PREVIEW_WIDTH,
                    PREVIEW_HEIGHT,
                );
                if let Some(protocol) = app.composer_previews.protocol_mut(attachment) {
                    let size = protocol
                        .size_for(Resize::default(), Size::new(PREVIEW_WIDTH, PREVIEW_HEIGHT));
                    let image_area = Rect::new(
                        cell.x + cell.width.saturating_sub(size.width) / 2,
                        cell.y + cell.height.saturating_sub(size.height) / 2,
                        size.width,
                        size.height,
                    );
                    StatefulImage::default().render(image_area, frame.buffer_mut(), protocol);
                } else {
                    frame.render_widget(
                        Paragraph::new(truncate_with_ellipsis(
                            attachment.display_name(),
                            usize::from(PREVIEW_WIDTH),
                        ))
                        .fg(app.theme.muted(ratatui::style::Color::DarkGray)),
                        cell,
                    );
                }
            }
        }

        let labels = attachment_preview_lines(&app.composer.pending);
        let visible_labels = labels
            .len()
            .min(usize::from(input_area.height.saturating_sub(1)));
        for (index, preview) in labels.iter().take(visible_labels).enumerate() {
            let preview = if index + 1 == visible_labels && labels.len() > visible_labels {
                format!("+{} attachments", labels.len() - index)
            } else {
                format!("🔗 {preview}")
            };
            let [attach_area, remaining] =
                Layout::vertical([Constraint::Length(1), Constraint::Percentage(100)])
                    .areas(input_area);
            input_area = remaining;
            frame.render_widget(
                Paragraph::new(preview).fg(app.theme.muted(ratatui::style::Color::DarkGray)),
                attach_area,
            );
        }

        let composer_width = area.width.saturating_sub(2);
        let composer_layout = app
            .composer
            .visual_layout(app.composer_direction, composer_width);
        let composer_cursor = app
            .composer
            .visual_cursor(composer_width, app.composer_direction);
        let cursor_row = composer_cursor.0;
        let scroll_top = cursor_row
            .saturating_add(1)
            .saturating_sub(input_area.height as usize);
        let lines = if app.composer.input.lines().iter().all(String::is_empty) {
            let alignment = composer_layout
                .lines()
                .first()
                .and_then(|line| line.alignment)
                .unwrap_or(Alignment::Left);
            vec![Line::from(app.composer.input.placeholder_text().to_owned()).alignment(alignment)]
        } else {
            composer_layout.lines()
        };
        frame.render_widget(
            Paragraph::new(lines).scroll((scroll_top.min(u16::MAX as usize) as u16, 0)),
            input_area,
        );
        if app.focus_pane == FocusPane::Conversation && !input_area.is_empty() {
            frame.set_cursor_position(composer_cursor_position(
                input_area,
                (cursor_row.saturating_sub(scroll_top), composer_cursor.1),
            ));
        }
    }
}

#[cfg(test)]
mod action_notice_tests {
    use super::action_notice_text;
    use crate::app::{actions::ActionNotice, test_support::TestApp};

    #[test]
    fn phone_lookup_notice_renders_only_the_friendly_message() {
        let mut app = TestApp::new();
        for message in [
            "Could not check number",
            "Number check timed out",
            "WhatsApp returned no number result",
            "WhatsApp returned a mismatched number result",
            "WhatsApp returned a mismatched query result",
            "WhatsApp returned only a LID without a phone number",
            "WhatsApp returned a different phone number",
            "Lookup comparison PN(d/n/i)=0/1/1 JID(d/n/i)=0/0/1",
            "Lookup comparison PN(d/n/i)=0/0/1 JID(d/n/i)=0/1/1",
            "Lookup comparison PN(d/n/i)=1/1/0 JID(d/n/i)=0/0/1",
            "Lookup comparison PN(d/n/i)=0/0/1 JID(d/n/i)=1/1/0",
            "Lookup comparison PN(d/n/i)=1/0/1 JID(d/n/i)=0/1/1",
            "Lookup comparison PN(d/n/i)=0/1/1 JID(d/n/i)=0/1/1",
            "Could not verify number",
            "WhatsApp is not connected",
            "Number is not on WhatsApp",
            "Use + followed by 7-15 digits",
        ] {
            app.action_notice = Some(ActionNotice::PhoneLookup(message.into()));
            assert_eq!(action_notice_text(&app), Some(message.to_owned()));
        }
    }

    #[test]
    fn existing_notice_formatting_is_preserved() {
        let mut app = TestApp::new();
        assert_eq!(action_notice_text(&app), None);
        app.unavailable("send failed");
        assert_eq!(
            action_notice_text(&app).as_deref(),
            Some("Unavailable(\"send failed\")")
        );
        app.action_notice = Some(ActionNotice::Cancelled);
        assert_eq!(action_notice_text(&app).as_deref(), Some("Cancelled"));
        app.action_notice = Some(ActionNotice::Forwarded {
            succeeded: 2,
            failed: 0,
            failure: whatsrust::ForwardFailure::None,
        });
        assert_eq!(action_notice_text(&app).as_deref(), Some("Forwarded: 2"));
        app.action_notice = Some(ActionNotice::Forwarded {
            succeeded: 1,
            failed: 1,
            failure: whatsrust::ForwardFailure::SendFailed,
        });
        assert_eq!(
            action_notice_text(&app).as_deref(),
            Some("Forwarded: 1 ok, 1 failed (Send failed)")
        );
        app.action_notice = Some(ActionNotice::ReplyPrivatelyNamed(
            "Synthetic contact".into(),
        ));
        assert_eq!(
            action_notice_text(&app).as_deref(),
            Some("Replying to Synthetic contact privately")
        );
    }
}

#[cfg(test)]
mod connection_feedback_tests {
    use ratatui::{Terminal, backend::TestBackend};

    use std::time::{Duration, Instant};
    use whatsrust::Event;

    use super::draw_with_plan;
    use crate::app::{
        connection_feedback::ConnectionFeedback,
        events::MediaRenderPlan,
        read_receipts::VisibilityPlan,
        test_support::{FakeCommunityQuery, TestApp, message},
    };

    #[test]
    fn confirmed_connection_is_visible_in_the_inbox() {
        let mut app = TestApp::new();
        let community_query = FakeCommunityQuery::default();
        community_query
            .results
            .lock()
            .unwrap()
            .push_back(Err(whatsrust::CommunitiesError::BridgeUnavailable));
        app.set_community_query(Box::new(community_query));
        assert!(app.handle_whatsapp_event(Event::ConnectionConfirmed));
        assert_eq!(draw_inbox(&mut app).1, "WhatsApp: Connected");
        // Presence readiness still refreshes the inbox, but cannot claim a connection.
        assert!(app.handle_whatsapp_event(Event::ConnectionOffline));
        assert!(!app.handle_whatsapp_event(Event::Connected));
        assert_eq!(
            draw_inbox(&mut app).1,
            "WhatsApp: Offline · showing local history"
        );
    }

    #[test]
    fn inbox_distinguishes_connecting_offline_and_invalidated_without_hiding_history() {
        let directory = tempfile::tempdir().unwrap();
        let chat = whatsrust::JID::from("15550000001@s.whatsapp.net".to_owned());
        let mut cached = message(&chat, "cached-message", 1);
        cached.message = whatsrust::MessageContent::Text("Cached message".into());
        {
            let app = TestApp::with_database(directory.path());
            app.db_handler.add_message(&cached);
        }
        let mut app = TestApp::with_database(directory.path());
        app.load_data_from_db();
        app.open_chat_by_jid(chat);
        let now = Instant::now();
        app.connection_feedback = Some(ConnectionFeedback::connecting(now));
        let (body, footer) = draw_inbox(&mut app);
        assert!(body.contains("Cached message"), "{body}");
        assert_eq!(footer, "WhatsApp: Connecting…");

        assert!(app.handle_whatsapp_event(Event::ConnectionOffline));
        let (offline_body, footer) = draw_inbox(&mut app);
        assert_eq!(offline_body, body);
        assert_eq!(footer, "WhatsApp: Offline · showing local history");

        assert!(app.handle_whatsapp_event(Event::SessionInvalidated));
        assert!(!app.handle_whatsapp_event(Event::ConnectionOffline));
        assert!(!app.handle_whatsapp_event(Event::ConnectionConfirmed));
        assert!(!app.handle_whatsapp_event(Event::Connected));
        let (invalidated_body, footer) = draw_inbox(&mut app);
        assert_eq!(invalidated_body, body);
        assert_eq!(footer, "WhatsApp: Session ended · restart to link again");

        drop(app);
        let mut reopened = TestApp::with_database(directory.path());
        reopened.load_data_from_db();
        assert!(reopened.messages.contains_key(&cached.info.id));
    }

    #[test]
    fn unconfirmed_connection_becomes_offline_at_the_deadline() {
        let mut app = TestApp::new();
        let now = Instant::now();
        let mut feedback = ConnectionFeedback::connecting(now);
        assert!(!feedback.expire(now + Duration::from_secs(14)));
        assert!(feedback.expire(now + Duration::from_secs(15)));
        assert!(feedback.deadline().is_none());
        app.connection_feedback = Some(feedback);
        assert_eq!(
            draw_inbox(&mut app).1,
            "WhatsApp: Offline · showing local history"
        );
    }

    #[test]
    fn retryable_explicit_logout_clears_connected_footer() {
        for result in [
            whatsrust::LogoutStatus::LocalOnly,
            whatsrust::LogoutStatus::Failed,
        ] {
            let mut app = TestApp::new();
            app.connection_feedback = Some(ConnectionFeedback::Connected);
            app.logout_in_progress = true;
            assert!(app.handle_whatsapp_event(Event::LogoutResult(result)));
            assert!(!app.should_quit);
            assert_eq!(
                draw_inbox(&mut app).1,
                "WhatsApp: Offline · showing local history"
            );
        }
    }

    fn draw_inbox(app: &mut TestApp) -> (String, String) {
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal
            .draw(|frame| {
                draw_with_plan(
                    frame,
                    app,
                    &mut MediaRenderPlan::default(),
                    &mut VisibilityPlan::default(),
                );
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        let body = (0..23)
            .flat_map(|y| (0..80).map(move |x| buffer[(x, y)].symbol()))
            .collect();
        let footer: String = (0..80).map(|x| buffer[(x, 23)].symbol()).collect();
        (body, footer.trim_end().to_owned())
    }
}

#[cfg(test)]
mod composer_focus_tests {
    use ratatui::{Terminal, backend::TestBackend, layout::Rect, style::Color};

    use super::render_composer;
    use crate::app::{
        actions::{ConversationMode, FocusPane, Section},
        test_support::TestApp,
    };

    #[test]
    fn composer_paints_live_styles_at_wide_and_narrow_terminal_sizes() {
        use crate::app::actions::StatusCompositionState;
        use ratatui::style::Modifier;
        for (width, height) in [(80, 24), (140, 40), (180, 50)] {
            let mut app = TestApp::new();
            app.selected_section = Section::Status;
            app.status_composition = StatusCompositionState::Authoring;
            app.focus_pane = FocusPane::Conversation;
            let source = "*one* **two** tail";
            app.composer.insert_text(source);
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal
                .draw(|frame| {
                    render_composer(
                        frame,
                        &mut app,
                        Rect::new(0, 0, width, 4),
                        " Compose ",
                        None,
                        None,
                    );
                })
                .unwrap();
            let buffer = terminal.backend().buffer();
            let row = (1..width - 1)
                .map(|x| buffer[(x, 1)].symbol())
                .collect::<String>();
            assert!(row.starts_with("one two tail"), "{row}");
            assert!(buffer[(1, 1)].modifier.contains(Modifier::BOLD));
            assert_eq!(app.composer.text(), source);
        }
    }

    #[test]
    fn ordinary_chat_composer_preserves_its_focus_colors() {
        for (focus, mode, expected) in [
            (
                FocusPane::Conversation,
                ConversationMode::ComposerEditing,
                Color::Cyan,
            ),
            (
                FocusPane::Conversation,
                ConversationMode::MessageNavigation,
                Color::Green,
            ),
            (
                FocusPane::ChatList,
                ConversationMode::ComposerEditing,
                Color::White,
            ),
        ] {
            let mut app = TestApp::new();
            app.selected_section = Section::Chats;
            app.focus_pane = focus;
            app.conversation_mode = mode;
            let mut terminal = Terminal::new(TestBackend::new(50, 4)).unwrap();
            terminal
                .draw(|frame| {
                    render_composer(
                        frame,
                        &mut app,
                        Rect::new(0, 0, 50, 4),
                        " Compose ",
                        None,
                        None,
                    )
                })
                .unwrap();
            assert_eq!(
                terminal.backend().buffer()[(0, 0)].fg,
                expected,
                "chat focus {focus:?}, mode {mode:?}"
            );
        }
    }
}

#[cfg(test)]
mod chat_filter_layout_tests {
    use super::draw_with_plan;
    use crate::app::{
        Chat, actions::Section, events::MediaRenderPlan, read_receipts::VisibilityPlan,
        test_support::TestApp,
    };
    use ratatui::{
        Terminal,
        backend::TestBackend,
        style::{Color, Modifier},
    };
    use whatsrust as wr;

    fn filter_row(
        app: &mut TestApp,
        terminal: &mut Terminal<TestBackend>,
    ) -> (String, Option<(Color, Modifier)>) {
        let mut media = MediaRenderPlan::default();
        let mut visibility = VisibilityPlan::default();
        terminal
            .draw(|frame| draw_with_plan(frame, &mut app.app, &mut media, &mut visibility))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let row = (0..terminal.size().unwrap().width)
            .map(|x| buffer[(x, 0)].symbol())
            .collect::<String>();
        let marker_style = row.find('@').map(|x| {
            let cell = &buffer[(x as u16, 0)];
            (cell.fg, cell.modifier)
        });
        (row, marker_style)
    }

    #[test]
    fn archived_filter_alerts_only_for_unread_archived_group_mentions_or_replies() {
        let mut app = TestApp::new();
        let archived_direct = wr::JID::from("archived-direct@s.whatsapp.net".to_owned());
        let archived_group = wr::JID::from("archived-group@g.us".to_owned());
        let active_group = wr::JID::from("active-group@g.us".to_owned());
        for chat in [&archived_direct, &archived_group, &active_group] {
            app.chats.insert(
                chat.clone(),
                Chat {
                    jid: chat.clone(),
                    last_message_time: Some(1),
                },
            );
        }
        app.sorted_chats = vec![
            archived_direct.clone(),
            archived_group.clone(),
            active_group.clone(),
        ];
        app.set_archived_chat_settings([archived_direct.clone(), archived_group.clone()]);
        let mut terminal = Terminal::new(TestBackend::new(100, 18)).unwrap();
        let plain = "[All]  Unread  Groups  Archived  (Tab)";
        assert!(filter_row(&mut app, &mut terminal).0.starts_with(plain));

        let mut direct = crate::app::test_support::message(&archived_direct, "direct", 2);
        direct.info.mentions_self = true;
        app.add_message(direct);
        app.add_message(crate::app::test_support::message(
            &archived_group,
            "ordinary",
            3,
        ));
        let mut active = crate::app::test_support::message(&active_group, "active", 4);
        active.info.mentions_self = true;
        app.add_message(active);
        assert!(
            filter_row(&mut app, &mut terminal)
                .0
                .starts_with("[All 1]  Unread 1  Groups 1  Archived 2  (Tab)")
        );

        let mut mention = crate::app::test_support::message(&archived_group, "mention", 5);
        mention.info.mentions_self = true;
        app.add_message(mention);
        let (row, color) = filter_row(&mut app, &mut terminal);
        assert!(
            row.starts_with("[All 1]  Unread 1  Groups 1  @ Archived 2  (Tab)"),
            "{row:?}"
        );
        assert_eq!(color.map(|style| style.0), Some(Color::Yellow));
        assert!(color.unwrap().1.contains(Modifier::BOLD));

        app.mark_chat_read_at_latest(&archived_group);
        app.chat_filter = crate::app::ChatFilter::Archived;
        let (row, color) = filter_row(&mut app, &mut terminal);
        assert!(
            row.starts_with("All 1  Unread 1  Groups 1  [Archived 1]  (Tab)"),
            "{row:?}"
        );
        assert_eq!(color, None);

        let mut own = crate::app::test_support::message(&archived_group, "own", 6);
        own.info.is_from_me = true;
        app.add_message(own);
        app.mark_chat_read_at_latest(&archived_group);
        let mut reply = crate::app::test_support::message(&archived_group, "reply", 7);
        reply.info.quote_id = Some("own".into());
        app.add_message(reply);
        let (row, color) = filter_row(&mut app, &mut terminal);
        assert!(
            row.starts_with("All 1  Unread 1  Groups 1  @ [Archived 2]  (Tab)"),
            "{row:?}"
        );
        assert_eq!(color.map(|style| style.0), Some(Color::Yellow));
        assert!(color.unwrap().1.contains(Modifier::BOLD));
    }

    #[test]
    fn archived_filter_colors_its_label_only_with_unread_group_attention() {
        let mut app = TestApp::new();
        let group = wr::JID::from("archived-attention@g.us".to_owned());
        app.chats.insert(
            group.clone(),
            Chat {
                jid: group.clone(),
                last_message_time: Some(1),
            },
        );
        app.sorted_chats.push(group.clone());
        app.set_archived_chat_settings([group.clone()]);
        let mut terminal = Terminal::new(TestBackend::new(100, 18)).unwrap();
        let (row, _) = filter_row(&mut app, &mut terminal);
        let label_x = row.find("Archived").unwrap() as u16;
        assert_ne!(terminal.backend().buffer()[(label_x, 0)].fg, Color::Yellow);

        let mut mention = crate::app::test_support::message(&group, "mention", 2);
        mention.info.mentions_self = true;
        app.add_message(mention);
        let (row, _) = filter_row(&mut app, &mut terminal);
        let label_x = row.find("Archived").unwrap() as u16;
        let cell = &terminal.backend().buffer()[(label_x, 0)];
        assert_eq!(cell.fg, Color::Yellow);
        assert!(cell.modifier.contains(Modifier::BOLD));

        app.chat_filter = crate::app::ChatFilter::Archived;
        let (row, _) = filter_row(&mut app, &mut terminal);
        let label_x = row.find("Archived").unwrap() as u16;
        assert_eq!(terminal.backend().buffer()[(label_x, 0)].fg, Color::Yellow);

        app.mark_chat_read_at_latest(&group);
        let (row, _) = filter_row(&mut app, &mut terminal);
        let label_x = row.find("Archived").unwrap() as u16;
        assert_ne!(terminal.backend().buffer()[(label_x, 0)].fg, Color::Yellow);
    }

    #[test]
    fn chats_filter_row_sits_above_sections_contacts_and_conversation() {
        let mut app = TestApp::new();
        let mut terminal = Terminal::new(TestBackend::new(100, 18)).unwrap();
        let mut media = MediaRenderPlan::default();
        let mut visibility = VisibilityPlan::default();

        terminal
            .draw(|frame| draw_with_plan(frame, &mut app.app, &mut media, &mut visibility))
            .unwrap();

        let buffer = terminal.backend().buffer();
        let first_line = (0..100)
            .map(|x| buffer[(x, 0)].symbol())
            .collect::<String>();
        assert!(
            first_line.starts_with("[All]  Unread  Groups  Archived  (Tab)"),
            "filter row must start at the full interface edge: {first_line:?}"
        );
        for x in [0, 14, 44] {
            assert_eq!(
                buffer[(x, 1)].symbol(),
                "┌",
                "pane at x={x} must start below filters"
            );
        }
    }

    #[test]
    fn status_panes_keep_their_existing_top_row() {
        let mut app = TestApp::new();
        app.selected_section = Section::Status;
        let mut terminal = Terminal::new(TestBackend::new(100, 18)).unwrap();
        let mut media = MediaRenderPlan::default();
        let mut visibility = VisibilityPlan::default();

        terminal
            .draw(|frame| draw_with_plan(frame, &mut app.app, &mut media, &mut visibility))
            .unwrap();

        let buffer = terminal.backend().buffer();
        for x in [0, 14, 44] {
            assert_eq!(
                buffer[(x, 0)].symbol(),
                "┌",
                "status pane at x={x} must not move"
            );
        }
    }
}

#[cfg(test)]
mod update_notice_tests {
    use super::empty_chat_lines;

    #[test]
    fn empty_chat_notice_is_discreet_and_uses_public_command() {
        let text = empty_chat_lines(Some("9.9.9"), super::theme::Theme::default())
            .into_iter()
            .map(|line| line.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("Update available: v9.9.9"));
        assert!(text.contains("Run wp-tui update to install"));
        assert!(!text.contains("wptui update"));
    }
}

fn mention_picker_area(app: &App, conversation: Rect, composer: Rect) -> Option<Rect> {
    let labels = app.composer.mention_picker_labels();
    if labels.is_empty() {
        return None;
    }
    let widest = labels
        .iter()
        .map(|label| textwrap::core::display_width(format!("@{label}").as_str()))
        .max()
        .unwrap_or(0);
    composer_mention_picker_area(conversation, composer, labels.len(), widest)
}

fn render_mention_picker(frame: &mut Frame, app: &App, conversation: Rect, composer: Rect) {
    let labels = app.composer.mention_picker_labels();
    let Some(area) = mention_picker_area(app, conversation, composer) else {
        return;
    };
    let visible_count = usize::from(area.height.saturating_sub(2))
        .min(labels.len())
        .min(6);
    let selected = app
        .composer
        .mention_picker_selected()
        .min(labels.len().saturating_sub(1));
    let window = mention_picker_window(selected, labels.len(), visible_count);
    let lines = labels[window.clone()]
        .iter()
        .enumerate()
        .map(|(offset, label)| {
            let selected_row = window.start + offset == selected;
            let prefix = if selected_row { "› " } else { "  " };
            let line = format!("{prefix}@{label}");
            if selected_row {
                Line::from(Span::styled(
                    line,
                    app.theme
                        .selection(
                            Style::default()
                                .fg(ratatui::style::Color::Black)
                                .bg(ratatui::style::Color::Cyan),
                        )
                        .bold(),
                ))
            } else {
                Line::from(line)
            }
        })
        .collect::<Vec<_>>();
    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(lines).block(
            Block::bordered()
                .title(" Mentions ")
                .style(app.theme.base())
                .border_style(Style::default().fg(app.theme.accent(ratatui::style::Color::Cyan))),
        ),
        area,
    );
}

fn mention_picker_window(
    selected: usize,
    candidate_count: usize,
    visible_count: usize,
) -> std::ops::Range<usize> {
    if candidate_count == 0 || visible_count == 0 {
        return 0..0;
    }
    let visible_count = visible_count.min(candidate_count).min(6);
    let selected = selected.min(candidate_count - 1);
    let start = selected
        .saturating_sub(visible_count.saturating_sub(1))
        .min(candidate_count.saturating_sub(visible_count));
    start..start + visible_count
}

fn render_attachment_viewer(
    frame: &mut Frame,
    app: &mut App,
    media_render_plan: &mut crate::app::events::MediaRenderPlan,
) {
    let Some(viewer) = app.attachment_viewer.as_ref().cloned() else {
        return;
    };
    let layout = viewer_preview_layout(frame.area(), app.viewer_zoom);
    if layout.modal.is_empty() {
        return;
    }

    let hint = format!(
        "{:?}: {} [{}/{}] {:?} | zoom {}% | h/l arrows nav | -/+ zoom | x open | s save as | Esc close",
        viewer.kind,
        viewer.path,
        viewer.index + 1,
        viewer.attachment_count,
        viewer.status,
        app.viewer_zoom,
    );
    frame.render_widget(Clear, layout.modal);
    frame.render_widget(
        Block::bordered()
            .title("Attachment viewer")
            .style(app.theme.base()),
        layout.modal,
    );
    if viewer.save_as.is_none() {
        let text = viewer
            .saved_path
            .as_ref()
            .map_or(hint, |path| format!("Saved to:\n{path}"));
        frame.render_widget(Paragraph::new(text).wrap(Wrap { trim: false }), layout.hint);
    }

    if matches!(viewer.kind, wr::FileKind::Image | wr::FileKind::Video)
        && viewer.status != ViewerStatus::Failed
    {
        let key = ViewerPreviewKey::for_attachment(
            viewer.path.clone(),
            viewer.kind.clone(),
            layout.preview.width,
            layout.preview.height,
        );
        if crate::app::events::viewer_preview_needs_load(&app.viewer_preview, &key) {
            media_render_plan.append(crate::app::events::MediaRenderEffect::LoadViewerPreview(
                key,
            ));
        }
    }

    match app.viewer_preview.as_mut() {
        Some(ViewerPreviewState::Ready { key, protocol })
            if key.path == viewer.path
                && key.width == layout.preview.width
                && key.height == layout.preview.height =>
        {
            let render_size = protocol.size_for(
                Resize::default(),
                Size::new(layout.preview.width, layout.preview.height),
            );
            let img_x =
                layout.preview.x + (layout.preview.width.saturating_sub(render_size.width) / 2);
            let img_y =
                layout.preview.y + (layout.preview.height.saturating_sub(render_size.height) / 2);
            let img_area = Rect::new(img_x, img_y, render_size.width, render_size.height);
            StatefulImage::default().render(img_area, frame.buffer_mut(), protocol.as_mut());
        }
        Some(ViewerPreviewState::Failed(_))
            if matches!(viewer.kind, wr::FileKind::Image | wr::FileKind::Video) =>
        {
            frame.render_widget(
                Paragraph::new(format!("Failed to load preview: {}", viewer.path)),
                layout.body,
            );
        }
        _ if matches!(viewer.kind, wr::FileKind::Image | wr::FileKind::Video) => {
            frame.render_widget(
                Paragraph::new(format!("Loading preview: {}", viewer.path)),
                layout.body,
            );
        }
        _ => frame.render_widget(
            Paragraph::new(format!("{:?}: {}", viewer.kind, viewer.path)),
            layout.body,
        ),
    }
    if let Some(picker) = app
        .attachment_viewer
        .as_mut()
        .and_then(|viewer| viewer.save_as.as_mut())
    {
        let modal = centered_modal_layout(frame.area());
        let block = Block::bordered()
            .title(format!(" Save to: {} ", picker.directory.display()))
            .style(app.theme.base());
        let inner = block.inner(modal);
        let [list, name, hint] = Layout::vertical([
            Constraint::Min(1),
            Constraint::Length(1),
            Constraint::Length(2),
        ])
        .areas(inner);
        picker.set_viewport_height(list.height as usize);
        let lines = picker
            .visible_directories()
            .into_iter()
            .enumerate()
            .skip(picker.offset)
            .take(list.height as usize)
            .map(|(index, path)| {
                let cursor = if index == picker.selected { ">" } else { " " };
                Line::from(format!(
                    "{cursor} {}/",
                    path.file_name().unwrap_or_default().to_string_lossy()
                ))
            })
            .collect::<Vec<_>>();
        frame.render_widget(Clear, modal);
        frame.render_widget(block, modal);
        frame.render_widget(Paragraph::new(lines), list);
        frame.render_widget(
            Paragraph::new(format!(
                "Filename: {}{}.{}",
                picker.filename,
                if picker.editing_name { "█" } else { "" },
                picker.extension
            )),
            name,
        );
        let hint_text = if picker.editing_name {
            "Edit basename  Enter save (no overwrite)  Esc browse"
        } else if picker.searching {
            "Type folder filter  Enter open match  Esc browse"
        } else {
            "j/k select  h/← parent  l/→ open  / search  Enter edit name  Esc close"
        };
        let hint_text = if picker.query.is_empty() {
            hint_text.to_owned()
        } else {
            format!("/{query} | {hint_text}", query = picker.query)
        };
        frame.render_widget(Paragraph::new(hint_text).wrap(Wrap { trim: true }), hint);
    }
}

fn render_share_picker(frame: &mut Frame, app: &mut App) {
    let Some(selected_count) = app
        .share_picker
        .as_ref()
        .map(|picker| picker.selected_count())
    else {
        return;
    };
    let modal = centered_modal_layout(frame.area());
    if modal.is_empty() {
        return;
    }
    let block = Block::bordered()
        .title(format!(" Forward message ({selected_count}) "))
        .style(app.theme.base())
        .border_set(symbols::border::ROUNDED);
    let inner = block.inner(modal);
    let [search_area, list_area, hint_area] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(2),
    ])
    .areas(inner);
    app.mouse_hit_map.picker = Some(crate::app::mouse_input::PickerHit {
        kind: crate::app::mouse_input::PickerKind::Share,
        list: list_area,
    });
    if let Some(picker) = app.share_picker.as_mut() {
        picker.set_viewport_height(list_area.height as usize);
    }
    let Some(picker) = app.share_picker.as_ref() else {
        return;
    };
    let visible = picker.visible_contacts();
    let viewport = picker.viewport();
    let line_for = |index: usize| {
        let jid = visible[index];
        let marker = if picker.is_selected(jid) {
            "[x]"
        } else {
            "[ ]"
        };
        let cursor = if index == picker.selected { ">" } else { " " };
        Line::from(format!("{cursor} {marker} {}", app.contact_name(jid)))
    };
    let first_visible =
        wrapped_picker_first_visible(picker.selected, viewport.clone(), list_area, &line_for);
    let items = (first_visible..viewport.end).map(line_for);
    frame.render_widget(Clear, modal);
    frame.render_widget(block, modal);
    frame.render_widget(
        Paragraph::new(format!("Search: {}", picker.query)),
        search_area,
    );
    frame.render_widget(
        Paragraph::new(items.collect::<Vec<_>>()).wrap(Wrap { trim: true }),
        list_area,
    );
    frame.render_widget(
        Paragraph::new(
            "Type to search  ↑/↓, j/k or wheel select  Space toggle  Enter forward  Esc cancel",
        )
        .fg(app.theme.muted(ratatui::style::Color::DarkGray))
        .wrap(Wrap { trim: true }),
        hint_area,
    );
}

fn render_url_picker(frame: &mut Frame, app: &mut App) {
    if app.url_picker.is_none() {
        return;
    }
    let modal = centered_modal_layout(frame.area());
    if modal.is_empty() {
        return;
    }
    let block = Block::bordered()
        .title(" Open link ")
        .style(app.theme.base())
        .border_set(symbols::border::ROUNDED);
    let inner = block.inner(modal);
    let [list_area, hint_area] =
        Layout::vertical([Constraint::Min(1), Constraint::Length(2)]).areas(inner);
    app.mouse_hit_map.picker = Some(crate::app::mouse_input::PickerHit {
        kind: crate::app::mouse_input::PickerKind::Url,
        list: list_area,
    });
    let Some((urls, selected)) = app.url_picker.as_ref() else {
        return;
    };
    let line_for = |index: usize| {
        let marker = if index == *selected { "> " } else { "  " };
        Line::from(format!("{marker}{}", urls[index]))
    };
    let first_visible =
        wrapped_picker_first_visible(*selected, 0..urls.len(), list_area, &line_for);
    let items = (first_visible..urls.len()).map(line_for);
    frame.render_widget(Clear, modal);
    frame.render_widget(block, modal);
    frame.render_widget(
        Paragraph::new(items.collect::<Vec<_>>()).wrap(Wrap { trim: true }),
        list_area,
    );
    frame.render_widget(
        Paragraph::new("↑/↓, j/k or wheel select  Enter open  Esc cancel")
            .fg(app.theme.muted(ratatui::style::Color::DarkGray))
            .wrap(Wrap { trim: true }),
        hint_area,
    );
}

fn render_file_picker(frame: &mut Frame, app: &mut App) {
    let Some(picker) = app.file_picker.as_mut() else {
        return;
    };
    let modal = centered_modal_layout(frame.area());
    if modal.is_empty() {
        return;
    }
    let block = Block::bordered()
        .title(format!(" Attach file: {} ", picker.current_dir().display()))
        .style(app.theme.base())
        .border_set(symbols::border::ROUNDED);
    let inner = block.inner(modal);
    let [search_area, list_area, hint_area] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(2),
    ])
    .areas(inner);
    app.mouse_hit_map.picker = Some(crate::app::mouse_input::PickerHit {
        kind: crate::app::mouse_input::PickerKind::File,
        list: list_area,
    });
    picker.set_viewport_height(list_area.height as usize);
    let visible = picker.visible_entries();
    let viewport = picker.viewport();
    let line_for = |index: usize| {
        let entry = visible[index];
        let cursor = if index == picker.selected { ">" } else { " " };
        let mark = if !entry.is_dir && picker.is_selected(&entry.path) {
            "[x]"
        } else {
            "   "
        };
        Line::from(format!("{cursor}{mark} {}", entry.display_name()))
    };
    let first_visible =
        wrapped_picker_first_visible(picker.selected, viewport.clone(), list_area, &line_for);
    let items = (first_visible..viewport.end).map(line_for);
    frame.render_widget(Clear, modal);
    frame.render_widget(block, modal);
    let filter_line = if picker.searching {
        format!("/{}_", picker.query)
    } else {
        format!("Filter: {}", picker.query)
    };
    frame.render_widget(
        Paragraph::new(format!(
            "{filter_line}  ({} selected)",
            picker.selected_count()
        ))
        .fg(app.theme.muted(ratatui::style::Color::DarkGray)),
        search_area,
    );
    frame.render_widget(
        Paragraph::new(items.collect::<Vec<_>>()).wrap(Wrap { trim: true }),
        list_area,
    );
    frame.render_widget(
        Paragraph::new(
            "j/k or wheel select  h/← up  l/→ open  Spc mark  Enter attach  / search  Esc close",
        )
        .fg(app.theme.muted(ratatui::style::Color::DarkGray))
        .wrap(Wrap { trim: true }),
        hint_area,
    );
}

fn wrapped_picker_first_visible(
    selected: usize,
    viewport: std::ops::Range<usize>,
    area: Rect,
    line_for: impl Fn(usize) -> Line<'static>,
) -> usize {
    if area.is_empty() || selected < viewport.start || selected >= viewport.end {
        return viewport.start;
    }
    // Test the exact wrapped widget output, bounded by the painted viewport.
    // Long entries may use several rows even though selection counts entries.
    let scratch_area = Rect::new(0, 0, area.width, area.height);
    let mut first = selected;
    while first > viewport.start {
        let candidate = first - 1;
        let items = (candidate..=selected).map(&line_for).collect::<Vec<_>>();
        let mut scratch = Buffer::empty(scratch_area);
        Paragraph::new(items)
            .wrap(Wrap { trim: true })
            .render(scratch_area, &mut scratch);
        let cursor_painted = (0..area.height).any(|y| {
            scratch[(0, y)].symbol() == ">"
                && (area.width == 1 || matches!(scratch[(1, y)].symbol(), " " | "["))
        });
        if !cursor_painted {
            break;
        }
        first = candidate;
    }
    first
}

#[cfg(test)]
mod mention_picker_tests {
    use super::{mention_picker_window, reaction_picker_lines, render_keybind_overlays};
    use crate::app::test_support::TestApp;
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn reaction_picker_renders_each_original_reaction_on_its_own_selected_line() {
        let reactions = ["👍", "❤️", "😂", "😮", "😢", "🙏"]
            .map(str::to_owned)
            .to_vec();
        let first_selected = reaction_picker_lines(&reactions, 0);
        assert_eq!(first_selected.len(), 6);
        assert_eq!(
            first_selected,
            vec!["> 👍", "  ❤️", "  😂", "  😮", "  😢", "  🙏"]
        );
        assert_eq!(
            reaction_picker_lines(&reactions, 3),
            vec!["  👍", "  ❤️", "  😂", "> 😮", "  😢", "  🙏"]
        );

        let mut app = TestApp::new();
        app.reaction_picker = Some((reactions, 2));
        let mut terminal = Terminal::new(TestBackend::new(40, 14)).unwrap();
        terminal
            .draw(|frame| render_keybind_overlays(frame, &app.app))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let rows = (0..14)
            .map(|y| (0..40).map(|x| buffer[(x, y)].symbol()).collect::<String>())
            .collect::<Vec<_>>();
        for reaction in ["👍", "❤️", "😂", "😮", "😢", "🙏"] {
            assert_eq!(
                rows.iter().filter(|row| row.contains(reaction)).count(),
                1,
                "reaction {reaction} should occupy its own visible row"
            );
        }
        assert!(rows.iter().any(|row| row.contains("> 😂")));
    }

    #[test]
    fn eight_candidates_use_six_rows_and_keep_each_selection_visible() {
        for selected in 0..8 {
            let window = mention_picker_window(selected, 8, 6);
            assert_eq!(window.len(), 6);
            assert!(window.contains(&selected));
        }
    }
}
