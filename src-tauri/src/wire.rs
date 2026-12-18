//! Private desktop wire format. Public CLI framing remains independent.
use crate::system::{ControlConnection, ControlEndpoint, SystemServices};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{Read, Write};

pub type Stream = Box<dyn ControlConnection>;
pub const MAX_IN_FLIGHT: usize = 64;
pub const VERSION: u32 = 1;
const LIMIT: usize = 32 * 1024 * 1024;
pub fn endpoint(
    system: &SystemServices,
    directory: &std::path::Path,
) -> Result<ControlEndpoint, String> {
    system
        .paths
        .control_endpoint(&directory.join(".desktop-ipc"))
}

#[derive(Serialize, Deserialize, Debug)]
pub enum Frame {
    Hello(u32, u32),
    Attach(u32),
    Activate(u32),
    Accepted(u32),
    Busy,
    Retry,
    Call(u64, String, Value),
    Reply(u64, Result<Value, Value>),
    Event(String, Value),
    Output(u64, Value),
    Show,
    Exit,
}
// Bound serialization itself, including JSON escaping and byte arrays.
struct Buffer(Vec<u8>);
impl Write for Buffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() > LIMIT + 4 - self.0.len() {
            return Err(std::io::Error::other("Desktop frame exceeds 32 MiB"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
pub fn encode(frame: &Frame) -> Result<Vec<u8>, String> {
    let mut buffer = Buffer(vec![0; 4]);
    serde_json::to_writer(&mut buffer, frame).map_err(|e| e.to_string())?;
    let mut bytes = buffer.0;
    let len = bytes.len() - 4;
    bytes[..4].copy_from_slice(&(len as u32).to_be_bytes());
    Ok(bytes)
}
pub fn send(stream: &mut impl Write, frame: &Frame) -> Result<(), String> {
    stream.write_all(&encode(frame)?).map_err(|e| e.to_string())
}
pub fn read(stream: &mut impl Read) -> Result<Frame, String> {
    let mut header = [0; 4];
    stream.read_exact(&mut header).map_err(|e| e.to_string())?;
    let len = u32::from_be_bytes(header) as usize;
    if len == 0 || len > LIMIT {
        return Err("Invalid desktop frame length".into());
    }
    let mut bytes = vec![0; len];
    stream.read_exact(&mut bytes).map_err(|e| e.to_string())?;
    serde_json::from_slice(&bytes).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn framing() {
        let mut bytes = encode(&Frame::Hello(VERSION, 42)).unwrap();
        send(&mut bytes, &Frame::Show).unwrap();
        let mut input = &bytes[..];
        assert!(matches!(read(&mut input), Ok(Frame::Hello(VERSION, 42))));
        assert!(matches!(read(&mut input), Ok(Frame::Show)));
        assert!(read(&mut input).is_err());
        for size in [0, LIMIT as u32 + 1, u32::MAX] {
            assert!(read(&mut &size.to_be_bytes()[..])
                .unwrap_err()
                .contains("length"));
        }
        assert!(read(&mut &bytes[..6]).is_err());
    }
}

#[cfg(test)]
mod native {
    use super::*;
    use std::time::Duration;
    #[test]
    fn desktop_endpoint_is_private_duplex_and_separate_from_cli() {
        let system = crate::system::services();
        let directory = std::env::temp_dir().join(format!("ongleet-ipc-{}", std::process::id()));
        let endpoint = endpoint(&system, &directory).unwrap();
        let transport = system.transport;
        let listener = transport.listen(&endpoint).unwrap();
        let cli = system.paths.control_endpoint(&directory).unwrap();
        assert!(transport.connect(&cli).is_err());
        let mut client = transport.connect(&endpoint).unwrap();
        client.verify_owner().unwrap();
        let mut server = listener.accept().unwrap();
        server.verify_owner().unwrap();
        let mut writer = server.writer().unwrap();
        client.read_timeout(Duration::from_secs(2)).unwrap();
        server.read_timeout(Duration::from_secs(2)).unwrap();
        send(&mut client, &Frame::Hello(VERSION + 1, 42)).unwrap();
        assert!(!matches!(
            read(&mut server).unwrap(),
            Frame::Hello(VERSION, _)
        ));
        send(&mut writer, &Frame::Busy).unwrap();
        assert!(matches!(read(&mut client), Ok(Frame::Busy)));
        drop(client);
        assert!(read(&mut server).is_err());
    }
}
