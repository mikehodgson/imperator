//! ANSI art SGR translation into the session colour model.

use max_term::{Colour, Rgb, Style, TerminalEncoder, VideoMode};

const DEFAULT: Style = Style::new(Colour::Classic(7), Colour::Classic(0));

pub(crate) struct Sgr {
    style: Style,
    bright: bool,
}

impl Default for Sgr {
    fn default() -> Self {
        Self {
            style: DEFAULT,
            bright: false,
        }
    }
}

impl Sgr {
    pub(crate) fn apply(
        &mut self,
        params: &[u8],
        encoder: &mut TerminalEncoder,
        out: &mut Vec<u8>,
    ) {
        let Ok(params) = std::str::from_utf8(params) else {
            tracing::warn!("invalid ANSI SGR parameters");
            return;
        };
        let mut params = params.split(';');
        while let Some(param) = params.next() {
            if let Some((target, values)) = param.split_once(':') {
                let mut values = values.split(':');
                let form = values.next().unwrap_or("");
                let mut components: Vec<_> = values.collect();
                if form == "2" && components.len() == 4 {
                    components.remove(0); // Optional colour-space ID.
                }
                self.extended(target, form, components.into_iter());
                continue;
            }
            match param {
                "" | "0" => {
                    *self = Self::default();
                    if encoder.mode() == VideoMode::Ansi {
                        out.extend_from_slice(b"\x1b[0m");
                    }
                    encoder.reset_attribute();
                }
                "1" => self.bright = true,
                "22" => self.bright = false,
                "5" | "6" => self.style.blink = true,
                "25" => self.style.blink = false,
                "38" | "48" => {
                    let form = params.next().unwrap_or("");
                    match form {
                        "2" => self.extended(param, form, params.by_ref().take(3)),
                        "5" => self.extended(param, form, params.by_ref().take(1)),
                        _ => {
                            tracing::warn!(form, "unsupported ANSI extended colour form");
                            break;
                        }
                    }
                }
                "39" => self.style.foreground = DEFAULT.foreground,
                "49" => self.style.background = DEFAULT.background,
                plain => match plain.parse::<u8>() {
                    Ok(code @ 30..=37) => self.style.foreground = classic(code - 30),
                    Ok(code @ 40..=47) => self.style.background = classic(code - 40),
                    Ok(code @ 90..=97) => self.style.foreground = classic(code - 90 + 8),
                    Ok(code @ 100..=107) => self.style.background = classic(code - 100 + 8),
                    Ok(code) if encoder.mode() == VideoMode::Ansi => {
                        out.extend_from_slice(format!("\x1b[{code}m").as_bytes());
                    }
                    _ => {}
                },
            }
        }
        let mut style = self.style;
        if self.bright
            && let Colour::Classic(index) = style.foreground
        {
            style.foreground = Colour::Classic(index | 8);
        }
        out.extend(encoder.set_style(style));
    }

    fn extended<'a>(&mut self, target: &str, form: &str, parts: impl Iterator<Item = &'a str>) {
        let parts = parts.map(str::parse::<u8>).collect::<Result<Vec<_>, _>>();
        let colour = match (form, parts.as_deref()) {
            ("5", Ok([index])) => Colour::Indexed(*index),
            ("2", Ok([r, g, b])) => Colour::Rgb(Rgb::new(*r, *g, *b)),
            _ => {
                tracing::warn!(target, form, "invalid ANSI extended colour parameters");
                return;
            }
        };
        match target {
            "38" => self.style.foreground = colour,
            "48" => self.style.background = colour,
            _ => tracing::warn!(target, "unsupported ANSI extended colour target"),
        }
    }
}

fn classic(index: u8) -> Colour {
    Colour::Classic(Colour::Indexed(index).to_classic())
}
