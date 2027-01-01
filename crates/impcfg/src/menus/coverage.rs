//! Checks the menu tree against the configuration reference, so that every
//! documented setting has an editing path.

use imp_config::SectionKind;

use super::{Item, MAIN, Menu};
use crate::doors;
use crate::model::{Scope, Setting};

const REFERENCE: &str = include_str!("../../../../docs/v3-reference/config-keywords.md");

/// Imperator settings, documented in `docs/configuration.md`. They live in System.
const V4: &[&str] = &[
    "Listen Telnet",
    "Listen RLogin",
    "Listen SSH",
    "Nodes",
    "Admin Socket",
    "Door Profile",
    "Door Share",
    "Door Fossil",
    "SSH HostKey",
    "SSH EcdsaHostKey",
    "SSH Guest",
    "SSH AutoLogin",
    "RLogin AutoLogin",
    "Idle Timeout",
    "Ban Rate",
    "Ban RateWindow",
    "Ban Attempts",
    "Ban Window",
    "Ban Duration",
    "Ban Deny",
    "Ban Allow",
    "Proxy Allow",
    "Charset Default",
    "AreaFix",
    "Event Action",
    "Debug Log",
    "Path Database",
    "Path Remap",
];

/// Documented keywords (or keyword families) deliberately without a menu
/// item, and why.
const EXEMPT: &[(&str, &str)] = &[
    (
        "No Share",
        "accepted for Maximus compatibility; Imperator uses OS file locking",
    ),
    ("No FilesBBS Download", "not active in Maximus's parser"),
    (
        "MaxMsgSize Msg_Upload",
        "describes the value, not a subkeyword",
    ),
    ("Define", "not active in Maximus's parser"),
    ("Ratio", "not active in Maximus's parser"),
    ("UserList", "not active in Maximus's parser"),
    ("No Hogging", "Maximus ignores it; always active"),
];

fn walk(menu: &'static Menu, out: &mut Vec<(Option<SectionKind>, &'static Setting)>) {
    for (_, item) in menu.items {
        match item {
            Item::Menu(menu) => walk(menu, out),
            Item::Setting(scope, setting) => out.push((
                match scope {
                    Scope::System => None,
                    Scope::Section(kind) | Scope::Block(kind, _) => Some(*kind),
                },
                setting,
            )),
            Item::Records(records) | Item::Areas(records) => {
                out.extend(
                    records
                        .fields
                        .iter()
                        .map(|field| (Some(records.kind), field)),
                );
            }
            Item::Doors => out.extend(
                [&doors::PROFILE, &doors::SHARE, &doors::FOSSIL].map(|setting| (None, setting)),
            ),
            _ => {}
        }
    }
}

/// Whether `setting` edits `words` or a more specific form of them.
fn covers(setting: &Setting, words: &[String]) -> bool {
    setting
        .keyword
        .split(' ')
        .zip(words)
        .all(|(spellings, word)| {
            spellings
                .split('|')
                .any(|spelling| spelling.eq_ignore_ascii_case(word))
        })
}

/// The keyword words of a reference form such as `Log Mode <...>`, with
/// `A\|B` alternatives expanded.
fn forms(code: &str) -> Vec<Vec<String>> {
    let mut forms = vec![Vec::new()];
    for word in code.split(' ') {
        if word.starts_with(['<', '[']) {
            break;
        }
        let word = word.split('[').next().unwrap_or_default();
        let spellings: Vec<_> = word.split("\\|").collect();
        forms = forms
            .into_iter()
            .flat_map(|form: Vec<String>| {
                spellings.iter().map(move |spelling| {
                    let mut form = form.clone();
                    form.push((*spelling).to_owned());
                    form
                })
            })
            .collect();
    }
    forms
}

fn codes(text: &str) -> Vec<&str> {
    text.split('`').skip(1).step_by(2).collect()
}

/// Every documented keyword form with the scope it belongs to.
fn reference() -> Vec<(Option<SectionKind>, Vec<String>)> {
    let mut required = Vec::new();
    let mut scope = None;
    for line in REFERENCE.lines() {
        if let Some(heading) = line.strip_prefix("## ") {
            scope = match heading {
                "System" => Some(None),
                "Matrix and EchoMail" => Some(Some(SectionKind::Matrix)),
                "Session" => Some(Some(SectionKind::Session)),
                _ => None,
            };
            continue;
        }
        let Some(scope) = scope else { continue };
        let cells: Vec<_> = line.split(" | ").collect();
        if !line.starts_with("| `") || cells.len() < 2 {
            continue;
        }
        let families = codes(cells[0]);
        for family in &families {
            required.extend(forms(family).into_iter().map(|form| (scope, form)));
        }
        // A single-word family lists its subkeywords in the second column.
        if let [family] = families[..]
            && !family.contains(' ')
            && cells[1].starts_with('`')
        {
            let list = cells[1].split(". ").next().unwrap_or_default();
            for (index, part) in list.split('`').enumerate().skip(1).step_by(2) {
                let after_slash = list
                    .split('`')
                    .nth(index - 1)
                    .is_some_and(|before| before.ends_with('/'));
                if after_slash {
                    continue;
                }
                for form in forms(part) {
                    let mut words = vec![family.to_owned()];
                    words.extend(form);
                    required.push((scope, words));
                }
            }
        }
    }
    let catalog = REFERENCE
        .split("v3 Session parser recognizes:")
        .nth(1)
        .and_then(|text| text.split("The shipped").next())
        .unwrap_or_default();
    for name in codes(catalog) {
        required.push((
            Some(SectionKind::Session),
            vec!["Uses".to_owned(), name.to_owned()],
        ));
    }
    for keyword in V4 {
        required.push((None, forms(keyword).remove(0)));
    }
    required
}

#[test]
fn every_documented_setting_has_a_menu_item() {
    let mut settings = Vec::new();
    walk(&MAIN, &mut settings);
    let required = reference();
    assert!(required.len() > 150, "the reference was not parsed");
    let missing: Vec<_> = required
        .iter()
        .filter(|(_, words)| {
            let text = words.join(" ");
            !EXEMPT.iter().any(|(exempt, _)| {
                text.eq_ignore_ascii_case(exempt)
                    || text
                        .get(..=exempt.len())
                        .is_some_and(|head| head.eq_ignore_ascii_case(&format!("{exempt} ")))
            })
        })
        .filter(|(scope, words)| {
            !settings
                .iter()
                .any(|(kind, setting)| kind == scope && covers(setting, words))
        })
        .map(|(scope, words)| format!("{scope:?}: {}", words.join(" ")))
        .collect();
    assert!(
        missing.is_empty(),
        "no menu item for:\n{}",
        missing.join("\n")
    );
}
