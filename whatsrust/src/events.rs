use std::ffi::CStr;

use crate::abi::{
    C_SetEventHandler, CChatEvent, CChatTypingEvent, CEvent, CLogoutResultEvent,
    CMarkChatAsReadEvent, CMessageActionEvent, CReactionEvent, CReceipt, EventType, LogoutStatus,
    ReceiptKind,
};
use crate::callbacks::CallbackTranslator;
use crate::{Event, JID, MessageActionKind};

impl CallbackTranslator<*const CEvent> for Event {
    unsafe fn to_rust(ptr: *const CEvent) -> Self {
        let event = unsafe { &(*ptr) };
        match EventType::from_repr(event.event_type).unwrap() {
            EventType::SyncProgress => {
                let percent = unsafe { *(event.data as *const u8) };
                Event::SyncProgress(percent)
            }
            EventType::AppStateSyncComplete => Event::AppStateSyncComplete,
            EventType::ArchiveChanged => Event::ArchiveChanged,
            EventType::Receipt => {
                let receipt = unsafe { &(*(event.data as *const CReceipt)) };
                let chat: JID = (&receipt.chat).into();
                let message_ids = if receipt.count == 0 {
                    &[]
                } else {
                    unsafe {
                        std::slice::from_raw_parts(receipt.message_ids, receipt.count as usize)
                    }
                }
                .iter()
                .map(|&id| {
                    unsafe { CStr::from_ptr(id) }
                        .to_string_lossy()
                        .into_owned()
                        .into()
                })
                .collect();

                Event::Receipt {
                    kind: ReceiptKind::from_repr(receipt.kind).unwrap_or(ReceiptKind::Read),
                    chat,
                    message_ids,
                }
            }
            EventType::Reaction => unsafe {
                reaction_event_from_ffi(&*(event.data as *const CReactionEvent))
            },
            EventType::Connected => Event::Connected,
            EventType::ConnectionOffline => Event::ConnectionOffline,
            EventType::SessionInvalidated => Event::SessionInvalidated,
            EventType::ConnectionConfirmed => Event::ConnectionConfirmed,
            EventType::ContactAliasesUpdated => Event::ContactAliasesUpdated,
            EventType::ChatTyping => {
                let typing = unsafe { &*(event.data as *const CChatTypingEvent) };
                Event::ChatTyping {
                    chat: (&typing.chat).into(),
                    sender: (&typing.sender).into(),
                    composing: typing.composing,
                }
            }
            EventType::MessageAction => unsafe {
                message_action_event_from_ffi(&*(event.data as *const CMessageActionEvent))
            },
            EventType::Chat => unsafe { chat_event_from_ffi(&*(event.data as *const CChatEvent)) },
            EventType::LogoutResult => unsafe {
                let result = &(*(event.data as *const CLogoutResultEvent));
                Event::LogoutResult(
                    LogoutStatus::from_repr(result.status).unwrap_or(LogoutStatus::Failed),
                )
            },
            EventType::MarkChatAsRead => unsafe {
                let event = &*(event.data as *const CMarkChatAsReadEvent);
                Event::MarkChatAsRead {
                    chat: (&event.chat).into(),
                    message_id: CStr::from_ptr(event.message_id)
                        .to_string_lossy()
                        .into_owned()
                        .into(),
                    read: event.read,
                    timestamp: event.timestamp,
                    from_me: event.from_me,
                    participant: (!event.participant.is_null())
                        .then(|| (&event.participant).into()),
                }
            },
        }
    }
}

unsafe fn chat_event_from_ffi(event: &CChatEvent) -> Event {
    Event::Chat {
        jid: (&event.chat).into(),
        last_message_time: event.last_message_time,
    }
}

pub(crate) unsafe fn reaction_event_from_ffi(event: &CReactionEvent) -> Event {
    Event::Reaction {
        chat: (&event.chat).into(),
        target_message_id: unsafe { CStr::from_ptr(event.target_message_id) }
            .to_string_lossy()
            .into_owned()
            .into(),
        participant: (&event.participant).into(),
        text: unsafe { CStr::from_ptr(event.text) }
            .to_string_lossy()
            .into_owned()
            .into(),
        is_from_me: event.is_from_me,
    }
}

pub(crate) unsafe fn message_action_event_from_ffi(event: &CMessageActionEvent) -> Event {
    let kind = match event.kind {
        0 => MessageActionKind::Edit {
            replacement: unsafe { CStr::from_ptr(event.replacement) }
                .to_string_lossy()
                .into_owned()
                .into(),
        },
        1 => MessageActionKind::Delete,
        _ => unreachable!("Go only dispatches supported message action kinds"),
    };
    Event::MessageAction {
        action_id: unsafe { CStr::from_ptr(event.action_id) }
            .to_string_lossy()
            .into_owned()
            .into(),
        target_message_id: unsafe { CStr::from_ptr(event.target_message_id) }
            .to_string_lossy()
            .into_owned()
            .into(),
        chat: (&event.chat).into(),
        sender: (&event.sender).into(),
        kind,
        occurred_at: event.occurred_at,
        arrival_order: event.arrival_order,
    }
}

setup_handler!(
    set_event_handler,
    C_SetEventHandler,
    event: *const CEvent => Event
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_typing_copies_chat_and_sender_from_callback_payload() {
        let chat = std::ffi::CString::new("123@g.us").unwrap();
        let sender = std::ffi::CString::new("456@lid").unwrap();
        let payload = CChatTypingEvent {
            chat: chat.as_ptr(),
            sender: sender.as_ptr(),
            composing: true,
        };
        let raw = CEvent {
            event_type: EventType::ChatTyping as u8,
            data: (&raw const payload).cast(),
        };
        let event = unsafe { Event::to_rust(&raw) };
        drop((chat, sender));
        assert!(matches!(
            event,
            Event::ChatTyping { chat, sender, composing: true }
                if chat.0.as_ref() == "123@g.us" && sender.0.as_ref() == "456@lid"
        ));
    }

    #[test]
    fn payloadless_connection_events_translate_from_stable_wire_ids() {
        for kind in [5, 13, 14, 15] {
            let raw = CEvent {
                event_type: kind,
                data: std::ptr::null(),
            };
            let event = unsafe { Event::to_rust(&raw) };
            assert!(matches!(
                (kind, event),
                (5, Event::Connected)
                    | (13, Event::ConnectionOffline)
                    | (14, Event::SessionInvalidated)
                    | (15, Event::ConnectionConfirmed)
            ));
        }
    }

    #[test]
    fn payloadless_archive_refresh_translates_from_ffi() {
        let raw = CEvent {
            event_type: EventType::ArchiveChanged as u8,
            data: std::ptr::null(),
        };

        let event = unsafe { Event::to_rust(&raw as *const CEvent) };

        assert!(matches!(event, Event::ArchiveChanged));
    }
}
