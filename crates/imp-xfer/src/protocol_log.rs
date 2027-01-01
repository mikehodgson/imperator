//! Reading a protocol's DSZ-style transfer log.

use imp_config::{ExternalProtocol, ProtocolType};

/// Which way files move.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Direction {
    /// From the BBS to the caller.
    Download,
    /// From the caller to the BBS.
    Upload,
}

/// A file the protocol's log reports as transferred.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoggedFile {
    /// Direction the log reports.
    pub direction: Direction,
    /// File name from the log. Uploads keep only the final component.
    pub name: String,
    /// Description from `DescriptWord` onwards, when configured and present.
    pub description: Option<String>,
}

/// Lists the files a protocol log reports, following Maximus's rules.
///
/// A line counts when it contains the direction's keyword anywhere (a missing keyword
/// matches every line). For `Type Bi` protocols, whichever keyword appears first decides the
/// direction; otherwise only the requested direction's keyword is looked for. Words are then
/// counted from the start of the keyword: `FilenameWord` 0 is the keyword itself, and
/// `DescriptWord` 1 is the keyword (0 means no description).
pub fn parse_log(protocol: &ExternalProtocol, requested: Direction, log: &str) -> Vec<LoggedFile> {
    let download_key = protocol.download_keyword.as_deref().unwrap_or_default();
    let upload_key = protocol.upload_keyword.as_deref().unwrap_or_default();
    let bidirectional = protocol.has_type(ProtocolType::Bidirectional);
    let name_word = usize::from(protocol.filename_word.unwrap_or(0));
    let description_word = protocol.description_word.map_or(0, usize::from);

    let mut files = Vec::new();
    for line in log.lines() {
        let download_at = line.find(download_key);
        let upload_at = line.find(upload_key);
        let (direction, start) = if bidirectional {
            match (download_at, upload_at) {
                (_, Some(up)) if download_at.is_none_or(|down| up < down) => {
                    (Direction::Upload, up)
                }
                (Some(down), _) => (Direction::Download, down),
                _ => continue,
            }
        } else {
            let found = match requested {
                Direction::Download => download_at,
                Direction::Upload => upload_at,
            };
            let Some(start) = found else {
                continue;
            };
            (requested, start)
        };
        let rest = &line[start..];
        let Some(name) = rest.split_ascii_whitespace().nth(name_word) else {
            continue;
        };
        let name = match direction {
            Direction::Upload => base_name(name).to_owned(),
            Direction::Download => name.to_owned(),
        };
        let description = (description_word > 0)
            .then(|| words_from(rest, description_word - 1))
            .flatten();
        files.push(LoggedFile {
            direction,
            name,
            description,
        });
    }
    files
}

/// The final component of a DOS or Unix path.
pub(crate) fn base_name(path: &str) -> &str {
    path.rsplit(['/', '\\', ':']).next().unwrap_or(path)
}

/// The text from the `index`th word (0-based) to the end of the line.
fn words_from(text: &str, index: usize) -> Option<String> {
    let mut rest = text;
    for _ in 0..index {
        rest = rest.trim_start_matches([' ', '\t']);
        let end = rest.find([' ', '\t'])?;
        rest = &rest[end..];
    }
    let rest = rest.trim();
    (!rest.is_empty()).then(|| rest.to_owned())
}

#[cfg(test)]
mod tests {
    use imp_config::{ExternalProtocol, ProtocolType, SourceLocation};

    use super::{Direction, LoggedFile, parse_log};

    fn protocol(types: Vec<ProtocolType>, word: u16, description: u16) -> ExternalProtocol {
        ExternalProtocol {
            name: "Test".to_owned(),
            types,
            log_file: None,
            control_file: None,
            download_command: None,
            upload_command: None,
            download_string: None,
            upload_string: None,
            download_keyword: Some("z".to_owned()),
            upload_keyword: Some("Z".to_owned()),
            filename_word: Some(word),
            description_word: Some(description),
            location: SourceLocation {
                file: "protocol.ctl".into(),
                line: 1,
                column: 1,
            },
        }
    }

    fn logged(direction: Direction, name: &str, description: Option<&str>) -> LoggedFile {
        LoggedFile {
            direction,
            name: name.to_owned(),
            description: description.map(str::to_owned),
        }
    }

    const LOG: &str = "z  46532 38400 bps 3870 cps 0 errors 0 1024 /srv/files/a.zip -1\n\
        Z   1000 38400 bps 3870 cps 0 errors 0 1024 C:\\Max\\Up\\B.TXT -1\n\
        E   1000 38400 bps 3870 cps 3 errors 0 1024 broken.zip -1\n";

    #[test]
    fn reads_the_requested_direction() {
        let sexyz = protocol(vec![ProtocolType::Batch], 10, 0);
        assert_eq!(
            parse_log(&sexyz, Direction::Download, LOG),
            [logged(Direction::Download, "/srv/files/a.zip", None)]
        );
        assert_eq!(
            parse_log(&sexyz, Direction::Upload, LOG),
            [logged(Direction::Upload, "B.TXT", None)]
        );
    }

    #[test]
    fn bidirectional_uses_the_first_keyword_and_descriptions() {
        let bi = protocol(vec![ProtocolType::Bidirectional], 1, 3);
        let log = "Zsent up.zip  An  uploaded file \nxx zgot down.zip\nnothing here\n";
        assert_eq!(
            parse_log(&bi, Direction::Download, log),
            [
                logged(Direction::Upload, "up.zip", Some("An  uploaded file")),
                logged(Direction::Download, "down.zip", None),
            ]
        );
    }

    #[test]
    fn missing_keyword_matches_every_line() {
        let mut any = protocol(vec![], 1, 0);
        any.download_keyword = None;
        assert_eq!(
            parse_log(&any, Direction::Download, "sent a.zip\none\n"),
            [logged(Direction::Download, "a.zip", None)]
        );
    }
}
