use crate::input_key::KeyCode;

use crate::app::App;
use crate::app::actions::{
    AppAction, ComposerAction, ConversationMode, FocusPane, Section, VimComposerMode,
};
use crate::app::composer_input_mapping::composer_action_for_editing_key;
use crate::app::composer_input_paste::apply_clipboard_paste;
use crate::app::preferences::ComposerAfterSend;
use crate::app::runtime_diagnostics::Phase;
use crate::input_key::Key;
use whatsrust as wr;

fn vim_plain_character(key: &Key) -> Option<char> {
    let KeyCode::Char(character) = key.code else {
        return None;
    };
    if *key == Key::k(KeyCode::Char(character))
        || (character.is_ascii_uppercase() && *key == Key::c(character))
    {
        Some(character)
    } else {
        None
    }
}

impl App<'_> {
    pub(crate) fn set_composer_viewport_width(&mut self, width: u16) {
        self.composer_viewport_width = width.max(1);
    }

    fn composer_owns_input(&self) -> bool {
        self.focus_pane == FocusPane::Conversation
            && matches!(self.selected_section, Section::Chats | Section::Communities)
            && matches!(
                self.conversation_mode,
                ConversationMode::ComposerEditing | ConversationMode::EditingMessage
            )
    }

    pub(crate) fn accepts_terminal_paste(&self) -> bool {
        self.composer_owns_input()
            && !self.pending_logout
            && !self.logout_in_progress
            && !self.should_quit
            && !self.composer_blocked()
            && !(self.conversation_mode == ConversationMode::ComposerEditing
                && self.vim_composer_mode == Some(VimComposerMode::Normal))
    }

    pub(crate) fn handle_terminal_paste(&mut self, text: &str) {
        if self.accepts_terminal_paste() {
            self.composer.insert_text(text);
        }
    }

    /// Handles the composer-owned part of terminal input.
    ///
    /// Returns `true` when the composer owns the current input context.
    pub(crate) fn handle_composer_input(&mut self, key: Key) -> bool {
        if !self.composer_owns_input() {
            return false;
        }

        if self.conversation_mode == ConversationMode::ComposerEditing
            && self.vim_composer_mode == Some(VimComposerMode::Normal)
        {
            if key == Key::k(KeyCode::Esc) {
                self.composer.clear_vim_word_prefix();
                self.composer.cancel_mention_picker();
                self.vim_composer_mode = None;
                self.conversation_mode = ConversationMode::MessageNavigation;
            } else if self.composer.vim_yank_pending() {
                if let Some(character) = vim_plain_character(&key) {
                    if let Some(text) = self.composer.vim_yank_key(character) {
                        self.copy_vim_composer_text(text);
                    }
                } else {
                    self.composer.clear_vim_word_prefix();
                }
            } else if self.composer.vim_word_prefix_pending() {
                if let Some(character) = vim_plain_character(&key) {
                    self.composer.vim_word_key(character);
                } else {
                    self.composer.clear_vim_word_prefix();
                }
            } else if key == Key::c('a') && !self.composer_blocked() {
                self.composer.vim_append();
                self.vim_composer_mode = Some(VimComposerMode::Insert);
            } else if key == Key::c('i') && !self.composer_blocked() {
                self.vim_composer_mode = Some(VimComposerMode::Insert);
            } else if let Some(direction) = match &key {
                key if *key == Key::c('h') => Some(KeyCode::Left),
                key if *key == Key::c('j') => Some(KeyCode::Down),
                key if *key == Key::c('k') => Some(KeyCode::Up),
                key if *key == Key::c('l') => Some(KeyCode::Right),
                _ => None,
            } {
                self.dispatch_composer_action(ComposerAction::Edit(Key::k(direction)));
            } else if let Some(character) = vim_plain_character(&key) {
                if !self.composer_blocked() {
                    if character == 'y' {
                        self.composer.vim_yank_key(character);
                    } else if character == 'p' {
                        self.paste_vim_composer_text();
                    } else {
                        self.composer.vim_word_key(character);
                    }
                }
            }
            return true;
        }
        if self.conversation_mode == ConversationMode::ComposerEditing
            && self.vim_composer_mode == Some(VimComposerMode::Insert)
            && key == Key::k(KeyCode::Esc)
            && !self.composer.mention_picker_active()
        {
            self.vim_composer_mode = Some(VimComposerMode::Normal);
            return true;
        }

        if key == Key::k(KeyCode::Esc) && !self.composer.mention_picker_active() {
            if self.conversation_mode == ConversationMode::EditingMessage {
                self.cancel_message_edit();
            } else {
                self.composer.apply(ComposerAction::CancelReply);
                self.composer.pending.clear();
                self.conversation_mode = ConversationMode::MessageNavigation;
                self.vim_composer_mode = None;
            }
        } else if key == Key::ctrl('o') {
            self.dispatch_action(AppAction::AttachFile);
        } else if self.composer.mention_picker_active() {
            match key.code {
                KeyCode::Esc => self.composer.cancel_mention_picker(),
                KeyCode::Enter => self.composer.confirm_mention(),
                KeyCode::Up => self.composer.move_mention_selection(-1),
                KeyCode::Down => self.composer.move_mention_selection(1),
                _ => self.dispatch_composer_action(composer_action_for_editing_key(&key)),
            }
        } else if !self.composer_blocked() {
            self.dispatch_composer_action(composer_action_for_editing_key(&key));
        }

        true
    }

    fn copy_vim_composer_text(&mut self, text: String) {
        self.action_notice = Some(if self.clipboard_writer.write_text(&text).is_ok() {
            crate::app::actions::ActionNotice::CopiedText(text)
        } else {
            crate::app::actions::ActionNotice::Unavailable("Could not copy composer text".into())
        });
    }

    fn paste_vim_composer_text(&mut self) {
        match self.clipboard_reader.read_text() {
            Ok(Some(text)) => self.composer.insert_text(&text),
            Ok(None) => self.unavailable("Clipboard has no text"),
            Err(error) => self.unavailable(&format!("Could not paste clipboard text: {error:?}")),
        }
    }

    pub(crate) fn dispatch_composer_action(&mut self, action: ComposerAction) {
        if self.composer_blocked() {
            return;
        }
        if self.conversation_mode == ConversationMode::EditingMessage
            && matches!(action, ComposerAction::Submit)
        {
            return self.submit_message_edit();
        }
        let composer_direction = self.composer_direction;
        match action {
            ComposerAction::StartEdit => {
                // InsertMode is now the canonical way; StartEdit is unused.
            }
            ComposerAction::Paste => {
                let paste = self.clipboard_reader.read_paste();
                if let Err(error) =
                    apply_clipboard_paste(&mut self.composer, &self.media_path, paste)
                {
                    self.unavailable(&format!("Could not paste clipboard content: {error:?}"));
                }
            }
            action => match self.composer.apply_with_direction(
                action,
                composer_direction,
                self.composer_viewport_width,
            ) {
                crate::app::composer::ComposerOutcome::Idle => {}
                crate::app::composer::ComposerOutcome::Submit {
                    messages,
                    quote,
                    mentions,
                    mention_ranges,
                    display_text,
                    display_mention_ranges,
                    draft,
                } => {
                    if let Some(chat) = self.open_chat() {
                        let count = messages.len();
                        self.runtime_diagnostics.record_send_sequence(count);
                        let accepted = if count == 1
                            && matches!(messages.first(), Some(wr::MessageContent::Text(_)))
                        {
                            let message = messages.into_iter().next().unwrap();
                            self.record_phase(Phase::ComposerSubmitSend, |app| {
                                app.stage_text_send_with_display(
                                    chat,
                                    message,
                                    quote,
                                    mentions,
                                    mention_ranges,
                                    display_text,
                                    display_mention_ranges,
                                )
                            })
                        } else {
                            self.record_phase(Phase::ComposerSubmitSend, |app| {
                                app.stage_outbound_batch(
                                    chat,
                                    messages,
                                    quote,
                                    mentions,
                                    mention_ranges,
                                )
                            })
                        };
                        if accepted {
                            self.apply_composer_after_send();
                        } else if let Some(draft) = draft {
                            self.composer.restore_text_draft(draft);
                        }
                    }
                }
            },
        }
    }

    fn apply_composer_after_send(&mut self) {
        if self.composer_after_send != ComposerAfterSend::Exit
            || self.conversation_mode != ConversationMode::ComposerEditing
        {
            return;
        }
        match self.vim_composer_mode {
            Some(VimComposerMode::Insert) => {
                self.vim_composer_mode = Some(VimComposerMode::Normal);
            }
            None => self.conversation_mode = ConversationMode::MessageNavigation,
            Some(VimComposerMode::Normal) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::test_support::{FixedClock, RecordingNotifier, TestApp};

    fn composer_with_settings(settings: Option<&str>, vim: bool) -> (TestApp, wr::JID) {
        let mut app = TestApp::with_settings_and_ports(
            settings,
            FixedClock::new(100),
            RecordingNotifier::default(),
        );
        let chat = wr::JID::from("group@g.us".to_owned());
        app.open_chat_by_jid(chat.clone());
        app.selected_section = Section::Chats;
        app.focus_pane = FocusPane::Conversation;
        app.conversation_mode = ConversationMode::ComposerEditing;
        app.vim_composer_mode = vim.then_some(VimComposerMode::Insert);
        (app, chat)
    }

    #[test]
    fn enter_applies_configured_mode_after_text_is_queued() {
        for (settings, exit) in [
            (None, false),
            (Some("mouse=disable\n"), false),
            (Some("composer_after_send=invalid\n"), false),
            (Some("composer_after_send=stay\n"), false),
            (Some("composer_after_send=exit\n"), true),
        ] {
            for vim in [false, true] {
                let (mut app, chat) = composer_with_settings(settings, vim);
                app.handle_terminal_paste("hello");

                assert!(app.handle_composer_input(Key::k(KeyCode::Enter)));

                let pending = app.pending_messages_for_chat(&chat);
                assert!(matches!(pending.as_slice(), [msg]
                    if matches!(&msg.message, wr::MessageContent::Text(text) if text.as_ref() == "hello")));
                assert!(app.composer.text().is_empty());
                let mode = if exit && !vim {
                    ConversationMode::MessageNavigation
                } else {
                    ConversationMode::ComposerEditing
                };
                assert_eq!(
                    app.conversation_mode, mode,
                    "settings={settings:?}, vim={vim}"
                );
                assert_eq!(
                    app.vim_composer_mode,
                    vim.then_some(if exit {
                        VimComposerMode::Normal
                    } else {
                        VimComposerMode::Insert
                    })
                );
            }
        }
    }

    #[test]
    fn exit_applies_to_captioned_attachment_after_it_is_queued() {
        let (mut app, chat) = composer_with_settings(Some("composer_after_send=exit\n"), false);
        app.composer
            .queue_attachment("photo.png".into(), wr::FileKind::Image);
        app.handle_terminal_paste("caption");

        assert!(app.handle_composer_input(Key::k(KeyCode::Enter)));

        let pending = app.pending_messages_for_chat(&chat);
        assert!(matches!(pending.as_slice(), [msg]
            if matches!(&msg.message, wr::MessageContent::File(file)
                if file.path.as_ref() == "photo.png" && file.caption.as_deref() == Some("caption"))));
        assert_eq!(app.conversation_mode, ConversationMode::MessageNavigation);
        assert!(app.composer.pending.is_empty());
        assert!(app.composer.text().is_empty());
    }

    #[test]
    fn exit_leaves_composer_open_on_empty_submit_or_queue_rejection() {
        let (mut app, chat) = composer_with_settings(Some("composer_after_send=exit\n"), true);

        assert!(app.handle_composer_input(Key::k(KeyCode::Enter)));
        assert!(app.pending_messages_for_chat(&chat).is_empty());
        assert_eq!(app.conversation_mode, ConversationMode::ComposerEditing);
        assert_eq!(app.vim_composer_mode, Some(VimComposerMode::Insert));
        assert!(app.composer.text().is_empty());

        app.optimistic_text_send_worker.shutdown();
        app.handle_terminal_paste("unsent");
        assert!(app.handle_composer_input(Key::k(KeyCode::Enter)));

        assert!(app.pending_messages_for_chat(&chat).is_empty());
        assert_eq!(app.conversation_mode, ConversationMode::ComposerEditing);
        assert_eq!(app.vim_composer_mode, Some(VimComposerMode::Insert));
        assert_eq!(app.composer.text(), "unsent");
        assert_eq!(
            app.action_notice,
            Some(crate::app::actions::ActionNotice::Unavailable(
                "Could not send message".into(),
            ))
        );
    }

    #[test]
    fn exit_does_not_apply_to_enter_in_the_mention_picker() {
        let (mut app, chat) = composer_with_settings(Some("composer_after_send=exit\n"), false);
        app.composer
            .set_group_participants(vec![wr::GroupParticipant {
                jid: "111@s.whatsapp.net".to_owned().into(),
                phone_number: "111@s.whatsapp.net".to_owned().into(),
                name: "Alice".into(),
            }]);
        app.handle_terminal_paste("hello @al");
        assert!(app.composer.mention_picker_active());

        assert!(app.handle_composer_input(Key::k(KeyCode::Enter)));

        assert!(!app.composer.mention_picker_active());
        assert_eq!(app.composer.text(), "hello @Alice ");
        assert!(app.pending_messages_for_chat(&chat).is_empty());
        assert_eq!(app.conversation_mode, ConversationMode::ComposerEditing);
    }

    #[test]
    fn non_composer_context_is_left_for_the_central_router() {
        let mut app = TestApp::new();
        assert!(!app.handle_composer_input(Key::c('x')));

        assert_eq!(app.conversation_mode, ConversationMode::MessageNavigation);
        assert!(app.composer.text().is_empty());
    }

    #[test]
    fn composer_context_consumes_blocked_input_without_mutation() {
        let mut app = TestApp::new();
        app.focus_pane = FocusPane::Conversation;
        app.selected_section = Section::Chats;
        app.conversation_mode = ConversationMode::ComposerEditing;
        app.composer.set_blocked(true);

        assert!(app.handle_composer_input(Key::c('x')));
        assert!(app.composer.text().is_empty());
    }

    #[test]
    fn communities_conversation_accepts_composer_input_without_auto_activation() {
        let mut app = TestApp::new();
        app.open_chat_by_jid(wr::JID::from("group@g.us".to_owned()));
        app.selected_section = Section::Communities;
        app.focus_pane = FocusPane::Conversation;
        assert_eq!(app.conversation_mode, ConversationMode::MessageNavigation);

        app.conversation_mode = ConversationMode::ComposerEditing;
        assert!(app.handle_composer_input(Key::c('x')));
        assert_eq!(app.composer.text(), "x");
    }
}
