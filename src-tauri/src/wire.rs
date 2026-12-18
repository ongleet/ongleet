//! Private desktop wire format. Public CLI framing remains independent.
use crate::system::{ControlConnection, ControlEndpoint, SystemServices};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{Read, Write};

pub type Stream = Box<dyn ControlConnection>;
pub const MAX_IN_FLIGHT: usize = 64;
pub const VERSION: u32 = 1;
// Binary terminal records keep the outer desktop length prefix. The route
// is the unique connect call in this connection, replaced on each attach.
pub const TERMINAL_VERSION: u64 = 2;
const DATA: &[u8; 4] = b"\0VT2";
const DATA_HEADER: usize = 20;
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
    #[serde(skip)]
    TerminalData(u64, u64, Vec<u8>),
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
    if let Frame::TerminalData(route, seq, data) = frame {
        if *route == 0
            || *seq == 0
            || data.is_empty()
            || data.len() > crate::terminal_session::CHUNK
        {
            return Err("Invalid binary terminal record".into());
        }
        let len = DATA_HEADER + data.len();
        let mut bytes = Vec::with_capacity(len + 4);
        bytes.extend_from_slice(&(len as u32).to_be_bytes());
        bytes.extend_from_slice(DATA);
        bytes.extend_from_slice(&route.to_be_bytes());
        bytes.extend_from_slice(&seq.to_be_bytes());
        bytes.extend_from_slice(data);
        return Ok(bytes);
    }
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
    // Check binary lengths before allocating the body.
    let mut tag = [0; 4];
    let prefix = len.min(tag.len());
    stream
        .read_exact(&mut tag[..prefix])
        .map_err(|e| e.to_string())?;
    if &tag == DATA {
        if len <= DATA_HEADER || len > DATA_HEADER + crate::terminal_session::CHUNK {
            return Err("Invalid binary terminal length".into());
        }
        let mut number = || {
            let mut field = [0; 8];
            stream.read_exact(&mut field).map_err(|e| e.to_string())?;
            let n = u64::from_be_bytes(field);
            if n == 0 {
                return Err("Invalid terminal sequence".to_owned());
            }
            Ok(n)
        };
        let route = number()?;
        let seq = number()?;
        let mut data = vec![0; len - DATA_HEADER];
        stream.read_exact(&mut data).map_err(|e| e.to_string())?;
        return Ok(Frame::TerminalData(route, seq, data));
    }
    let mut bytes = vec![0; len];
    bytes[..prefix].copy_from_slice(&tag[..prefix]);
    stream
        .read_exact(&mut bytes[prefix..])
        .map_err(|e| e.to_string())?;
    serde_json::from_slice(&bytes).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn terminal_frames_are_bounded_and_can_mix_with_json() {
        let data = vec![255; crate::terminal_session::CHUNK];
        let mut bytes = encode(&Frame::TerminalData(7, 11, data.clone())).unwrap();
        assert_eq!(bytes.len(), data.len() + 24);
        assert!(
            bytes.len()
                < encode(&Frame::Output(
                    7,
                    serde_json::json!({"type":"data","seq":11,"bytes":data})
                ))
                .unwrap()
                .len()
        );
        assert!(read(&mut &bytes[..bytes.len() - 1]).is_err());
        send(&mut bytes, &Frame::Show).unwrap();
        let mut stream = &bytes[..];
        assert!(matches!(read(&mut stream),Ok(Frame::TerminalData(7,11,d)) if d==data));
        assert!(matches!(read(&mut stream), Ok(Frame::Show)));
        bytes[8..16].fill(0);
        assert!(read(&mut &bytes[..]).is_err());
        bytes[..4].copy_from_slice(&((DATA_HEADER + data.len() + 1) as u32).to_be_bytes());
        assert!(read(&mut &bytes[..8]).unwrap_err().contains("length"));
        assert!(encode(&Frame::TerminalData(1, 1, vec![])).is_err());
    }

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
