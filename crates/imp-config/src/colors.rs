//! `colors.ctl` attribute definitions.

use imp_term::{Attribute, Style};

use crate::{ConfigItem, Diagnostic, SectionKind, Severity, SystemConfig};

/// A named colour slot from the `Colors` section.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ColorSlot {
    /// `Status Bar`: local status line.
    StatusBar,
    /// `Status Chat`: status-line chat-request indicator.
    StatusChat,
    /// `Status Key`: status-line key help.
    StatusKey,
    /// `Popup Text`: sysop pop-up window text.
    PopupText,
    /// `Popup Border`: sysop pop-up window border.
    PopupBorder,
    /// `Popup Highlight`: highlighted pop-up text.
    PopupHighlight,
    /// `Popup List`: pop-up pick-list entries.
    PopupList,
    /// `Popup LSelect`: selected pop-up pick-list entry.
    PopupListSelect,
    /// `WFC Status`: waiting-for-caller status window.
    WfcStatus,
    /// `WFC StatusBor`: status window border.
    WfcStatusBorder,
    /// `WFC Modem`: modem window (connection activity in Imperator).
    WfcModem,
    /// `WFC ModemBor`: modem window border.
    WfcModemBorder,
    /// `WFC Keys`: key help window.
    WfcKeys,
    /// `WFC KeysBor`: key help window border.
    WfcKeysBorder,
    /// `WFC Activity`: activity log window.
    WfcActivity,
    /// `WFC ActivityBor`: activity log window border.
    WfcActivityBorder,
    /// `WFC Name`: system name line.
    WfcName,
    /// `WFC Line`: separator line.
    WfcLine,
}

const SLOTS: [(&str, &str, ColorSlot); 18] = [
    ("status", "bar", ColorSlot::StatusBar),
    ("status", "chat", ColorSlot::StatusChat),
    ("status", "key", ColorSlot::StatusKey),
    ("popup", "text", ColorSlot::PopupText),
    ("popup", "border", ColorSlot::PopupBorder),
    ("popup", "highlight", ColorSlot::PopupHighlight),
    ("popup", "list", ColorSlot::PopupList),
    ("popup", "lselect", ColorSlot::PopupListSelect),
    ("wfc", "status", ColorSlot::WfcStatus),
    ("wfc", "statusbor", ColorSlot::WfcStatusBorder),
    ("wfc", "modem", ColorSlot::WfcModem),
    ("wfc", "modembor", ColorSlot::WfcModemBorder),
    ("wfc", "keys", ColorSlot::WfcKeys),
    ("wfc", "keysbor", ColorSlot::WfcKeysBorder),
    ("wfc", "activity", ColorSlot::WfcActivity),
    ("wfc", "activitybor", ColorSlot::WfcActivityBorder),
    ("wfc", "name", ColorSlot::WfcName),
    ("wfc", "line", ColorSlot::WfcLine),
];

/// Two-word colour statements that Maximus 3.0 accepted but later versions ignore.
const OBSOLETE: &str = "menu:name menu:highlight menu:text hotflash:bar hotflash:more hotflash:clear \
    file:name file:size file:date file:desc file:find file:offline file:new message:from \
    message:fromtxt message:to message:totxt message:subj message:subjtxt message:attrib \
    message:date message:address message:locus message:body message:quote message:kludge \
    fsr:msgnum fsr:msglinks fsr:attribute fsr:msginfo fsr:date fsr:address fsr:static fsr:border";

const COLOR_NAMES: [(&str, u8); 18] = [
    ("black", 0),
    ("blue", 1),
    ("green", 2),
    ("cyan", 3),
    ("red", 4),
    ("magenta", 5),
    ("brown", 6),
    ("grey", 7),
    ("gray", 7),
    ("darkgrey", 8),
    ("darkgray", 8),
    ("lightblue", 9),
    ("lightgreen", 10),
    ("lightcyan", 11),
    ("lightred", 12),
    ("lightmagenta", 13),
    ("yellow", 14),
    ("white", 15),
];

impl ColorSlot {
    /// Returns the slot for a two-word `colors.ctl` name, ignoring ASCII case.
    pub fn from_words(group: &str, item: &str) -> Option<Self> {
        SLOTS
            .iter()
            .find(|(slot_group, slot_item, _)| {
                slot_group.eq_ignore_ascii_case(group) && slot_item.eq_ignore_ascii_case(item)
            })
            .map(|&(_, _, slot)| slot)
    }

    /// Returns every slot in `colors.ctl` order.
    pub fn all() -> impl Iterator<Item = Self> {
        SLOTS.iter().map(|&(_, _, slot)| slot)
    }
}

/// Converts a colour phrase such as `Blinking black on white` into a PC text attribute.
///
/// Words are read left to right, as Maximus SILT does: a colour name sets the foreground nibble,
/// `on <colour>` sets the background (low three bits only), and `blink`/`blinking` sets bit 7.
///
/// # Errors
///
/// Returns the first word that is not a colour name.
pub fn parse_attribute<'a>(words: impl IntoIterator<Item = &'a str>) -> Result<u8, String> {
    let mut attribute = 0_u8;
    let mut words = words.into_iter();
    while let Some(word) = words.next() {
        if word.eq_ignore_ascii_case("blink") || word.eq_ignore_ascii_case("blinking") {
            attribute |= 0x80;
        } else if word.eq_ignore_ascii_case("on") {
            if let Some(background) = words.next() {
                attribute = (attribute & !0x70) | ((color_value(background)? & 0x07) << 4);
            }
        } else {
            attribute = (attribute & !0x0f) | color_value(word)?;
        }
    }
    Ok(attribute)
}

fn color_value(name: &str) -> Result<u8, String> {
    COLOR_NAMES
        .iter()
        .find(|(color, _)| color.eq_ignore_ascii_case(name))
        .map(|&(_, value)| value)
        .ok_or_else(|| name.to_owned())
}

/// Attributes defined in the `Colors` section.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ColorDefinitions {
    /// Slots defined, in file order. A slot defined twice keeps its last value.
    pub attributes: Vec<(ColorSlot, u8)>,
    /// Extended styles, present only for explicitly extended slots.
    pub styles: Vec<(ColorSlot, Style)>,
    /// Warnings for obsolete or unknown statements.
    pub diagnostics: Vec<Diagnostic>,
}

impl ColorDefinitions {
    /// Parses every `Colors` section.
    ///
    /// # Errors
    ///
    /// Returns a located error for an unknown colour name.
    pub fn parse(config: &SystemConfig) -> Result<Self, Diagnostic> {
        let mut definitions = Self::default();
        for item in &config.items {
            let ConfigItem::Section(section) = item else {
                continue;
            };
            if section.kind != SectionKind::Colors {
                continue;
            }
            for directive in &section.directives {
                let group = directive.keyword.text.as_str();
                let item = directive
                    .arguments
                    .first()
                    .map_or("", |token| token.text.as_str());
                let location = &directive.keyword.location;
                let Some(slot) = ColorSlot::from_words(group, item) else {
                    let key = format!(
                        "{}:{}",
                        group.to_ascii_lowercase(),
                        item.to_ascii_lowercase()
                    );
                    let message = if OBSOLETE.split_ascii_whitespace().any(|name| name == key) {
                        format!("colour statement `{group} {item}` is obsolete and ignored")
                    } else {
                        format!("unknown colour statement `{group} {item}`")
                    };
                    definitions.diagnostics.push(Diagnostic {
                        location: location.clone(),
                        severity: Severity::Warning,
                        message,
                    });
                    continue;
                };
                let mut words = directive
                    .arguments
                    .iter()
                    .skip(1)
                    .map(|token| token.text.as_str())
                    .peekable();
                definitions.styles.retain(|(existing, _)| *existing != slot);
                let attribute = if words
                    .peek()
                    .is_some_and(|word| word.eq_ignore_ascii_case("v4color"))
                {
                    words.next();
                    let (Some(foreground), Some(background), None) =
                        (words.next(), words.next(), words.next())
                    else {
                        return Err(Diagnostic::error(
                            location.clone(),
                            "v4color expects exactly two colours",
                        ));
                    };
                    let style = Style::parse_extended(foreground, background).ok_or_else(|| {
                        Diagnostic::error(
                            location.clone(),
                            "v4color expects idx:NN or rgb:RRGGBB colours",
                        )
                    })?;
                    definitions.styles.push((slot, style));
                    style.to_attribute(false).dos_byte()
                } else {
                    parse_attribute(words).map_err(|word| {
                        Diagnostic::error(location.clone(), format!("invalid colour `{word}`"))
                    })?
                };
                definitions
                    .attributes
                    .retain(|(existing, _)| *existing != slot);
                definitions.attributes.push((slot, attribute));
            }
        }
        Ok(definitions)
    }

    /// Returns the attribute for a slot, if the file defines it.
    pub fn get(&self, slot: ColorSlot) -> Option<u8> {
        self.attributes
            .iter()
            .find(|(defined, _)| *defined == slot)
            .map(|&(_, attribute)| attribute)
    }

    /// Returns a slot in the full colour model.
    pub fn style(&self, slot: ColorSlot) -> Option<Style> {
        self.styles
            .iter()
            .find(|(defined, _)| *defined == slot)
            .map(|&(_, style)| style)
            .or_else(|| {
                self.get(slot)
                    .map(|attribute| Style::from(Attribute::from_dos(attribute)))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::parse_attribute;

    #[test]
    fn builds_attributes_like_silt() {
        assert_eq!(parse_attribute(["Black", "on", "white"]), Ok(0x70));
        assert_eq!(
            parse_attribute(["Blinking", "black", "on", "white"]),
            Ok(0xf0)
        );
        assert_eq!(parse_attribute(["Yellow"]), Ok(0x0e));
        assert_eq!(parse_attribute(["white", "on", "lightblue"]), Ok(0x1f));
        assert_eq!(parse_attribute(["Purple"]), Err("Purple".to_owned()));
    }
}
