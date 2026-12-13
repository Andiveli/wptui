use ratatui::layout::Rect;
use whatsrust as wr;

use crate::app::App;

use super::{
    AuthorGroupContext, MessageTextMode, message_layout_integration,
    message_list_state::ChatReflow, spacing_after_message,
};

const SELECTION_PADDING: usize = 4;

pub(super) fn reconcile(
    app: &mut App,
    list_area: Rect,
    items: &[wr::MessageId],
    author_groups: &[AuthorGroupContext],
    unread_count: usize,
    text_mode: MessageTextMode,
) -> (usize, isize) {
    let selected = reconciled_index(
        app.message_list_state.selected,
        app.message_list_state
            .selected_message
            .as_ref()
            .and_then(|message_id| items.iter().position(|item| item == message_id)),
        items.len(),
    );
    if app.message_list_state.selected.is_none()
        && app.message_list_state.selected_message.is_some()
    {
        app.message_list_state.select(selected);
    } else if app.message_list_state.selected != selected {
        app.message_list_state.selected = selected;
    }

    let divider_after = unread_count.checked_sub(1);
    let reflowed_viewport = if text_mode == MessageTextMode::Chat {
        app.message_list_state
            .chat_reflow
            .take()
            .map(|hint| reflow_chat(app, list_area, items, author_groups, divider_after, hint))
    } else {
        None
    };
    app.message_list_state.selected_message = selected.map(|index| items[index].clone());
    if let Some(viewport) = reflowed_viewport {
        return viewport;
    }

    let width = list_area.width as isize;
    let previous_offset = app.message_list_state.offset;
    let mut previous_anchor = app
        .message_list_state
        .viewport_anchor
        .clone()
        .filter(|anchor| {
            anchor.width == width as usize
                && anchor.offset == app.message_list_state.offset
                && anchor.generation == message_layout_integration::height_generation(app)
                && app
                    .message_list_state
                    .selected
                    .is_none_or(|selected| selected >= anchor.index)
                && items
                    .get(anchor.index)
                    .is_some_and(|item| item == &anchor.message_id)
        });
    if let Some(anchor) = previous_anchor.as_mut() {
        let bottom_delta = list_area.bottom() as isize - anchor.bottom as isize;
        anchor.y = anchor.y.saturating_add(bottom_delta);
        anchor.bottom = list_area.bottom();
    }

    if let Some(selected) = app
        .message_list_state
        .selected
        .filter(|_| app.message_list_state.update_selected)
    {
        app.message_list_state.update_selected = false;

        let acc_height = previous_anchor
            .as_ref()
            .filter(|anchor| anchor.index <= selected)
            .map(|anchor| {
                let mut cursor = anchor.y;
                for index in anchor.index..selected {
                    cursor -= message_layout_integration::message_height_for_id(
                        &items[index],
                        width as usize,
                        app.message_list_state.selected == Some(index),
                        author_groups[index],
                        app,
                        text_mode,
                    ) as isize;
                    cursor -= spacing_after_message(
                        index,
                        author_groups,
                        app.message_list_state.selected,
                    ) as isize;
                    if divider_after == Some(index) {
                        cursor -= 1;
                    }
                }
                (list_area.bottom() as isize + app.message_list_state.offset as isize - cursor)
                    as usize
            })
            .unwrap_or_else(|| {
                items
                    .iter()
                    .take(selected)
                    .enumerate()
                    .map(|(index, item)| {
                        usize::from(divider_after == Some(index))
                            + message_layout_integration::message_height_for_id(
                                item,
                                width as usize,
                                app.message_list_state.selected == Some(index),
                                author_groups[index],
                                app,
                                text_mode,
                            )
                            + spacing_after_message(
                                index,
                                author_groups,
                                app.message_list_state.selected,
                            )
                    })
                    .sum::<usize>()
            });

        let selected_height = message_layout_integration::message_height_for_id(
            &items[selected],
            width as usize,
            true,
            author_groups[selected],
            app,
            text_mode,
        );
        let low = acc_height < app.message_list_state.offset + SELECTION_PADDING;
        let high = acc_height + selected_height
            > app
                .message_list_state
                .offset
                .saturating_add((list_area.height as usize).saturating_sub(SELECTION_PADDING));

        if low {
            app.message_list_state.offset = acc_height.saturating_sub(SELECTION_PADDING);
        } else if high {
            app.message_list_state.offset = (acc_height + selected_height + SELECTION_PADDING)
                .saturating_sub(list_area.height as usize);
        }
        if app.message_list_state.offset != previous_offset {
            if let Some(anchor) = previous_anchor.as_mut() {
                let delta = app
                    .message_list_state
                    .offset
                    .abs_diff(previous_offset)
                    .min(isize::MAX as usize) as isize;
                anchor.y = if app.message_list_state.offset >= previous_offset {
                    anchor.y.saturating_add(delta)
                } else {
                    anchor.y.saturating_sub(delta)
                };
                anchor.offset = app.message_list_state.offset;
            }
        }
    }

    previous_anchor
        .map(|anchor| (anchor.index, anchor.y))
        .unwrap_or((
            0,
            list_area.bottom() as isize + app.message_list_state.offset as isize,
        ))
}

fn reflow_chat(
    app: &mut App,
    list_area: Rect,
    items: &[wr::MessageId],
    author_groups: &[AuthorGroupContext],
    divider_after: Option<usize>,
    hint: ChatReflow,
) -> (usize, isize) {
    let anchored = match hint {
        ChatReflow::Anchored(anchor) => {
            let index = if items.get(anchor.index) == Some(&anchor.message_id) {
                Some(anchor.index)
            } else {
                items.iter().position(|id| *id == anchor.message_id)
            };
            index.map(|index| (index, anchor.y.saturating_sub(anchor.bottom as isize)))
        }
        ChatReflow::SelectedOrLatest => None,
    };
    let (index, relative_bottom) = anchored.unwrap_or_else(|| {
        let selected_index = app
            .message_list_state
            .get_selected_message()
            .and_then(|selected| items.iter().position(|id| *id == selected));
        (selected_index.unwrap_or(0), 0)
    });
    let bottom = list_area.bottom() as isize;
    if index == 0 && relative_bottom == 0 {
        app.message_list_state.offset = 0;
        return (0, bottom);
    }

    let selected = app.message_list_state.selected;
    let width = usize::from(list_area.width);
    let height = |app: &mut App, index: usize| {
        message_layout_integration::message_height_for_id(
            &items[index],
            width,
            selected == Some(index),
            author_groups[index],
            app,
            MessageTextMode::Chat,
        )
    };
    let anchor_height = height(app, index);
    if anchor_height == 0 {
        app.message_list_state.offset = 0;
        return (0, bottom);
    }
    // Keep at least one row of the anchor visible even if wrapping or pane height changed.
    let relative_bottom = relative_bottom.clamp(
        1 - list_area.height as isize,
        anchor_height.saturating_sub(1).min(isize::MAX as usize) as isize,
    );
    // Only remeasure rows newer than the anchor, in the same geometry as paint.
    let gap_after = |i| {
        spacing_after_message(i, author_groups, selected) + usize::from(divider_after == Some(i))
    };
    let max_offset = isize::MAX as usize - usize::from(list_area.bottom());
    let distance = (0..index)
        .fold(0usize, |distance, i| {
            distance
                .saturating_add(height(app, i))
                .saturating_add(gap_after(i))
        })
        .min(max_offset);
    let offset = distance
        .saturating_add_signed(relative_bottom)
        .min(max_offset);
    app.message_list_state.offset = offset;
    let latest_bottom = bottom + offset as isize;
    let y = latest_bottom - distance as isize;
    if index > 0 && y.saturating_add(gap_after(index - 1) as isize) < bottom {
        // Newer rows now intersect the viewport too; let paint start from the latest.
        (0, latest_bottom)
    } else {
        (index, y)
    }
}

fn reconciled_index(
    selected: Option<usize>,
    identity_index: Option<usize>,
    len: usize,
) -> Option<usize> {
    selected
        .or(identity_index)
        .map(|index| index.min(len.saturating_sub(1)))
}

#[cfg(test)]
mod tests {
    use super::reconciled_index;

    #[test]
    fn resolves_identity_before_clamping_position() {
        assert_eq!(reconciled_index(None, Some(1), 2), Some(1));
        assert_eq!(reconciled_index(Some(9), None, 2), Some(1));
    }

    #[test]
    fn missing_identity_does_not_select_an_item() {
        assert_eq!(reconciled_index(None, None, 2), None);
        assert_eq!(reconciled_index(None, None, 0), None);
    }
}
