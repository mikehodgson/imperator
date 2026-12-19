use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use imp_display::compiler::{self, SourceKind};
use imp_paths::SysPath;

use crate::install::write_new;

macro_rules! displays {
    ($kind:ident; $($installed:literal $(=> $source:literal)?),+ $(,)?) => {
        &[$(($installed, displays!(@text $installed $($source)?), SourceKind::$kind)),+]
    };
    (@text $installed:literal $source:literal) => {
        include_bytes!(concat!("content/", $source))
    };
    (@text $installed:literal) => {
        include_bytes!(concat!("content/", $installed))
    };
}

const TEXT: &[(&str, &[u8], SourceKind)] = displays!(Mec;
    "Hlp/1stEdit.mec" => "Hlp/Bored.mec",
    "Hlp/Bored.mec",
    "Hlp/Change.mec",
    "Hlp/Contents.mec",
    "Hlp/Echo.mec",
    "Hlp/Editor.mec",
    "Hlp/FileHelp.mec" => "Hlp/Files.mec",
    "Hlp/Files.mec",
    "Hlp/FSED.mec" => "Hlp/MaxEd.mec",
    "Hlp/Locate.mec",
    "Hlp/Mail.mec",
    "Hlp/Main.mec",
    "Hlp/MaxEd.mec",
    "Hlp/MB_Help.mec",
    "Hlp/Msg.mec",
    "Hlp/OLR.mec",
    "Hlp/Rep_Edit.mec",
    "Misc/Active_2.mec",
    "Misc/Applic.mec" => "Misc/Application.mec",
    "Misc/Application.mec",
    "Misc/Attrib.mec",
    "Misc/Bad_Pwd.mec",
    "Misc/Bad_User.mec",
    "Misc/BadLogon.mec",
    "Misc/Barricad.mec",
    "Misc/Browse.mec",
    "Misc/Bul_Hdr.mec",
    "Misc/Bul_Next.mec",
    "Misc/Bulletin.mec",
    "Misc/Busy.mec",
    "Misc/ByeBye.mec",
    "Misc/CantEntr.mec",
    "Misc/ChatHelp.mec",
    "Misc/Chg_No.mec",
    "Misc/Chg_Sent.mec",
    "Misc/DayLimit.mec",
    "Misc/FFormat.mec",
    "Misc/HdrEntry.mec",
    "Misc/Leaving.mec",
    "Misc/Logo.mec",
    "Misc/MailChek.mec",
    "Misc/MsgEntry.mec",
    "Misc/MexInfo.mec",
    "Misc/NewUser1.mec",
    "Misc/NewUser2.mec",
    "Misc/NoMail.mec",
    "Misc/NoSpace.mec",
    "Misc/NotFound.mec",
    "Misc/NotIn.mec",
    "Misc/Num_M.mec",
    "Misc/OLR_Hdr.mec",
    "Misc/Quotes.mec",
    "Misc/Quotes_M.mec",
    "Misc/Return.mec",
    "Misc/Rookie.mec",
    "Misc/ShellBye.mec",
    "Misc/ShellHi.mec",
    "Misc/Tag_File.mec",
    "Misc/Tag_Msg.mec",
    "Misc/TimeWarn.mec",
    "Misc/TooSlow.mec",
    "Misc/UedHelp.mec",
    "Misc/Welcome.mec",
    "Misc/Why_Ansi.mec",
    "Misc/Why_FB.mec",
    "Misc/Why_FSED.mec",
    "Misc/Why_Hot.mec",
    "Misc/Why_HU.mec",
    "Misc/Why_PC.mec",
    "Misc/Why_Pvt.mec",
    "Misc/Why_RIP.mec",
    "Misc/XferBaud.mec",
    "Misc/XpDate.mec",
    "Misc/XpTime.mec",
    "Misc/YellReq.mec",
    "Rip/MailChek.mec" => "Misc/MailChek.mec",
);

const RIP: &[(&str, &[u8], SourceKind)] = displays!(Mer;
    "Hlp/Contents.mer",
    "Hlp/Main.mer",
    "Misc/Applic.mer" => "Misc/Application.mer",
    "Misc/Application.mer",
    "Misc/Bad_Pwd.mer",
    "Misc/BadLogon.mer",
    "Misc/Busy.mer",
    "Misc/ByeBye.mer",
    "Misc/DayLimit.mer",
    "Misc/Logo.mer",
    "Misc/NewUser1.mer",
    "Misc/NewUser2.mer",
    "Misc/NotFound.mer",
    "Misc/TimeWarn.mer",
    "Misc/Welcome.mer",
    "Rip/File.mer" => "Rip/Max_File.mer",
    "Rip/Lobby.mer",
    "Rip/Max_Main.mer" => "Rip/Lobby.mer",
    "Rip/Max_Msg.mer",
    "Rip/Max_File.mer",
    "Rip/Message.mer" => "Rip/Max_Msg.mer",
    "Rip/TestRip.mer",
);

pub(super) fn output_paths() -> impl Iterator<Item = PathBuf> {
    TEXT.iter().chain(RIP).flat_map(|(source, _, kind)| {
        let source = PathBuf::from(source);
        let mut paths = vec![
            source.clone(),
            source.with_extension(kind.output_extension()),
        ];
        if *kind == SourceKind::Mec {
            paths.push(source.with_extension("gbs"));
        }
        paths
    })
}

pub(super) fn install(directory: &Path) -> Result<()> {
    let paths = SysPath::new(directory)?;
    for (source, text, _) in TEXT.iter().chain(RIP) {
        write_new(&directory.join(source), text)?;
    }
    for (source, _, kind) in TEXT.iter().chain(RIP) {
        let source_path = directory.join(source);
        let bytes = compiler::compile(&paths, source, *kind)
            .with_context(|| format!("could not compile default display {source}"))?;
        write_new(&source_path.with_extension(kind.output_extension()), &bytes)?;
        if *kind == SourceKind::Mec {
            write_new(&source_path.with_extension("gbs"), &bytes)?;
        }
    }
    Ok(())
}
