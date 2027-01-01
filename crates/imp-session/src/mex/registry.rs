//! Complete legacy import inventory; hardware-only stubs are explicit.

/// Intrinsic implementation group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Binding {
    /// Normal terminal service.
    Terminal,
    /// Byte-string and clock operations.
    Scalar,
    /// Confined filesystem operations.
    File,
    /// User, area, class, tagging and language service.
    Service,
    /// Other session services and shared objects.
    Misc,
    /// Explicitly unavailable legacy hardware or unrestricted shell operation.
    Stub,
}

const GROUPS: &[(Binding, &str)] = &[
    (
        Binding::Terminal,
        "__printCHAR __printINT __printLONG __printSTRING __printUNSIGNED_CHAR __printUNSIGNED_INT __printUNSIGNED_LONG display_file do_more getch input_ch input_list input_str iskeyboard issnoop kbhit keyboard localkey menu_cmd reset_more set_output snoop vidsync",
    ),
    (
        Binding::Scalar,
        "itostr long_to_stamp ltostr stamp_string stamp_to_long strfind stridx strlen strlower strpad strpadleft strridx strtoi strtok strtol strupper substr time timestamp strtrim uitostr ultostr",
    ),
    (
        Binding::File,
        "close filecopy filedate fileexists filefindclose filefindfirst filefindnext filesize open read readln remove rename seek tell write writeln",
    ),
    (
        Binding::Service,
        "class_abbrev class_info class_loginfile class_name class_to_priv file_area fileareafindclose fileareafindfirst fileareafindnext fileareafindprev fileareaselect hstr language_num_to_name lstr msg_area msgareafindclose msgareafindfirst msgareafindnext msgareafindprev msgareaselect privok prm_string tag_dequeue_file tag_get_name tag_queue_file tag_queue_size usercreate userfilesize userfindclose userfindnext userfindopen userfindprev userfindseek userremove userupdate",
    ),
    (
        Binding::Misc,
        "ansi_detect call_close call_numrecs call_open call_read carrier chat_querystatus chatstart compressor_num_to_name create_static_data create_static_string destroy_static_data destroy_static_string get_static_data get_static_string log protocol_num_to_name rip_detect rip_hasfile rip_send screen_length screen_width set_static_data set_static_string set_textsize sleep term_length term_width timeadjust timeadjustsoft timeleft timeon xfertime",
    ),
    (
        Binding::Stub,
        "dcd_check mdm_command mdm_flow shell time_check",
    ),
];

/// Every Maximus import spelling and its explicit implementation category.
pub fn legacy() -> impl Iterator<Item = (&'static str, Binding)> {
    GROUPS.iter().flat_map(|(binding, names)| {
        names
            .split_ascii_whitespace()
            .map(move |name| (name, *binding))
    })
}

/// Looks up a Maximus import without case folding.
#[must_use]
pub fn binding(name: &str) -> Option<Binding> {
    legacy().find_map(|(candidate, binding)| (candidate == name).then_some(binding))
}
