use crate::app::actions::{
    AppAction, ConversationMode, FocusPane, Section, StatusCompositionState, VimComposerMode,
};
use crate::app::{App, ChatFilter};

impl App<'_> {
    pub(crate) fn dispatch_navigation_conversation_action(
        &mut self,
        action: AppAction,
    ) -> Result<(), AppAction> {
        match action {
            AppAction::FocusNext | AppAction::FocusPrevious => {}
            AppAction::SelectNext => self.select_next(),
            AppAction::SelectPrevious => self.select_previous(),
            AppAction::JumpTop => self.jump_top(),
            AppAction::JumpBottom => self.jump_bottom(),
            AppAction::HalfPageDown => self.half_page_down(),
            AppAction::HalfPageUp => self.half_page_up(),
            AppAction::StartVimComposer => {
                if self.focus_pane == FocusPane::Conversation
                    && matches!(self.selected_section, Section::Chats | Section::Communities)
                    && self.conversation_mode == ConversationMode::MessageNavigation
                    && self.open_chat().is_some()
                    && !self.composer_blocked()
                {
                    self.composer.clear_vim_word_prefix();
                    self.conversation_mode = ConversationMode::ComposerEditing;
                    self.vim_composer_mode = Some(VimComposerMode::Normal);
                }
            }
            AppAction::InsertMode => {
                if self.focus_pane == FocusPane::Conversation && !self.composer_blocked() {
                    self.conversation_mode = ConversationMode::ComposerEditing;
                }
            }
            AppAction::CopyMessage => self.copy_selected_text(),
            AppAction::ReplyMessage => {
                if self.selected_section == Section::Status {
                    self.reply_to_status();
                } else {
                    self.reply_to_selected();
                }
            }
            AppAction::ReplyPrivately => self.reply_privately(),
            AppAction::ShareMessage => self.open_share_picker(),
            AppAction::ReactMessage => {
                if self.selected_section == Section::Status {
                    self.heart_selected_status();
                } else {
                    self.open_reaction_picker();
                }
            }
            AppAction::DeleteMessage => {
                if self.selected_section == Section::Status {
                    if self.status_composition == StatusCompositionState::Navigating {
                        self.delete_selected_own_status();
                    }
                } else {
                    self.delete_selected_message();
                }
            }
            AppAction::EditMessage => self.start_message_edit(),
            AppAction::OpenChat => {
                if self.selected_section == Section::Status {
                    if self.focus_pane == FocusPane::ChatList
                        && self.selected_status_contact_is_own()
                    {
                        self.start_status_composition();
                        if self.status_composition == StatusCompositionState::Authoring {
                            self.open_status_contact = None;
                            self.status_composition = StatusCompositionState::Navigating;
                            self.focus_pane = FocusPane::Conversation;
                            self.message_list_state.select(Some(0));
                        }
                    } else {
                        let opened = self.selected_status_contact().is_some();
                        if opened {
                            self.open_selected_status();
                            self.focus_pane = FocusPane::Conversation;
                            if self.status_message_count() > 0 {
                                self.message_list_state.select(Some(0));
                            }
                        }
                    }
                } else if self.selected_section == Section::Communities
                    && self.community_detail.is_none()
                {
                    match self
                        .community_navigation_rows()
                        .into_iter()
                        .filter(|row| !matches!(row, crate::app::CommunityNavigationRow::Separator))
                        .nth(self.chat_list_state.selected().unwrap_or_default())
                    {
                        Some(crate::app::CommunityNavigationRow::Root(jid))
                        | Some(crate::app::CommunityNavigationRow::ViewAll(jid)) => {
                            self.open_community_detail(jid);
                        }
                        Some(crate::app::CommunityNavigationRow::Group(jid))
                        | Some(crate::app::CommunityNavigationRow::Announcement(jid)) => {
                            self.open_chat_by_jid(jid);
                            self.focus_pane = FocusPane::Conversation;
                        }
                        Some(crate::app::CommunityNavigationRow::Separator) => {}
                        None => {}
                    }
                } else if let Some(root) = self.selected_community_contact() {
                    let unread = self
                        .communities
                        .iter()
                        .find(|node| node.jid == root)
                        .map(|node| {
                            node.linked_groups
                                .iter()
                                .filter(|jid| {
                                    if self.is_archived_chat(jid)
                                        != (self.chat_filter == ChatFilter::Archived)
                                    {
                                        return false;
                                    }
                                    if self.chat_filter == ChatFilter::Unread {
                                        self.pending_chat_activity(jid).0 > 0
                                    } else {
                                        self.pending_new_messages(jid) > 0
                                    }
                                })
                                .cloned()
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default();
                    if unread.len() == 1 {
                        self.open_chat_by_jid(unread[0].clone());
                        self.focus_pane = FocusPane::Conversation;
                        if self.message_count() > 0 {
                            self.message_list_state.select(Some(0));
                        }
                    } else {
                        self.open_community_detail(root);
                    }
                } else {
                    let selected = self.get_selected_chat();
                    if let Some(jid) = selected.as_ref() {
                        if !self.chats.contains_key(jid) {
                            self.open_chat_by_jid(jid.clone());
                        } else {
                            self.open_selected_chat();
                        }
                    }
                    if selected.is_some() {
                        self.focus_pane = FocusPane::Conversation;
                        if self.message_count() > 0 {
                            self.message_list_state.select(Some(0));
                        }
                    }
                }
            }
            AppAction::StartStatusComposition => self.start_status_composition(),
            AppAction::CancelStatusComposition => self.cancel_status_composition(),
            AppAction::OpenMessage => self.open_selected_url(),
            AppAction::GoToReference => {
                if !self.follow_selected_reference() {
                    self.unavailable("Reference is not available");
                }
            }
            AppAction::Composer(action) => self.dispatch_composer_action(action),
            action @ (AppAction::Quit
            | AppAction::Logout
            | AppAction::ToggleSectionRail
            | AppAction::ToggleChatList
            | AppAction::FocusPane(_)
            | AppAction::OpenContextualActions
            | AppAction::OpenContactInfo
            | AppAction::ToggleShortcutPopup
            | AppAction::ToggleComposerDirection
            | AppAction::ToggleNotifications
            | AppAction::ToggleWhatsAppMessageLayout
            | AppAction::PlannedLeaderAction(_)
            | AppAction::ViewMessage
            | AppAction::DownloadMessage
            | AppAction::ViewerNext
            | AppAction::ViewerPrevious
            | AppAction::ViewerZoomIn
            | AppAction::ViewerZoomOut
            | AppAction::ViewerOpenExternal
            | AppAction::ViewerSaveAs
            | AppAction::ViewerSaveNext
            | AppAction::ViewerSavePrevious
            | AppAction::ViewerSaveParent
            | AppAction::ViewerSaveDescend
            | AppAction::ViewerSaveEditName
            | AppAction::ViewerSaveSearch
            | AppAction::ViewerSaveEndSearch
            | AppAction::ViewerSaveBrowse
            | AppAction::ViewerSaveSearchCharacter(_)
            | AppAction::ViewerSaveSearchBackspace
            | AppAction::ViewerSaveCharacter(_)
            | AppAction::ViewerSaveBackspace
            | AppAction::ViewerSaveConfirm
            | AppAction::ViewerSaveCancel
            | AppAction::CloseAttachmentViewer
            | AppAction::CloseStatusPane
            | AppAction::OpenMessageMenu
            | AppAction::MenuNext
            | AppAction::MenuPrevious
            | AppAction::ConfirmMessageMenu
            | AppAction::CancelMessageMenu
            | AppAction::ReactionPrev
            | AppAction::ReactionNext
            | AppAction::ConfirmReaction
            | AppAction::CancelReaction
            | AppAction::SharePickerPrevious
            | AppAction::SharePickerNext
            | AppAction::ToggleShareRecipient
            | AppAction::ConfirmShare
            | AppAction::CancelShare
            | AppAction::ShareSearchBackspace
            | AppAction::ShareSearchCharacter(_)
            | AppAction::UrlPickerPrevious
            | AppAction::UrlPickerNext
            | AppAction::ConfirmUrlPicker
            | AppAction::CancelUrlPicker
            | AppAction::AttachFile
            | AppAction::FilePickerPrevious
            | AppAction::FilePickerNext
            | AppAction::FilePickerParent
            | AppAction::FilePickerDescend
            | AppAction::FilePickerToggle
            | AppAction::FilePickerConfirm
            | AppAction::FilePickerEnterSearch
            | AppAction::FilePickerEndSearch
            | AppAction::FilePickerBackspace
            | AppAction::FilePickerCharacter(_)
            | AppAction::CancelFilePicker) => return Err(action),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::test_support::TestApp;

    #[test]
    fn insert_mode_is_handled_by_navigation_conversation_dispatch() {
        let mut app = TestApp::new();
        app.focus_pane = FocusPane::Conversation;

        app.dispatch_action(AppAction::InsertMode);

        assert_eq!(app.conversation_mode, ConversationMode::ComposerEditing);
    }

    #[test]
    fn contact_info_is_returned_to_its_dispatcher() {
        let mut app = TestApp::new();

        assert_eq!(
            app.dispatch_navigation_conversation_action(AppAction::OpenContactInfo),
            Err(AppAction::OpenContactInfo)
        );
    }

    #[test]
    fn lifecycle_actions_are_returned_to_their_dispatcher() {
        let mut app = TestApp::new();

        assert_eq!(
            app.dispatch_navigation_conversation_action(AppAction::Logout),
            Err(AppAction::Logout)
        );
    }
}
