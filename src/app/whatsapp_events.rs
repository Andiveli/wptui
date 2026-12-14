use super::connection_feedback::ConnectionFeedback;
use super::{App, Chat, MessageAction, MessageActionKind, actions::Section};
use crate::app::chat_store::write_port::PersistChat;
use whatsrust as wr;

pub(crate) fn handle(app: &mut App<'_>, event: wr::Event) -> bool {
    match event {
        wr::Event::AppStateSyncComplete => {
            app.get_contacts();
            app.load_communities();
            app.sort_chats();
            true
        }
        wr::Event::ArchiveChanged => {
            if app.selected_section == Section::Chats {
                let selected = app.get_selected_chat();
                app.invalidate_chat_list();
                app.update_filtered_chats(selected);
            } else {
                // Communities shares the selection state with Chats, not its rows.
                app.invalidate_chat_list();
            }
            true
        }
        wr::Event::Chat {
            jid,
            last_message_time,
        } => {
            // History sync reports chats that may carry no messages. Keep
            // them so the chat list reflects the full account, not only
            // conversations that shipped a message in the sync batch.
            let chat_jid = jid.clone();
            let changed = app.add_or_update_chat(
                Chat {
                    jid,
                    last_message_time: (last_message_time > 0).then_some(last_message_time),
                },
                |chat| {
                    if last_message_time > 0 && Some(last_message_time) > chat.last_message_time {
                        chat.last_message_time = Some(last_message_time);
                    }
                },
            );
            let chat = app
                .chats
                .get(&chat_jid)
                .expect("chat event updates the in-memory chat store")
                .clone();
            app.chat_store_write.persist_chat(PersistChat { chat });
            if changed {
                app.invalidate_chat_list();
            }
            app.sort_chats();
            true
        }
        wr::Event::LogoutResult(status) => app.handle_logout_result(status),
        wr::Event::MarkChatAsRead {
            chat,
            message_id,
            read,
            timestamp,
            from_me,
            participant,
        } => {
            app.apply_remote_chat_read(chat, message_id, read, timestamp, from_me, participant);
            true
        }
        wr::Event::SyncProgress(percent) => {
            app.history_sync_percent = Some(percent);
            true
        }
        wr::Event::Receipt {
            kind,
            chat,
            message_ids,
        } => {
            log::debug!(
                "Received receipt: {:?} for chat: {:?} with messages: {:?}",
                kind,
                chat,
                message_ids
            );
            app.apply_receipt(kind, chat, message_ids);
            true
        }
        wr::Event::Reaction {
            target_message_id,
            participant,
            text,
            ..
        } => {
            app.apply_reaction(&target_message_id, participant, text);
            true
        }
        wr::Event::ChatTyping {
            chat,
            sender,
            composing,
        } => app.handle_chat_typing(chat, sender, composing),
        wr::Event::ContactAliasesUpdated => {
            app.refresh_contact_aliases();
            true
        }
        wr::Event::ConnectionOffline | wr::Event::SessionInvalidated => {
            let invalidated = matches!(event, wr::Event::SessionInvalidated);
            let state = if invalidated
                || app.connection_feedback == Some(ConnectionFeedback::RelinkRequired)
            {
                ConnectionFeedback::RelinkRequired
            } else {
                ConnectionFeedback::Offline
            };
            let changed = app.connection_feedback != Some(state);
            app.connection_feedback = Some(state);
            app.set_read_receipt_readiness(crate::app::read_receipts::Readiness::Disconnected);
            changed
        }
        wr::Event::Connected => {
            // A late signal cannot supersede server-confirmed invalidation. A new
            // application startup is required to pair the replacement session.
            if app.connection_feedback == Some(ConnectionFeedback::RelinkRequired) {
                return false;
            }
            app.connection_feedback = Some(ConnectionFeedback::Connected);
            app.set_read_receipt_readiness(crate::app::read_receipts::Readiness::Connected);
            // Own names are available from the authenticated store even before
            // group metadata is queryable; a partial refresh must not hide
            // cached names for other contacts or groups.
            app.refresh_self_contacts();
            app.refresh_contact_aliases();
            // Connected is emitted again after reconnects. The first group
            // probe may race metadata hydration, so AppStateSyncComplete
            // below remains the authoritative full follow-up refresh.
            app.load_communities();
            app.mark_presence_ready();
            true
        }
        wr::Event::MessageAction {
            action_id,
            target_message_id,
            chat,
            sender,
            kind,
            occurred_at,
            arrival_order,
        } => {
            app.apply_message_action(MessageAction {
                action_id,
                target_message_id,
                chat,
                sender,
                kind: match kind {
                    wr::MessageActionKind::Edit { replacement } => {
                        MessageActionKind::Edit { replacement }
                    }
                    wr::MessageActionKind::Delete => MessageActionKind::Delete,
                },
                occurred_at,
                arrival_order,
            });
            true
        }
    }
}

#[cfg(test)]
mod tests;
