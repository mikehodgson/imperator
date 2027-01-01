//! Maximus `%` codes in protocol command lines, log and control file names.

use std::collections::BTreeMap;

/// Values for the Maximus `%` codes a protocol command line may use.
///
/// The transfer-related codes have named fields. Session codes such as `%n` (user name)
/// can be supplied through [`other`](Self::other); any code without a value expands to
/// nothing, as in Maximus.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommandValues {
    /// Task (node) number: `%K` in two hex digits, `%k` in decimal.
    pub task: u8,
    /// `%P` and `%p`: the handle of the connection's socket. The runner sets this.
    pub handle: String,
    /// `%v` (and `%V` without its trailing separator): the upload directory.
    pub upload_path: String,
    /// `%F` (and `%Q` without its trailing separator): the download directory.
    pub download_path: String,
    /// `%m` and `%z`: the first file in the transfer list.
    pub first_file: String,
    /// `%t`: minutes left in the call.
    pub time_left: u32,
    /// `%b` and `%W`: the connection speed reported to programs.
    pub speed: u32,
    /// Values for any other code.
    pub other: BTreeMap<char, String>,
}

impl CommandValues {
    fn lookup(&self, code: char) -> String {
        match code {
            'K' => format!("{:02x}", self.task),
            'k' => self.task.to_string(),
            'P' | 'p' => self.handle.clone(),
            'v' => self.upload_path.clone(),
            'V' => without_trailing_separator(&self.upload_path),
            'F' => self.download_path.clone(),
            'Q' => without_trailing_separator(&self.download_path),
            'm' | 'z' => self.first_file.clone(),
            't' => self.time_left.to_string(),
            'b' | 'W' => self.speed.to_string(),
            '%' => "%".to_owned(),
            _ => self.other.get(&code).cloned().unwrap_or_default(),
        }
    }
}

/// Maximus drops the last character of these paths when they are longer than three characters.
fn without_trailing_separator(path: &str) -> String {
    if path.chars().count() > 3 && path.ends_with(['/', '\\']) {
        path[..path.len() - 1].to_owned()
    } else {
        path.to_owned()
    }
}

/// Expands every `%` code in `template`. A lone `%` at the end ends the expansion.
pub fn expand(template: &str, values: &CommandValues) -> String {
    expand_door(template, values, None)
}

/// Expands legacy codes and the optional Imperator `%{dropfile}` argument.
pub fn expand_door(template: &str, values: &CommandValues, dropfile: Option<&str>) -> String {
    let mut out = String::with_capacity(template.len());
    let mut chars = template.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        if let Some((path, rest)) = dropfile.zip(chars.as_str().strip_prefix("{dropfile}")) {
            out.push_str(path);
            chars = rest.chars();
        } else if let Some(code) = chars.next() {
            out.push_str(&values.lookup(code));
        }
    }
    out
}

/// Formats one `DownloadString`/`UploadString` control line.
///
/// Maximus uses these as C `printf` formats with the file name as the only argument: `%s` is the
/// name and `%%` is a percent sign. Anything else is copied as written.
pub fn control_line(template: &str, file: &str) -> String {
    let mut out = String::with_capacity(template.len() + file.len());
    let mut chars = template.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, chars.peek()) {
            ('%', Some('s')) => {
                chars.next();
                out.push_str(file);
            }
            ('%', Some('%')) => {
                chars.next();
                out.push('%');
            }
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{CommandValues, control_line, expand};

    #[test]
    fn expands_transfer_codes() {
        let mut values = CommandValues {
            task: 10,
            handle: "1234".to_owned(),
            upload_path: "C:\\Max\\Up\\".to_owned(),
            download_path: "/srv/files/".to_owned(),
            first_file: "/srv/files/a.zip".to_owned(),
            time_left: 42,
            speed: 115_200,
            ..CommandValues::default()
        };
        values.other.insert('n', "Mike Hodgson".to_owned());
        assert_eq!(
            expand("sexyz %P sz @%Ksexyz.lst %k %%", &values),
            "sexyz 1234 sz @0asexyz.lst 10 %"
        );
        assert_eq!(
            expand("%v|%V|%F|%Q|%m|%z", &values),
            "C:\\Max\\Up\\|C:\\Max\\Up|/srv/files/|/srv/files|/srv/files/a.zip|/srv/files/a.zip"
        );
        assert_eq!(
            expand("%t %b %W %n %Y end%", &values),
            "42 115200 115200 Mike Hodgson  end"
        );
        values.upload_path = "C:\\".to_owned();
        assert_eq!(expand("%V", &values), "C:\\");
    }

    #[test]
    fn control_lines_follow_printf() {
        assert_eq!(
            control_line("Send %s 100%% %d", "a b.zip"),
            "Send a b.zip 100% %d"
        );
        assert_eq!(control_line("", "x"), "");
    }

    #[test]
    fn door_path_and_caller_values_do_not_reexpand() {
        let mut values = CommandValues {
            task: 10,
            ..CommandValues::default()
        };
        values.other.insert('n', "Ada %K Lovelace".into());
        assert_eq!(
            super::expand_door(
                "%n|%K|%k|%e|%%{dropfile}|%{dropfile}",
                &values,
                Some("C:\\Door Files\\%n")
            ),
            "Ada %K Lovelace|0a|10||%{dropfile}|C:\\Door Files\\%n"
        );
    }
}
