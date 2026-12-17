use anyhow::Result;
use imp_display::language::{Param, StringId};
use imp_net::{BinaryMode, Control};
use imp_xfer::progress::Meter;
use tokio::io::{AsyncRead, AsyncWrite, BufReader};

use crate::login::LoginIo;
use crate::login_display::LoginDisplays;

pub(crate) struct Transfer<'a, R, W> {
    pub(crate) input: Meter<&'a mut BufReader<R>>,
    pub(crate) output: Meter<&'a mut W>,
    protocol: &'static str,
    complete: bool,
    _binary: Option<BinaryMode>,
}

impl<'a, R, W> Transfer<'a, R, W> {
    pub(crate) fn new(
        input: &'a mut BufReader<R>,
        output: &'a mut W,
        protocol: &'static str,
        binary: Option<BinaryMode>,
    ) -> Self {
        tracing::info!(protocol, "session transfer started");
        Self {
            input: Meter::new(input, protocol, "input"),
            output: Meter::new(output, protocol, "output"),
            protocol,
            complete: false,
            _binary: binary,
        }
    }

    pub(crate) fn finish<T, E>(
        mut self,
        result: std::result::Result<T, E>,
    ) -> std::result::Result<T, E> {
        tracing::info!(
            protocol = self.protocol,
            wire_read = self.input.bytes(),
            wire_written = self.output.bytes(),
            success = result.is_ok(),
            "session transfer ended"
        );
        self.complete = true;
        result
    }
}

impl<R, W> Drop for Transfer<'_, R, W> {
    fn drop(&mut self) {
        if !self.complete {
            tracing::info!(
                protocol = self.protocol,
                wire_read = self.input.bytes(),
                wire_written = self.output.bytes(),
                "session transfer interrupted"
            );
        }
    }
}

impl<R, W> LoginIo<R, W>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    pub(crate) async fn begin_transfer(
        &mut self,
        displays: &LoginDisplays,
        protocol: &'static str,
        id: StringId,
        params: &[Param<'_>],
        fallback: &[u8],
    ) -> Result<Transfer<'_, R, W>> {
        let binary = self.control.as_ref().map(Control::binary_mode);
        self.prompt(displays, id, params, fallback).await?;
        Ok(Transfer::new(
            self.keys.raw_input(),
            &mut self.writer,
            protocol,
            binary,
        ))
    }
}
