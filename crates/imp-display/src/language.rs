//! Symbolic language lookup and formatting of CP437/AVATAR templates.

use imp_config::{MadFile, StringTable};
use imp_core::charset::{Charset, CharsetError, ControlMode};
use imp_term::avatar::{AvatarOp, AvatarParser, AvatarTranslator};

/// Named entries used by Rust callers. Numbers are the Maximus LTF ABI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum StringId {
    /// Failed password attempt, with a decimal attempt count.
    WrongPassword = 0x03,
    /// Standard Enter prompt.
    PressEnter = 0x42,
    /// Password prompt.
    Password = 0x43,
    /// Log message for exhausting password attempts.
    LogInvalidPassword = 0x4a,
    /// Password retry limit message.
    InvalidPassword = 0x4b,
    /// City/location question.
    City = 0x52,
    /// Voice telephone question.
    Phone = 0x53,
    /// Alias question.
    Handle = 0x54,
    /// An entry in a numbered selection list.
    ListOption = 0x88,
    /// Enter prompt with the RIP control strip.
    PressEnterContinue = 0xb5,
    /// Name of the caller, for the system log.
    LogCalling = 0x107,
    /// Caller RIP status, with a left-aligned text parameter.
    RipStatus = 0x16f,
    /// Name lookup failure, for the system log.
    LogUnknownName = 0x179,
    /// New-user application log entry.
    LogApplication = 0x17a,
    /// Rejected name, for the system log.
    LogBadName = 0x17e,
    /// Initial caller name prompt, with an alias suffix.
    FirstName = 0x20d,
    /// Last name prompt, with an alias suffix.
    LastName = 0x20e,
    /// Optional alias suffix for the name prompt.
    AliasSuffix = 0x20f,
    /// Invalid name punctuation message.
    InvalidName = 0x210,
    /// Notice for a preregistered-only BBS.
    PrivateSystem = 0x212,
    /// New password question.
    CreatePassword = 0x21b,
    /// Password confirmation question.
    RepeatPassword = 0x21e,
    /// Imperator account creation confirmation.
    ConfirmApplication = 0xf000,
    /// Imperator real-name question for an alias-first system.
    RealName = 0xf001,
    /// Imperator optional data telephone question.
    DataPhone = 0xf002,
    /// Imperator display preference question.
    ChooseVideo = 0xf003,
    /// Imperator charset preference question.
    ChooseCharset = 0xf004,
    /// Imperator colour-depth preference question.
    ChooseColour = 0xf005,
    /// Imperator invalid menu choice message.
    InvalidChoice = 0xf006,
    /// Imperator password length message.
    WeakPassword = 0xf007,
    /// Imperator password mismatch message (does not echo either secret).
    PasswordMismatch = 0xf008,
    /// Imperator account insertion conflict.
    NameTaken = 0xf009,
    /// Imperator account lookup miss.
    NoAccount = 0xf00a,
    /// Imperator authenticated placeholder prompt.
    SignedIn = 0xf00b,
    /// Ask an authenticated caller to confirm logoff.
    ConfirmLogoff = 0xf00c,
    /// Prompt beneath a generated novice menu.
    MenuSelect = 0xf00d,
    /// A key did not select an accessible option.
    MenuInvalid = 0xf00e,
    /// A configured command has no implementation yet.
    MenuUnavailable = 0xf00f,
    /// Message section heading.
    MenuMessage = 0xf010,
    /// File section heading.
    MenuFile = 0xf011,
    /// Change section heading.
    MenuChange = 0xf012,
    /// Chat section heading.
    MenuChat = 0xf013,
    /// Generic settings input prompt.
    SettingPrompt = 0xf014,
    /// A requested change was saved.
    SettingSaved = 0xf015,
    /// A requested change was rejected.
    SettingRejected = 0xf016,
    /// Prompts for the existing password before changing it.
    CurrentPassword = 0xf017,
    /// System version banner.
    SystemVersion = 0xf018,
    /// System activity counters.
    SystemStats = 0xf019,
    /// A sysop page was requested.
    SysopPage = 0xf01a,
    /// Instructions for entering a private comment.
    CommentInstructions = 0xf01b,
    /// Heading for the selected account in the sysop editor.
    UserEditorAccount = 0xf01c,
    /// Prompt to select a message by number.
    MessageNumber = 0xf01d,
    /// A message command needs an accessible area.
    MessageAreaRequired = 0xf01e,
    /// No visible message matched the request.
    MessageNotFound = 0xf01f,
    /// Invalid message number.
    MessageInvalidNumber = 0xf020,
    /// A message header (area, number, sender, recipient, subject).
    MessageHeader = 0xf021,
    /// Message date line.
    MessageDate = 0xf022,
    /// Message attributes line.
    MessageAttributes = 0xf023,
    /// Message origin address.
    MessageOrigin = 0xf024,
    /// Message destination address.
    MessageDestination = 0xf025,
    /// Message control line.
    MessageKludge = 0xf026,
    /// A message action requires sysop access.
    MessageSysopRequired = 0xf027,
    /// Browse area scope.
    BrowseAreas = 0xf028,
    /// Browse match mode.
    BrowseCriteria = 0xf029,
    /// Browse output mode.
    BrowseOutput = 0xf02a,
    /// Browse starting number or last-read shortcut.
    BrowseFrom = 0xf02b,
    /// Browse search field.
    BrowseField = 0xf02c,
    /// Browse search text.
    BrowseText = 0xf02d,
    /// Brief listing row (area, number, from, to, subject).
    BrowseRow = 0xf02e,
    /// Message area tag prompt.
    TagPrompt = 0xf030,
    /// Message area was tagged.
    TagAdded = 0xf031,
    /// Message area tag was removed.
    TagRemoved = 0xf032,
    /// Prompt to set or clear the browse date restriction.
    BrowseDatePrompt = 0xf033,
    /// A date did not parse.
    BrowseDateInvalid = 0xf034,
    /// No previous call date is available.
    BrowseNoCallDate = 0xf035,
    /// Legacy tracking is explicitly unsupported.
    MessageTrackUnsupported = 0xf036,
    /// Message recipient or sender field.
    WriteName = 0xf037,
    /// Message subject field.
    WriteSubject = 0xf038,
    /// Explicit netmail destination.
    WriteAddress = 0xf039,
    /// Public or private handling.
    WritePrivacy = 0xf03a,
    /// Optional netmail handling bit.
    WriteAttribute = 0xf03b,
    /// Instructions for entering draft lines.
    WriteBody = 0xf03c,
    /// Built-in edit menu.
    WriteMenu = 0xf03d,
    /// Edit-menu prompt.
    WriteAction = 0xf03e,
    /// Number of a line to edit or delete.
    WriteLineNumber = 0xf03f,
    /// Replacement or insertion text.
    WriteLine = 0xf040,
    /// Name of a text file in the operator's import directory.
    WriteDiskFile = 0xf041,
    /// Header failed basic or area-specific validation.
    WriteInvalid = 0xf042,
    /// Message operation is forbidden.
    WriteDenied = 0xf043,
    /// Text or line count exceeds a draft limit.
    WriteTooLong = 0xf044,
    /// Netmail charge does not fit the caller's balance.
    WriteNoCredit = 0xf045,
    /// Cannot post to a network area without an origin.
    WriteNoOrigin = 0xf046,
    /// Text import could not be completed.
    WriteFileError = 0xf047,
    /// Prompt to use a pseudonym in an anonymous area.
    WritePseudonym = 0xf048,
    /// Prompt for formatting a numbered draft line.
    WriteListedLine = 0xf049,
    /// No text in the draft.
    WriteEmpty = 0xf04a,
    /// Include or skip an optional draft action.
    WriteConfirm = 0xf04b,
    /// BORED numbered input prompt.
    BoredNumber = 0xf04c,
    /// Header fields for BORED's draft list.
    BoredHeader = 0xf04d,
    /// Search prompt for the line replacement command.
    BoredSearch = 0xf04e,
    /// Last line of the range to remove.
    BoredDeleteEnd = 0xf04f,
    /// Fallback BORED instructions.
    BoredHelp = 0xf050,
    /// `MaxEd` status while inserting text.
    MaxedInsert = 0xf051,
    /// `MaxEd` status while replacing text.
    MaxedOverwrite = 0xf052,
    /// Fallback `MaxEd` help.
    MaxedHelp = 0xf053,
    /// Prompt to return to `MaxEd` after help.
    MaxedResume = 0xf054,
    /// Area for a reply or move.
    WriteArea = 0xf055,
    /// Confirmation for changing a received or exported message.
    WriteChangeLocked = 0xf056,
    /// Confirmation for deleting the selected message.
    WriteKill = 0xf057,
    /// Headers included in a forwarded draft.
    WriteForwardHeader = 0xf058,
    /// Prompt to start a Zmodem receive on the terminal.
    WriteSend = 0xf059,
    /// Prompt to start a Zmodem send on the terminal.
    WriteReceive = 0xf05a,
    /// Offer to attach a local file to a new message.
    WriteAttach = 0xf05b,
    /// Operator's message export filename.
    WriteExportPath = 0xf05c,
    /// Error appending the message to the export.
    WriteExportError = 0xf05d,
    /// No native attachment for the selected message.
    WriteNoAttachment = 0xf05e,
    /// The file transfer failed.
    WriteTransferError = 0xf05f,
    /// An offline reply archive could not be imported.
    QwkRepInvalid = 0xf060,
    /// Counts of posted and rejected offline replies.
    QwkRepResult = 0xf061,
    /// Start a QWK packet download.
    QwkSend = 0xf062,
    /// Data or archive error prevented packing an offline packet.
    QwkPackError = 0xf063,
    /// Packet skipped or incompletely received.
    QwkNotDelivered = 0xf064,
    /// File area selection prompt.
    FileAreaPrompt = 0xf065,
    /// A file area or file is absent or inaccessible.
    FileUnavailable = 0xf066,
    /// Filename or mask prompt.
    FileNamePrompt = 0xf067,
    /// Last new-file scan date prompt.
    FileSincePrompt = 0xf068,
    /// Indexed file needs a disk rescan or has gone offline.
    FileOffline = 0xf069,
    /// Listing/scan result count.
    FileMatches = 0xf06a,
    /// File listing or view failed.
    FileReadError = 0xf06b,
    /// File locate prompt.
    FileLocatePrompt = 0xf06c,
    /// Binary file cannot be displayed as text.
    FileBinary = 0xf06d,
    /// Download queue action prompt.
    FileTagPrompt = 0xf06e,
    /// Remove one or more numbered queue entries.
    FileTagRemove = 0xf06f,
    /// A file was added to the download queue.
    FileTagged = 0xf070,
    /// The file is already in the download queue.
    FileTagDuplicate = 0xf071,
    /// The queue cannot accept more entries.
    FileTagFull = 0xf072,
    /// Total bytes, estimated seconds, and estimate rate.
    FileTagTotal = 0xf073,
    /// Ask which transfer protocol to use for a file download.
    FileProtocolPrompt = 0xf074,
    /// Begin a file transfer using the selected protocol.
    FileTransferStart = 0xf075,
    /// System log entry for completed file downloads.
    LogFileDownload = 0xf076,
    /// Ask for the filename of an Xmodem upload.
    FileUploadName = 0xf077,
    /// Begin a file upload using the selected protocol.
    FileUploadStart = 0xf078,
    /// Ask for an uploaded file's description.
    FileUploadDescription = 0xf079,
    /// An upload failed its validation hook.
    FileUploadRejected = 0xf07a,
    /// Number of uploaded files.
    FileUploadComplete = 0xf07b,
    /// Ask for the destination area when moving a file.
    FileHurlAreaPrompt = 0xf07f,
    /// Ask for the override directory for a file.
    FileOverridePathPrompt = 0xf080,
    /// Confirm completion of a sysop file operation.
    FileOperationComplete = 0xf081,
    /// Heading for the online caller list.
    WhoHeading = 0xf082,
    /// An online caller (node, name, activity, availability).
    WhoRow = 0xf083,
    /// The caller is at a menu.
    ChatActivityMenu = 0xf084,
    /// The caller is in a message area.
    ChatActivityMessages = 0xf085,
    /// The caller is in a file area.
    ChatActivityFiles = 0xf086,
    /// The caller is connected with an SSH file client.
    ChatActivityTransfer = 0xf087,
    /// The caller is available for chat.
    ChatAvailable = 0xf088,
    /// The caller is not available for chat.
    ChatUnavailable = 0xf089,
    /// The caller is waiting for or participating in chat.
    ChatActivityChat = 0xf08a,
    /// Ask which node to page.
    ChatPageNode = 0xf08b,
    /// The target node cannot be paged.
    ChatPageFailed = 0xf08c,
    /// Confirm the page and wait for a response.
    ChatPageWaiting = 0xf08d,
    /// Incoming page, with sender's node and name.
    ChatPageNotice = 0xf08e,
    /// There is no page to accept.
    ChatNoPage = 0xf08f,
    /// The caller now accepts chat pages.
    ChatToggleOn = 0xf090,
    /// The caller no longer accepts chat pages.
    ChatToggleOff = 0xf091,
    /// The other caller joined private chat.
    ChatJoined = 0xf092,
    /// Line-mode chat input prompt.
    ChatPrompt = 0xf093,
    /// Chat ended or the page was cancelled.
    ChatEnded = 0xf095,
    /// List of line-mode chat commands.
    ChatHelp = 0xf096,
    /// Participant's node and name.
    ChatParticipant = 0xf097,
    /// The chat message could not be delivered.
    ChatNotDelivered = 0xf098,
    /// Ask which CB channel to join.
    ChatChannelPrompt = 0xf099,
    /// The requested channel is out of range.
    ChatChannelInvalid = 0xf09a,
    /// This caller cannot join a CB channel.
    ChatChannelUnavailable = 0xf09b,
    /// Confirm entry to a CB channel.
    ChatChannelJoined = 0xf09c,
    /// Begin an operator chat.
    OperatorChat = 0xf09d,
    /// A sysop page cannot be sent.
    SysopPageUnavailable = 0xf09e,
    /// A sysop page timed out.
    SysopPageUnanswered = 0xf09f,
    /// The caller canceled a sysop page.
    SysopPageCancelled = 0xf0a0,
    /// Waiting for an answer to a sysop page.
    SysopPageWaiting = 0xf0a1,
    /// An exclusive scheduled event will soon end the call.
    ScheduledEventWarning = 0xf0a2,
    /// An exclusive scheduled event ended the call.
    ScheduledEventDue = 0xf0a3,
    /// An exclusive scheduled event is preventing new calls.
    ScheduledEventClosed = 0xf0a4,
    /// A native door could not run successfully.
    DoorFailed = 0xf0a5,
    /// Ask for one of the built-in or configured transfer protocols.
    FileExternalProtocolPrompt = 0xf0a6,
    /// Hotkeys are now enabled.
    SettingHotkeysOn = 0xf0a7,
    /// Hotkeys are now disabled.
    SettingHotkeysOff = 0xf0a8,
    /// The line message editor is now preferred.
    SettingEditorLine = 0xf0a9,
    /// The full-screen message editor is now preferred and available.
    SettingEditorFull = 0xf0aa,
    /// The full-screen preference was saved but the session is in TTY mode.
    SettingEditorTty = 0xf0ab,
    /// System log entry for completed file uploads.
    LogFileUpload = 0xf07c,
}

impl StringId {
    /// The corresponding `.mad` source symbol.
    #[expect(clippy::too_many_lines, reason = "one mapping per language identifier")]
    pub const fn symbol(self) -> &'static str {
        match self {
            Self::WhoHeading => "v4_who_heading",
            Self::WhoRow => "v4_who_row",
            Self::ChatActivityMenu => "v4_chat_activity_menu",
            Self::ChatActivityMessages => "v4_chat_activity_messages",
            Self::ChatActivityFiles => "v4_chat_activity_files",
            Self::ChatActivityTransfer => "v4_chat_activity_transfer",
            Self::ChatAvailable => "v4_chat_available",
            Self::ChatUnavailable => "v4_chat_unavailable",
            Self::ChatActivityChat => "v4_chat_activity_chat",
            Self::ChatPageNode => "v4_chat_page_node",
            Self::ChatPageFailed => "v4_chat_page_failed",
            Self::ChatPageWaiting => "v4_chat_page_waiting",
            Self::ChatPageNotice => "v4_chat_page_notice",
            Self::ChatNoPage => "v4_chat_no_page",
            Self::ChatToggleOn => "v4_chat_toggle_on",
            Self::ChatToggleOff => "v4_chat_toggle_off",
            Self::ChatJoined => "v4_chat_joined",
            Self::ChatPrompt => "v4_chat_prompt",
            Self::ChatEnded => "v4_chat_ended",
            Self::ChatHelp => "v4_chat_help",
            Self::ChatParticipant => "v4_chat_participant",
            Self::ChatNotDelivered => "v4_chat_not_delivered",
            Self::ChatChannelPrompt => "v4_chat_channel_prompt",
            Self::ChatChannelInvalid => "v4_chat_channel_invalid",
            Self::ChatChannelUnavailable => "v4_chat_channel_unavailable",
            Self::ChatChannelJoined => "v4_chat_channel_joined",
            Self::OperatorChat => "v4_operator_chat",
            Self::SysopPageUnavailable => "v4_sysop_page_unavailable",
            Self::SysopPageUnanswered => "v4_sysop_page_unanswered",
            Self::SysopPageCancelled => "v4_sysop_page_cancelled",
            Self::SysopPageWaiting => "v4_sysop_page_waiting",
            Self::ScheduledEventWarning => "v4_scheduled_event_warning",
            Self::ScheduledEventDue => "v4_scheduled_event_due",
            Self::ScheduledEventClosed => "v4_scheduled_event_closed",
            Self::DoorFailed => "v4_door_failed",
            Self::FileExternalProtocolPrompt => "v4_file_external_protocol_prompt",
            Self::SettingHotkeysOn => "v4_setting_hotkeys_on",
            Self::SettingHotkeysOff => "v4_setting_hotkeys_off",
            Self::SettingEditorLine => "v4_setting_editor_line",
            Self::SettingEditorFull => "v4_setting_editor_full",
            Self::SettingEditorTty => "v4_setting_editor_tty",
            Self::WrongPassword => "wrong_pwd",
            Self::PressEnter => "press_enter_s",
            Self::Password => "usr_pwd",
            Self::LogInvalidPassword => "l_invalid_pwd",
            Self::InvalidPassword => "invalid_pwd",
            Self::City => "enter_city",
            Self::Phone => "enter_phone",
            Self::Handle => "enter_name",
            Self::ListOption => "list_option",
            Self::PressEnterContinue => "press_enter_c",
            Self::LogCalling => "so_and_so_calling",
            Self::RipStatus => "stat_11",
            Self::LogUnknownName => "log_not_in_ulist",
            Self::LogApplication => "log_applic",
            Self::LogBadName => "bad_uword",
            Self::FirstName => "what_first_name",
            Self::LastName => "what_last_name",
            Self::AliasSuffix => "s_alias",
            Self::InvalidName => "invalid_punct",
            Self::PrivateSystem => "pvt_system",
            Self::CreatePassword => "get_pwd1",
            Self::RepeatPassword => "check_pwd2",
            Self::ConfirmApplication => "v4_confirm_application",
            Self::RealName => "v4_real_name",
            Self::DataPhone => "v4_data_phone",
            Self::ChooseVideo => "v4_choose_video",
            Self::ChooseCharset => "v4_choose_charset",
            Self::ChooseColour => "v4_choose_colour",
            Self::InvalidChoice => "v4_invalid_choice",
            Self::WeakPassword => "v4_weak_password",
            Self::PasswordMismatch => "v4_password_mismatch",
            Self::NameTaken => "v4_name_taken",
            Self::NoAccount => "v4_no_account",
            Self::SignedIn => "v4_signed_in",
            Self::ConfirmLogoff => "v4_confirm_logoff",
            Self::MenuSelect => "v4_menu_select",
            Self::MenuInvalid => "v4_menu_invalid",
            Self::MenuUnavailable => "v4_menu_unavailable",
            Self::MenuMessage => "v4_menu_message",
            Self::MenuFile => "v4_menu_file",
            Self::MenuChange => "v4_menu_change",
            Self::MenuChat => "v4_menu_chat",
            Self::SettingPrompt => "v4_setting_prompt",
            Self::SettingSaved => "v4_setting_saved",
            Self::SettingRejected => "v4_setting_rejected",
            Self::CurrentPassword => "v4_current_password",
            Self::SystemVersion => "v4_system_version",
            Self::SystemStats => "v4_system_stats",
            Self::SysopPage => "v4_sysop_page",
            Self::CommentInstructions => "v4_comment_instructions",
            Self::UserEditorAccount => "v4_user_editor_account",
            Self::MessageNumber => "v4_message_number",
            Self::MessageAreaRequired => "v4_message_area_required",
            Self::MessageNotFound => "v4_message_not_found",
            Self::MessageInvalidNumber => "v4_message_invalid_number",
            Self::MessageHeader => "v4_message_header",
            Self::MessageDate => "v4_message_date",
            Self::MessageAttributes => "v4_message_attributes",
            Self::MessageOrigin => "v4_message_origin",
            Self::MessageDestination => "v4_message_destination",
            Self::MessageKludge => "v4_message_kludge",
            Self::MessageSysopRequired => "v4_message_sysop_required",
            Self::BrowseAreas => "v4_browse_areas",
            Self::BrowseCriteria => "v4_browse_criteria",
            Self::BrowseOutput => "v4_browse_output",
            Self::BrowseFrom => "v4_browse_from",
            Self::BrowseField => "v4_browse_field",
            Self::BrowseText => "v4_browse_text",
            Self::BrowseRow => "v4_browse_row",
            Self::TagPrompt => "v4_tag_prompt",
            Self::TagAdded => "v4_tag_added",
            Self::TagRemoved => "v4_tag_removed",
            Self::BrowseDatePrompt => "v4_browse_date_prompt",
            Self::BrowseDateInvalid => "v4_browse_date_invalid",
            Self::BrowseNoCallDate => "v4_browse_no_call_date",
            Self::MessageTrackUnsupported => "v4_message_track_unsupported",
            Self::WriteName => "v4_write_name",
            Self::WriteSubject => "v4_write_subject",
            Self::WriteAddress => "v4_write_address",
            Self::WritePrivacy => "v4_write_privacy",
            Self::WriteAttribute => "v4_write_attribute",
            Self::WriteBody => "v4_write_body",
            Self::WriteMenu => "v4_write_menu",
            Self::WriteAction => "v4_write_action",
            Self::WriteLineNumber => "v4_write_line_number",
            Self::WriteLine => "v4_write_line",
            Self::WriteDiskFile => "v4_write_disk_file",
            Self::WriteInvalid => "v4_write_invalid",
            Self::WriteDenied => "v4_write_denied",
            Self::WriteTooLong => "v4_write_too_long",
            Self::WriteNoCredit => "v4_write_no_credit",
            Self::WriteNoOrigin => "v4_write_no_origin",
            Self::WriteFileError => "v4_write_file_error",
            Self::WritePseudonym => "v4_write_pseudonym",
            Self::WriteListedLine => "v4_write_listed_line",
            Self::WriteEmpty => "v4_write_empty",
            Self::WriteConfirm => "v4_write_confirm",
            Self::BoredNumber => "v4_bored_number",
            Self::BoredHeader => "v4_bored_header",
            Self::BoredSearch => "v4_bored_search",
            Self::BoredDeleteEnd => "v4_bored_delete_end",
            Self::BoredHelp => "v4_bored_help",
            Self::MaxedInsert => "v4_maxed_insert",
            Self::MaxedOverwrite => "v4_maxed_overwrite",
            Self::MaxedHelp => "v4_maxed_help",
            Self::MaxedResume => "v4_maxed_resume",
            Self::WriteArea => "v4_write_area",
            Self::WriteChangeLocked => "v4_write_change_locked",
            Self::WriteKill => "v4_write_kill",
            Self::WriteForwardHeader => "v4_write_forward_header",
            Self::WriteSend => "v4_write_send",
            Self::WriteReceive => "v4_write_receive",
            Self::WriteAttach => "v4_write_attach",
            Self::WriteExportPath => "v4_write_export_path",
            Self::WriteExportError => "v4_write_export_error",
            Self::WriteNoAttachment => "v4_write_no_attachment",
            Self::WriteTransferError => "v4_write_transfer_error",
            Self::QwkRepInvalid => "v4_qwk_rep_invalid",
            Self::QwkRepResult => "v4_qwk_rep_result",
            Self::QwkSend => "v4_qwk_send",
            Self::QwkPackError => "v4_qwk_pack_error",
            Self::QwkNotDelivered => "v4_qwk_not_delivered",
            Self::FileAreaPrompt => "v4_file_area_prompt",
            Self::FileUnavailable => "v4_file_unavailable",
            Self::FileNamePrompt => "v4_file_name_prompt",
            Self::FileSincePrompt => "v4_file_since_prompt",
            Self::FileOffline => "v4_file_offline",
            Self::FileMatches => "v4_file_matches",
            Self::FileReadError => "v4_file_read_error",
            Self::FileLocatePrompt => "v4_file_locate_prompt",
            Self::FileBinary => "v4_file_binary",
            Self::FileTagPrompt => "v4_file_tag_prompt",
            Self::FileTagRemove => "v4_file_tag_remove",
            Self::FileTagged => "v4_file_tagged",
            Self::FileTagDuplicate => "v4_file_tag_duplicate",
            Self::FileTagFull => "v4_file_tag_full",
            Self::FileTagTotal => "v4_file_tag_total",
            Self::FileProtocolPrompt => "v4_file_protocol_prompt",
            Self::FileTransferStart => "v4_file_transfer_start",
            Self::LogFileDownload => "v4_log_file_download",
            Self::FileUploadName => "v4_file_upload_name",
            Self::FileUploadStart => "v4_file_upload_start",
            Self::FileUploadDescription => "v4_file_upload_description",
            Self::FileUploadRejected => "v4_file_upload_rejected",
            Self::FileUploadComplete => "v4_file_upload_complete",
            Self::FileHurlAreaPrompt => "v4_file_hurl_area_prompt",
            Self::FileOverridePathPrompt => "v4_file_override_path_prompt",
            Self::FileOperationComplete => "v4_file_operation_complete",
            Self::LogFileUpload => "v4_log_file_upload",
        }
    }

    /// Legacy number used in a compiled `.ltf`.
    pub const fn number(self) -> u16 {
        self as u16
    }
}

/// A named source or a numeric legacy language table.
#[derive(Debug, Clone, Copy)]
pub enum Language<'a> {
    /// Source language: resolve symbols even if entries are reordered.
    Source(&'a MadFile),
    /// Compiled language: slots must match the Maximus numbering.
    Compiled(&'a StringTable),
}

impl<'a> Language<'a> {
    fn get(self, id: StringId, rip: bool) -> Option<&'a [u8]> {
        let (table, number) = match self {
            Self::Source(mad) => (&mad.table, mad.symbol(id.symbol())?.number),
            Self::Compiled(table) => (table, id.number()),
        };
        if rip && let Some(alternate) = table.alternate(number) {
            return Some(alternate);
        }
        table.string(number)
    }
}

/// Selects the caller's language with a required system-default fallback.
#[derive(Debug, Clone, Copy)]
pub struct Languages<'a> {
    /// The system's default language.
    pub default: Language<'a>,
    /// The caller's selected language, when different.
    pub selected: Option<Language<'a>>,
}

impl<'a> Languages<'a> {
    /// Look up the stored byte string, including the RIP alternate if selected.
    ///
    /// # Errors
    ///
    /// Returns [`LanguageError::Missing`] if neither table defines the ID.
    pub fn get(self, id: StringId, rip: bool) -> Result<&'a [u8], LanguageError> {
        self.selected
            .and_then(|table| table.get(id, rip))
            .or_else(|| self.default.get(id, rip))
            .ok_or(LanguageError::Missing(id))
    }
}

/// A checked argument to a language format string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Param<'a> {
    /// String parameter.
    Text(&'a str),
    /// Signed decimal or a dynamic width/precision.
    Int(i64),
    /// Unsigned decimal, octal, or hexadecimal.
    UInt(u64),
    /// A single CP437-representable character.
    Char(char),
}

/// A missing ID, invalid template or unrepresentable substitution.
#[derive(Debug, thiserror::Error)]
pub enum LanguageError {
    /// No string is available in either language.
    #[error("missing language string {0:?}")]
    Missing(StringId),
    /// Incomplete template or mismatched argument types.
    #[error("invalid language format or arguments near parameter {0}")]
    Format(usize),
    /// A parameter cannot be represented in the legacy encoding.
    #[error(transparent)]
    Charset(#[from] CharsetError),
}

/// Format and render a MAID string with the session's terminal translator.
/// Argument bytes are always text, not AVATAR operations.
///
/// # Errors
///
/// Returns an error if the format, argument count, types or encoding are invalid.
pub fn render(
    template: &[u8],
    parameters: &[Param<'_>],
    terminal: &mut AvatarTranslator,
) -> Result<Vec<u8>, LanguageError> {
    let ops = AvatarParser::parse(template);
    let mut args = Arguments {
        params: parameters,
        index: 0,
    };
    let mut output = Vec::new();
    let mut span = Vec::new();
    for op in ops {
        if let AvatarOp::Byte(byte) = op {
            span.push(byte);
        } else {
            write_span(&span, &mut args, terminal, &mut output)?;
            span.clear();
            terminal.translate_op(op, &mut output);
        }
    }
    write_span(&span, &mut args, terminal, &mut output)?;
    if args.index != parameters.len() {
        return Err(LanguageError::Format(args.index));
    }
    Ok(output)
}

struct Arguments<'a> {
    params: &'a [Param<'a>],
    index: usize,
}

impl<'a> Arguments<'a> {
    fn next(&mut self) -> Result<Param<'a>, LanguageError> {
        let value = self.params.get(self.index).copied().ok_or(self.error())?;
        self.index += 1;
        Ok(value)
    }

    fn error(&self) -> LanguageError {
        LanguageError::Format(self.index)
    }

    fn quantity(&mut self, input: &mut &[u8]) -> Result<Option<i64>, LanguageError> {
        if let Some(tail) = input.strip_prefix(b"*") {
            *input = tail;
            return match self.next()? {
                Param::Int(value) if value.unsigned_abs() <= 65_536 => Ok(Some(value)),
                _ => Err(self.error()),
            };
        }
        let len = input
            .iter()
            .take_while(|byte| byte.is_ascii_digit())
            .count();
        if len == 0 {
            return Ok(None);
        }
        let (digits, tail) = input.split_at(len);
        *input = tail;
        let number = std::str::from_utf8(digits)
            .ok()
            .and_then(|digits| digits.parse::<i64>().ok());
        number
            .filter(|&value| value <= 65_536)
            .map(Some)
            .ok_or(self.error())
    }
}

fn write_span(
    mut span: &[u8],
    args: &mut Arguments<'_>,
    terminal: &mut AvatarTranslator,
    output: &mut Vec<u8>,
) -> Result<(), LanguageError> {
    while let Some((&byte, rest)) = span.split_first() {
        span = rest;
        if byte != b'%' {
            terminal.translate_op(AvatarOp::Byte(byte), output);
        } else if let Some(tail) = span.strip_prefix(b"%") {
            terminal.translate_op(AvatarOp::Byte(b'%'), output);
            span = tail;
        } else {
            for byte in substitution(&mut span, args)? {
                terminal.translate_op(AvatarOp::Byte(byte), output);
            }
        }
    }
    Ok(())
}

fn substitution(input: &mut &[u8], args: &mut Arguments<'_>) -> Result<Vec<u8>, LanguageError> {
    let flags_len = input
        .iter()
        .take_while(|byte| b"-+ #0".contains(byte))
        .count();
    let (flags, tail) = input.split_at(flags_len);
    *input = tail;
    let width = args.quantity(input)?.unwrap_or(0);
    let left = flags.contains(&b'-') || width < 0;
    let width = usize::try_from(width.unsigned_abs()).map_err(|_| args.error())?;
    let precision = if let Some(tail) = input.strip_prefix(b".") {
        *input = tail;
        usize::try_from(args.quantity(input)?.unwrap_or(0)).ok()
    } else {
        None
    };
    if let Some(b'l' | b'h') = input.first() {
        *input = &input[1..];
    }
    let (&specifier, rest) = input.split_first().ok_or_else(|| args.error())?;
    *input = rest;
    let (prefix, mut value) = match (specifier, args.next()?) {
        (b's', Param::Text(text)) => {
            let mut bytes = Charset::Cp437.encode(text, ControlMode::Text)?;
            bytes.truncate(precision.unwrap_or(bytes.len()));
            ("", bytes)
        }
        (b'c', Param::Char(character)) => (
            "",
            Charset::Cp437.encode(&character.to_string(), ControlMode::Text)?,
        ),
        (b'd' | b'i', Param::Int(number)) => {
            let prefix = if number < 0 {
                "-"
            } else if flags.contains(&b'+') {
                "+"
            } else if flags.contains(&b' ') {
                " "
            } else {
                ""
            };
            (prefix, digits(number.unsigned_abs().to_string(), precision))
        }
        (b'u' | b'o' | b'x' | b'X', Param::UInt(number)) => {
            let (prefix, number) = match specifier {
                b'o' => ("0", format!("{number:o}")),
                b'x' => ("0x", format!("{number:x}")),
                b'X' => ("0X", format!("{number:X}")),
                _ => ("", number.to_string()),
            };
            let prefix = if flags.contains(&b'#') && number != "0" {
                prefix
            } else {
                ""
            };
            (prefix, digits(number, precision))
        }
        _ => return Err(args.error()),
    };
    let padding = width.saturating_sub(prefix.len() + value.len());
    let zero =
        flags.contains(&b'0') && precision.is_none() && !matches!(specifier, b'c' | b's') && !left;
    let mut output = Vec::new();
    if !left && !zero {
        output.resize(padding, b' ');
    }
    output.extend_from_slice(prefix.as_bytes());
    if zero {
        output.resize(output.len() + padding, b'0');
    }
    output.append(&mut value);
    if left {
        output.resize(output.len() + padding, b' ');
    }
    Ok(output)
}

fn digits(value: String, precision: Option<usize>) -> Vec<u8> {
    if value == "0" && precision == Some(0) {
        return Vec::new();
    }
    let mut bytes = vec![b'0'; precision.unwrap_or(0).saturating_sub(value.len())];
    bytes.extend(value.into_bytes());
    bytes
}
