use std::cmp::{max, min};

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    widgets::{Paragraph, Widget},
};
use whatsrust::{self as wr, FileKind};

use crate::app::events::MediaRenderPlan;
use crate::app::read_receipts::VisibilityPlan;
use crate::app::runtime_diagnostics::MessageListCounts;
use crate::app::{App, FileMeta, Metadata};

use super::message_formatting::unread_divider_line;
use super::message_list_state::ViewportAnchor;
use super::{
    AuthorGroupContext, MessageTextMode, preview_height, render_message_with_window,
    spacing_after_message,
};

pub(super) fn render(
    frame: &mut ratatui::Frame,
    app: &mut App,
    list_area: Rect,
    items: &[wr::MessageId],
    author_groups: &[AuthorGroupContext],
    unread_count: usize,
    width: isize,
    start_index: usize,
    mut y: isize,
    counts: &mut MessageListCounts,
    visibility_plan: &mut VisibilityPlan,
    text_mode: MessageTextMode,
    media_render_plan: &mut MediaRenderPlan,
) -> Option<ViewportAnchor> {
    let frame_area = frame.area();
    let divider_after = unread_count.checked_sub(1);
    let mut viewport_anchor = None;

    for (i, item_id) in items.iter().enumerate().skip(start_index) {
        let Some(item) = app.messages.get(item_id).cloned() else {
            app.invalidate_message_sequences_containing(item_id);
            continue;
        };
        let is_selected = app.message_list_state.selected == Some(i);
        let author_group = author_groups[i];
        let height = super::message_layout_integration::message_height_for_id(
            item_id,
            width as usize,
            is_selected,
            author_group,
            app,
            text_mode,
        ) as isize;

        let bottom = y;
        let top = y - height;
        if i + 1 == items.len() {
            app.mouse_hit_map.scroll_up_remaining =
                Some((list_area.top() as isize - top).max(0) as usize);
        }

        if bottom <= list_area.top() as isize {
            break;
        }

        let Some(top_i64) = i64::try_from(top).ok() else {
            break;
        };
        let Some(bottom_i64) = i64::try_from(bottom).ok() else {
            break;
        };
        if height > 0
            && crate::app::read_receipts::intersects(
                top_i64,
                bottom_i64,
                i64::from(list_area.top()),
                i64::from(list_area.bottom()),
            )
        {
            counts.visible_rows = counts.visible_rows.saturating_add(1);
            counts.receipt_candidates = counts.receipt_candidates.saturating_add(1);
            viewport_anchor.get_or_insert((i, y));
            visibility_plan.record_visible_message(&item);
            let message_area = text_mode.message_area(app, &item, list_area);
            let message_offset = message_area.x - list_area.x;
            let visible_top = max(top, list_area.top() as isize) as u16;
            let visible_bottom = min(bottom, list_area.bottom() as isize) as u16;
            if visible_bottom > visible_top {
                app.mouse_hit_map
                    .messages
                    .push(crate::app::mouse_input::MessageHit {
                        area: Rect::new(
                            message_area.x,
                            visible_top,
                            message_area.width,
                            visible_bottom - visible_top,
                        ),
                        id: item_id.clone(),
                    });
            }
            let too_low = top < list_area.top() as isize;
            let too_high = bottom > list_area.bottom() as isize;
            let url_start = app.mouse_hit_map.urls.len();
            let media_start = app.mouse_hit_map.media.len();

            if too_low || too_high {
                // Keep the scratch buffer in list coordinates so native media
                // and clipped hit regions need only the existing translation.
                let mut buf = Buffer::empty(Rect::new(0, 0, width as u16, height as u16));
                let item_area = Rect::new(message_offset, 0, message_area.width, height as u16);

                let available_top = max(top, list_area.top() as isize) as u16;
                let available_bottom = min(bottom, list_area.bottom() as isize) as u16;
                let visible_buf_top = (available_top as isize - top) as u16;
                let visible_buf_height = available_bottom - available_top;
                counts.temporary_buffer_rows = counts
                    .temporary_buffer_rows
                    .saturating_add(u64::from(visible_buf_height));

                let render_image = match &item.message {
                    wr::MessageContent::File(data)
                        if matches!(
                            app.metadata.get(&item.info.id),
                            Some(Metadata::File(FileMeta::Loaded))
                        ) && matches!(
                            data.kind,
                            FileKind::Image | FileKind::Sticker | FileKind::Video
                        ) =>
                    {
                        counts.media_rows = counts.media_rows.saturating_add(1);
                        let image_top = u16::from(is_selected || author_group.starts_group())
                            + u16::from(item.info.quote_id.is_some())
                            + author_group.stack_height() as u16;
                        let image_bottom = image_top + preview_height(&data.kind) as u16;
                        let visible_buf_bottom = visible_buf_top + visible_buf_height;
                        visible_buf_top < image_bottom && visible_buf_bottom > image_top
                    }
                    _ => true,
                };

                render_message_with_window(
                    &mut buf,
                    &item,
                    is_selected,
                    author_group,
                    app,
                    item_area,
                    media_render_plan,
                    render_image,
                    text_mode,
                    crate::ui::native_link_preview::PaintWindow {
                        viewport: list_area,
                        frame: frame_area,
                        offset_x: i64::from(list_area.x),
                        offset_y: top_i64,
                    },
                );

                let buf_area = Rect::new(
                    message_area.x,
                    available_top,
                    message_area.width,
                    visible_buf_height,
                );

                if !buf_area.is_empty() {
                    let mut mapped_area = buf_area;
                    mapped_area.y = visible_buf_top;
                    mapped_area.x = message_offset;

                    let (inject_transmit, media_first_row, media_first_col) = match &item.message {
                        wr::MessageContent::File(data)
                            if matches!(
                                app.metadata.get(&item.info.id),
                                Some(Metadata::File(FileMeta::Loaded))
                            ) && matches!(
                                data.kind,
                                FileKind::Image | FileKind::Sticker | FileKind::Video
                            ) =>
                        {
                            let first_row = u16::from(is_selected || author_group.starts_group())
                                + u16::from(item.info.quote_id.is_some())
                                + author_group.stack_height() as u16;
                            let inject = mapped_area.y > first_row
                                && mapped_area.y < first_row + preview_height(&data.kind) as u16;
                            (
                                inject,
                                first_row,
                                message_offset + if is_selected { 2 } else { 0 },
                            )
                        }
                        _ => (false, 0, 0),
                    };

                    for (row_idx, (screen_row, msg_row)) in
                        buf_area.rows().zip(mapped_area.rows()).enumerate()
                    {
                        for (screen_col, msg_col) in screen_row.columns().zip(msg_row.columns()) {
                            let mut cell = buf[msg_col].clone();
                            if inject_transmit
                                && row_idx == 0
                                && screen_col.x == list_area.left() + media_first_col
                            {
                                let first_sym = buf[(media_first_col, media_first_row)].symbol();
                                if let Some(pos) = first_sym.find("\x1b[s") {
                                    let merged = format!("{}{}", &first_sym[..pos], cell.symbol());
                                    cell.set_symbol(&merged);
                                }
                            }
                            frame.buffer_mut()[screen_col] = cell;
                        }
                    }
                }
            } else {
                if matches!(
                    &item.message,
                    wr::MessageContent::File(data)
                        if matches!(
                            app.metadata.get(&item.info.id),
                            Some(Metadata::File(FileMeta::Loaded))
                        ) && matches!(data.kind, FileKind::Image | FileKind::Sticker | FileKind::Video)
                ) {
                    counts.media_rows = counts.media_rows.saturating_add(1);
                }
                let item_area = Rect {
                    y: top as u16,
                    height: height as u16,
                    ..message_area
                };

                render_message_with_window(
                    frame.buffer_mut(),
                    &item,
                    is_selected,
                    author_group,
                    app,
                    item_area,
                    media_render_plan,
                    true,
                    text_mode,
                    crate::ui::native_link_preview::PaintWindow::direct(list_area, frame_area),
                );
            }
            if too_low || too_high {
                // The clipped renderer painted into an origin-zero buffer.
                // Retain only cells copied to this message's visible viewport.
                let mut url_hits = app.mouse_hit_map.urls.split_off(url_start);
                url_hits.retain_mut(|hit| {
                    map_clipped_hit(&mut hit.area, list_area, top, visible_top, visible_bottom)
                });
                app.mouse_hit_map.urls.extend(url_hits);
                let mut media_hits = app.mouse_hit_map.media.split_off(media_start);
                media_hits.retain_mut(|hit| {
                    map_clipped_hit(&mut hit.area, list_area, top, visible_top, visible_bottom)
                });
                app.mouse_hit_map.media.extend(media_hits);
            }
            for (front, mut region) in media_render_plan.take_stack_regions() {
                let y_offset = if too_low || too_high {
                    region.x = region.x.saturating_add(list_area.left());
                    top
                } else {
                    0
                };
                super::message_stacks::render_region(
                    app,
                    &front,
                    region,
                    list_area,
                    y_offset,
                    frame.buffer_mut(),
                    media_render_plan,
                );
            }
        }

        y -= height
            + spacing_after_message(i, author_groups, app.message_list_state.selected) as isize;
        if divider_after == Some(i) {
            y -= 1;
            if y >= list_area.top() as isize && y < list_area.bottom() as isize {
                Paragraph::new(unread_divider_line(list_area.width as usize)).render(
                    Rect::new(list_area.left(), y as u16, width as u16, 1),
                    frame.buffer_mut(),
                );
            }
        }
    }

    viewport_anchor.and_then(|(index, y)| {
        items.get(index).map(|item| ViewportAnchor {
            index,
            y,
            width: width as usize,
            offset: app.message_list_state.offset,
            generation: app.message_height_cache.generation(),
            message_id: item.clone(),
            bottom: list_area.bottom(),
        })
    })
}

fn map_clipped_hit(
    area: &mut Rect,
    list_area: Rect,
    top: isize,
    visible_top: u16,
    visible_bottom: u16,
) -> bool {
    let Ok(screen_y) = u16::try_from(top + area.y as isize) else {
        return false;
    };
    if screen_y < visible_top || screen_y >= visible_bottom {
        return false;
    }
    let x = area.x.saturating_add(list_area.left());
    let right = x.saturating_add(area.width).min(list_area.right());
    area.x = x;
    area.y = screen_y;
    area.width = right.saturating_sub(x);
    area.width != 0
}
