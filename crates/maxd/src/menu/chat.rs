use anyhow::Result;
use max_display::language::{Param, StringId};
use tokio::io::{AsyncRead, AsyncWrite};

use super::message_reader::safe_line;
use crate::{
    chat::Activity,
    login::{Login, LoginIo},
};

pub(super) async fn who_is_on<R, W>(login: &Login, io: &mut LoginIo<R, W>) -> Result<()>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    let displays = &login.displays;
    io.prompt(displays, StringId::WhoHeading, &[], b"\r\nWho's on\r\n")
        .await?;
    for caller in login.chat.visible() {
        let (id, fallback) = match caller.activity {
            Activity::Menu => (StringId::ChatActivityMenu, b"At a menu".as_slice()),
            Activity::Messages => (StringId::ChatActivityMessages, b"Message area".as_slice()),
            Activity::Files => (StringId::ChatActivityFiles, b"File area".as_slice()),
            Activity::Transfer => (
                StringId::ChatActivityTransfer,
                b"SSH file transfer".as_slice(),
            ),
        };
        let activity = displays.plain_text(id, &[], fallback, io.language)?;
        let (id, fallback) = if caller.available {
            (StringId::ChatAvailable, b"Available".as_slice())
        } else {
            (StringId::ChatUnavailable, b"Unavailable".as_slice())
        };
        let availability = displays.plain_text(id, &[], fallback, io.language)?;
        io.prompt(
            displays,
            StringId::WhoRow,
            &[
                Param::UInt(u64::from(caller.node)),
                Param::Text(&safe_line(&caller.name)),
                Param::Text(&activity),
                Param::Text(&availability),
            ],
            b"Node %lu: %s | %s | %s\r\n",
        )
        .await?;
    }
    Ok(())
}
