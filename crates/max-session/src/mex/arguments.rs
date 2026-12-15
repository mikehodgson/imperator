use max_mex::{Argument, HostCall, Reference, VmError};

pub(super) trait Arguments {
    fn byte(&mut self) -> Result<u8, VmError>;
    fn word(&mut self) -> Result<u16, VmError>;
    fn dword(&mut self) -> Result<u32, VmError>;
    fn bytes(&mut self) -> Result<Vec<u8>, VmError>;
    fn reference(&mut self) -> Result<Reference, VmError>;
}

impl Arguments for HostCall<'_, '_> {
    fn byte(&mut self) -> Result<u8, VmError> {
        match self.argument()? {
            Argument::Byte(value) => Ok(value),
            _ => Err(VmError::Arguments),
        }
    }

    fn word(&mut self) -> Result<u16, VmError> {
        match self.argument()? {
            Argument::Word(value) => Ok(value),
            _ => Err(VmError::Arguments),
        }
    }

    fn dword(&mut self) -> Result<u32, VmError> {
        match self.argument()? {
            Argument::Dword(value) => Ok(value),
            _ => Err(VmError::Arguments),
        }
    }

    fn bytes(&mut self) -> Result<Vec<u8>, VmError> {
        match self.argument()? {
            Argument::String(value) => Ok(value.to_vec()),
            Argument::Reference(target) => Ok(self.read_string(target, 0)?.to_vec()),
            _ => Err(VmError::Arguments),
        }
    }

    fn reference(&mut self) -> Result<Reference, VmError> {
        match self.argument()? {
            Argument::Reference(value) => Ok(value),
            _ => Err(VmError::Arguments),
        }
    }
}
