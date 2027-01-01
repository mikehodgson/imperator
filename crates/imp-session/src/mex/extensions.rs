//! Imperator-only colour and terminal capability imports.

use imp_mex::{HostCall, VmError};
use imp_term::{Capabilities, Colour, ColourDepth, Rgb, Style, VideoMode};

use super::{
    arguments::Arguments,
    terminal::{Terminal, TerminalIntrinsics},
};

/// Dispatches an Imperator extension using negotiated capabilities and normal output routing.
///
/// # Errors
///
/// Returns an error on invalid colours, argument forms, deadlines or terminal failures.
pub fn invoke<T: Terminal>(
    name: &str,
    call: &mut HostCall<'_, '_>,
    caps: &Capabilities,
    terminal: &mut TerminalIntrinsics<T>,
) -> Result<bool, VmError> {
    let style = match name {
        "v4_colour_depth" => {
            call.return_word(if caps.video_mode() == VideoMode::Tty {
                0
            } else {
                match caps.colour_depth {
                    ColourDepth::Classic16 => 4,
                    ColourDepth::Indexed256 => 8,
                    ColourDepth::TrueColor => 24,
                }
            });
            return Ok(true);
        }
        "v4_term_capabilities" => {
            let mut mask = 0u32;
            for (bit, present) in [
                (0, caps.video_mode() != VideoMode::Tty),
                (1, caps.rip.is_some()),
                (2, caps.utf8 == Some(true)),
                (3, caps.font_selection),
                (4, caps.window_title),
                (5, caps.hyperlinks),
                (6, caps.bracketed_paste),
                (7, caps.ansi_music),
            ] {
                mask |= u32::from(present) << bit;
            }
            call.return_dword(mask);
            return Ok(true);
        }
        "v4_colour_indexed" => {
            let foreground = u8::try_from(call.word()?).map_err(|_| invalid_colour())?;
            let background = u8::try_from(call.word()?).map_err(|_| invalid_colour())?;
            Style::new(Colour::Indexed(foreground), Colour::Indexed(background))
        }
        "v4_colour_rgb" => Style::new(rgb(call.dword()?)?, rgb(call.dword()?)?),
        "v4_colour_reset" => Style::new(Colour::Classic(7), Colour::Classic(0)),
        _ => return Ok(false),
    };
    terminal.output(call, style.extension_bytes())?;
    call.return_word(0);
    Ok(true)
}

fn invalid_colour() -> VmError {
    VmError::Host("MEX colour is outside its declared range".to_owned())
}

fn rgb(value: u32) -> Result<Colour, VmError> {
    let [high, r, g, b] = value.to_be_bytes();
    if high != 0 {
        return Err(invalid_colour());
    }
    Ok(Colour::Rgb(Rgb::new(r, g, b)))
}
