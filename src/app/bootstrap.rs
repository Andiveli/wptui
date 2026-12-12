use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex, mpsc};

use arboard::Clipboard;
use directories::ProjectDirs;
use ratatui::widgets::ListState;
use ratatui_image::picker::{Picker, ProtocolType};

use super::*;
use crate::app::preferences;

pub(crate) fn default_app() -> App<'static> {
    let picker = picker_from_terminal();
    let default_protocol_type = picker.protocol_type();
    let project_dirs = ProjectDirs::from("com", "nullptr", "wptui").unwrap();
    with_dirs_and_picker_and_ports(
        project_dirs.data_dir(),
        project_dirs.config_dir(),
        project_dirs.cache_dir(),
        picker,
        default_protocol_type,
        Box::new(SystemClock),
        |path| Box::new(NotifyRustNotifier::new(path.to_path_buf())),
    )
}

pub(crate) fn with_data_dir(data_dir: &Path, cache_dir: &Path) -> App<'static> {
    let picker = picker_from_terminal();
    let default_protocol_type = picker.protocol_type();
    with_data_dir_and_picker_and_ports(
        data_dir,
        cache_dir,
        picker,
        default_protocol_type,
        Box::new(SystemClock),
        Box::new(NotifyRustNotifier::new(preferences::settings_path(
            data_dir,
        ))),
    )
}

pub(crate) fn with_data_dir_and_ports(
    data_dir: &Path,
    cache_dir: &Path,
    clock: Box<dyn Clock>,
    notifier: Box<dyn Notifier>,
) -> App<'static> {
    let picker = picker_from_terminal();
    let default_protocol_type = picker.protocol_type();
    with_data_dir_and_picker_and_ports(
        data_dir,
        cache_dir,
        picker,
        default_protocol_type,
        clock,
        notifier,
    )
}

fn picker_from_terminal() -> Picker {
    Picker::from_query_stdio().unwrap_or_else(|err| {
        // Fallback for non-interactive environments (e.g. CI, piped stdio).
        log::warn!(
            "Failed to query terminal image capabilities; falling back to halfblocks: {err}"
        );
        Picker::halfblocks()
    })
}

pub(crate) fn with_data_dir_and_picker_and_ports(
    data_dir: &Path,
    cache_dir: &Path,
    picker: Picker,
    default_protocol_type: ProtocolType,
    clock: Box<dyn Clock>,
    notifier: Box<dyn Notifier>,
) -> App<'static> {
    with_dirs_and_picker_and_ports(
        data_dir,
        data_dir,
        cache_dir,
        picker,
        default_protocol_type,
        clock,
        move |_| notifier,
    )
}

fn with_dirs_and_picker_and_ports(
    data_dir: &Path,
    config_dir: &Path,
    cache_dir: &Path,
    picker: Picker,
    default_protocol_type: ProtocolType,
    clock: Box<dyn Clock>,
    notifier_from_settings: impl FnOnce(&Path) -> Box<dyn Notifier>,
) -> App<'static> {
    fs::create_dir_all(data_dir).unwrap();
    let (tx, rx) = mpsc::channel::<AppInput>();
    let (clipboard_reader, clipboard_writer) = open_clipboard_pair();
    let preferences_path = match preferences::resolve_settings_path(config_dir, data_dir) {
        Ok(path) => path,
        Err(error) => {
            log::warn!("Could not migrate settings to config directory: {error}");
            preferences::settings_path(data_dir)
        }
    };
    let notifier = notifier_from_settings(&preferences_path);
    let startup_unix_seconds = clock.unix_seconds();
    let composer_direction = preferences::load_composer_direction(&preferences_path);
    let composer_after_send = preferences::load_composer_after_send(&preferences_path);
    let theme = preferences::load_theme(&preferences_path);
    let mouse_capture_enabled = preferences::load_mouse_capture_enabled(&preferences_path);
    let notifications_enabled = preferences::load_notifications_enabled(&preferences_path);

    let db_path = data_dir.join("whatsapp.db");
    let db_handler = DatabaseHandler::new(&db_path);
    let chat_store_write = Box::new(db_handler.chat_store_writer());
    let avatar_query: SharedAvatarQueryPort = Arc::new(crate::avatar_query::WhatsRustAvatarQuery);
    let group_info_query = Arc::new(crate::group_info_query::WhatsRustGroupInfoQuery);
    let group_participants_query =
        Arc::new(crate::group_participants_query::WhatsRustGroupParticipantsQuery);
    let app = App {
        db_handler,
        chat_store_hydration: Box::new(crate::db::SqliteChatStoreHydration::new(&db_path)),
        chat_store_write,
        contact_write: Box::new(crate::db::SqliteContactWriter::new(&db_path)),
        contact_source: Box::new(crate::contact_source::WhatsRustContactSource),
        community_query: Box::new(crate::community_query::WhatsRustCommunityQuery),
        chat_settings_query: Box::new(crate::chat_settings::WhatsRustChatSettingsQuery),
        dm_resolver: Box::new(crate::dm_resolution::WhatsRustDmResolver),
        group_info_query: Box::new(Arc::clone(&group_info_query)),
        group_participants_query: Box::new(Arc::clone(&group_participants_query)),
        message_push_name: Box::new(crate::message_push_name::WhatsRustMessagePushName),
        message_reaction_write: Box::new(crate::db::SqliteMessageReactionWriter::new(&db_path)),
        chat_read_cursor: Box::new(crate::db::SqliteChatReadCursor::new(&db_path)),
        status_cursor: Box::new(crate::db::SqliteStatusCursor::new(&db_path)),
        status_retention: Box::new(crate::db::SqliteStatusRetention::new(&db_path)),
        lifecycle_control: Arc::new(crate::lifecycle_control::WhatsRustLifecycleControl),
        media_path: data_dir.join("media"),
        whatsmeow_db: data_dir.join("whatsmeow.db"),
        clock,
        startup_unix_seconds,
        notifier,
        messages: HashMap::new(),
        native_link_previews: HashMap::new(),
        native_link_thumbnails: Default::default(),
        message_actions: HashMap::new(),
        local_action_sequence: 0,
        message_action_diagnostics: MessageActionDiagnostics::new(false),
        reactions: HashMap::new(),
        chats: HashMap::new(),
        group_permissions: HashMap::new(),
        contacts: HashMap::new(),
        profile_names: HashMap::new(),
        fresh_contact_jids: None,
        verified_phones: HashMap::new(),
        clipboard_reader,
        clipboard_writer,
        chat_messages: HashMap::new(),
        sorted_chats: Vec::new(),
        chat_list_state: ListState::default(),
        open_chat: None,
        open_status_contact: None,
        communities: Vec::new(),
        community_detail: None,
        communities_unavailable: false,
        communities_loaded: false,
        status_contacts: Vec::new(),
        status_selection: ListState::default(),
        status_last_seen: HashMap::new(),
        status_composition: StatusCompositionState::default(),
        message_list_state: MessageListState::default(),
        conversation_search: None,
        mouse_hit_map: Default::default(),
        timeline: unread_messages::Timeline::default(),
        metadata: HashMap::new(),
        history_sync_percent: None,
        selected_presence: SelectedPresence::default(),
        chat_typing: Default::default(),
        presence_subscription: Box::new(
            crate::presence_subscription::WhatsRustPresenceSubscription,
        ),
        raw_presence_diagnostics: Box::new(
            crate::presence_diagnostics::WhatsRustRawPresenceDiagnostics,
        ),
        presence_diagnostics: PresenceDiagnostics::default(),
        image_cache: HashMap::new(),
        stack_previews: Default::default(),
        image_cache_order: VecDeque::new(),
        sticker_playback: HashMap::new(),
        deferred_sticker_previews: HashSet::new(),
        animation_slots: sticker_animation::AnimationSlots::new(),
        media_preview_read: Arc::new(crate::media::preview::FilesystemMediaPreview::new(
            data_dir.join("media"),
        )),
        pending_sticker_previews: VecDeque::new(),
        visible_stickers: HashSet::new(),
        audio_durations: HashMap::new(),
        message_height_cache: MessageHeightCache::default(),
        message_sequence_cache: HashMap::new(),
        message_sequence_revisions: HashMap::new(),
        default_protocol_type,
        composer: Composer::default(),
        composer_previews: Default::default(),
        composer_direction,
        composer_after_send,
        theme,
        theme_choice: preferences::load_theme_choice(&preferences_path),
        theme_selector: None,
        mouse_capture_enabled,
        notifications_enabled,
        composer_viewport_width: 80,
        preferences_path,
        picker: Arc::new(Mutex::new(picker)),
        contact_avatars: ContactAvatars::with_avatar_query(
            cache_dir.join("contact-avatars"),
            avatar_query,
        ),
        contact_info: None,
        contact_info_generation: 0,
        contact_info_query: Arc::new(contact_info::WhatsRustContactInfoQuery::new(
            group_info_query,
            group_participants_query,
        )),
        focus_pane: FocusPane::ChatList,
        pane_visibility: PaneVisibility::default(),
        selected_section: Section::default(),
        conversation_mode: ConversationMode::MessageNavigation,
        vim_composer_mode: None,
        edit_message: None,
        message_editor: Box::new(crate::message_mutation::WhatsAppMessageEditor),
        message_reactor: Box::new(crate::message_mutation::WhatsAppMessageReactor),
        message_forwarder: Box::new(crate::message_mutation::WhatsAppMessageForwarder),
        message_revoker: Box::new(crate::message_mutation::WhatsAppMessageRevoker),
        action_notice: None,
        update_notice: None,
        news: super::news::NewsState::with_star_path(
            cache_dir.join("news-history.json"),
            data_dir.join("news-repository-star"),
        ),
        news_update: super::news_update::NewsUpdateState::default(),
        message_menu: None,
        contextual_menu: None,
        leader_menu: None,
        shortcut_popup: false,
        reaction_picker: None,
        share_picker: None,
        url_picker: None,
        file_picker: None,
        url_opener: Box::new(SystemUrlOpener),
        launch_executor: Box::new(crate::media::CommandLaunchExecutor),
        attachment_viewer: None,
        phone_lookup_observation: None,
        viewer_preview: None,
        viewer_zoom: 100,
        read_receipts: ReadReceiptCoordinator::default(),
        read_receipt_worker: crate::app::read_receipts::worker::Worker::new(
            tx.clone(),
            Box::new(crate::read_receipt_send::WhatsAppAdapter),
            Box::new(crate::db::SqlitePendingReceiptRepository::new(
                data_dir.join("whatsapp.db"),
            )),
        ),
        chat_read_sync: Box::new(crate::chat_read_sync::WhatsRustChatReadSync::default()),
        read_sync_worker_stopped_for_logout: false,
        optimistic_text_send_worker: crate::app::optimistic_text_send::Worker::new(
            tx.clone(),
            Box::new(crate::text_send::WhatsAppTextSendPort),
        ),
        phone_lookup_worker: crate::app::phone_lookup_worker::Worker::new(
            tx.clone(),
            Box::new(crate::phone_lookup::WhatsRustPhoneLookup),
        ),
        media_download_worker: Some(crate::app::download_worker::spawn_with_port(
            data_dir.join("media"),
            tx.clone(),
            Box::new(crate::media_download::WhatsRustMediaDownload),
        )),
        status_send_worker: crate::app::status_publish::Worker::new(
            tx.clone(),
            Box::new(crate::app::status_publish::WhatsAppStatusSendPort),
        ),
        pending_status_sends: 0,
        pending_outgoing_status: Vec::new(),
        status_batch_local_ids: Vec::new(),
        status_send_failure: None,
        status_retry_warning: false,
        pending_outgoing_text: HashMap::new(),
        completed_text_send_ids: VecDeque::new(),
        next_local_send_id: 1,
        kh: KeybindHandler::default(),
        contact_search_active: false,
        contact_search: TextInput::new(),
        pending_phone_lookup: None,
        next_phone_lookup_generation: 0,
        chat_filter: super::ChatFilter::All,
        filtered_chats: Vec::new(),
        should_quit: false,
        pending_logout: false,
        logout_in_progress: false,
        rail_on_logout: false,
        logout_menu_index: 0,
        tx,
        rx,
        input_reader: InputReader::new(),
        runtime_diagnostics: RuntimeDiagnostics::from_environment(cache_dir),
        chat_list_view: None,
        chat_list_revision: 0,
        archived_group_attention_cache: None,
        unread_filter_counts_cache: None,
        chat_list_mutation_depth: 0,
        chat_list_mutation_pending: false,
    };
    app
}

/// Opens two independent system clipboard handles with headless fallbacks.
fn open_clipboard_pair() -> (Box<dyn ClipboardReader>, Box<dyn ClipboardWriter>) {
    match Clipboard::new() {
        Ok(reader_clipboard) => {
            let reader: Box<dyn ClipboardReader> =
                Box::new(SystemClipboardReader(reader_clipboard));
            let writer: Box<dyn ClipboardWriter> = match Clipboard::new() {
                Ok(writer_clipboard) => Box::new(SystemClipboardWriter(writer_clipboard)),
                Err(_) => Box::new(UnavailableClipboardWriter),
            };
            (reader, writer)
        }
        Err(_) => (
            Box::new(UnavailableClipboardReader),
            Box::new(UnavailableClipboardWriter),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notifier_uses_the_same_selected_settings_file_after_migration_fallback() {
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("data");
        fs::create_dir_all(&data).unwrap();
        let legacy = preferences::settings_path(&data);
        fs::write(
            &legacy,
            "mouse=disable\nnotification_sound=/sounds/legacy.ogg\n",
        )
        .unwrap();
        let obstacle = root.path().join("blocked");
        fs::write(&obstacle, "not a directory").unwrap();
        let config = obstacle.join("wptui");
        let chosen = Arc::new(Mutex::new(None));
        let selected = Arc::clone(&chosen);
        let picker = Picker::halfblocks();
        let protocol = picker.protocol_type();
        let app = with_dirs_and_picker_and_ports(
            &data,
            &config,
            &data,
            picker,
            protocol,
            Box::new(SystemClock),
            move |path| {
                *selected.lock().unwrap() = Some(path.to_path_buf());
                Box::new(NotifyRustNotifier::new(path.to_path_buf()))
            },
        );
        assert!(!app.mouse_capture_enabled);
        assert_eq!(app.preferences_path, legacy);
        drop(app);
        fs::remove_file(&obstacle).unwrap();
        fs::create_dir_all(&config).unwrap();
        fs::write(
            preferences::settings_path(&config),
            "notification_sound=system\n",
        )
        .unwrap();
        assert_eq!(*chosen.lock().unwrap(), Some(legacy));
    }
}
