use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::protocol::{parse_packet, FramePacket, Packet, SyncedConfig};

pub const WS_ADDR: &str = "127.0.0.1:28766";
const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
const MAX_FRAME_LEN: usize = 65536;

pub struct SharedState {
    pub connected: bool,
    pub frame: FramePacket,
    pub config: SyncedConfig,
    pub last_activity: Instant,
    pub generation: u64,
}

impl Default for SharedState {
    fn default() -> Self {
        Self {
            connected: false,
            frame: FramePacket::default(),
            config: SyncedConfig::default(),
            last_activity: Instant::now() - Duration::from_secs(60),
            generation: 0,
        }
    }
}

pub fn spawn_ws_server(state: Arc<Mutex<SharedState>>) {
    thread::spawn(move || {
        let listener = match TcpListener::bind(WS_ADDR) {
            Ok(l) => l,
            Err(_) => return,
        };

        for incoming in listener.incoming() {
            let stream = match incoming {
                Ok(s) => s,
                Err(_) => continue,
            };
            let state_clone = Arc::clone(&state);
            thread::spawn(move || handle_client(stream, state_clone));
        }
    });
}

fn handle_client(stream: TcpStream, state: Arc<Mutex<SharedState>>) {
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

    let mut reader = BufReader::new(match stream.try_clone() {
        Ok(s) => s,
        Err(_) => return,
    });
    let mut writer = stream;

    if !perform_handshake(&mut reader, &mut writer) {
        return;
    }

    let my_gen = {
        let mut s = state.lock().unwrap();
        s.generation = s.generation.wrapping_add(1);
        s.connected = true;
        s.generation
    };

    loop {
        match read_ws_frame(&mut reader) {
            Ok(WsFrame::Binary(data)) => {
                if let Some(packet) = parse_packet(&data) {
                    let mut s = state.lock().unwrap();
                    if s.generation != my_gen {
                        break;
                    }
                    s.connected = true;
                    match packet {
                        Packet::Frame(frame) => {
                            s.frame = frame;
                            s.last_activity = Instant::now();
                        }
                        Packet::Config(cfg) => {
                            s.config = cfg;
                        }
                        Packet::Inactive => {
                            s.frame.active = false;
                        }
                    }
                }
            }
            Ok(WsFrame::Ping(payload)) => {
                let _ = write_ws_control_frame(&mut writer, 0x0A, &payload);
            }
            Ok(WsFrame::Close) => {
                let _ = write_ws_control_frame(&mut writer, 0x08, &[]);
                break;
            }
            Ok(WsFrame::Other) => {}
            Err(WsError::Timeout) => {
                let s = state.lock().unwrap();
                if s.generation != my_gen {
                    break;
                }
            }
            Err(WsError::Closed) => break,
        }
    }

    let mut s = state.lock().unwrap();
    if s.generation == my_gen {
        s.connected = false;
        s.frame.active = false;
    }
}

fn perform_handshake<R: BufRead, W: Write>(reader: &mut R, writer: &mut W) -> bool {
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
        return false;
    }
    if !request_line.starts_with("GET ") {
        let _ = writer.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n");
        return false;
    }
    if request_line.starts_with("GET /ping ") || request_line.starts_with("OPTIONS /ping ") {
        let mut drain = String::new();
        for _ in 0..32 {
            drain.clear();
            if reader.read_line(&mut drain).unwrap_or(0) == 0 || drain.trim().is_empty() {
                break;
            }
        }
        let _ = writer.write_all(
            b"HTTP/1.1 200 OK\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, OPTIONS\r\nContent-Type: text/plain\r\nContent-Length: 2\r\nConnection: close\r\n\r\nOK",
        );
        let _ = writer.flush();
        return false;
    }

    let mut ws_key: Option<String> = None;
    let mut origin: Option<String> = None;
    let mut line = String::new();

    for _ in 0..64 {
        line.clear();
        let n = match reader.read_line(&mut line) {
            Ok(n) => n,
            Err(_) => return false,
        };
        if n == 0 {
            return false;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some((name, value)) = trimmed.split_once(':') {
            let key_lower = name.trim().to_ascii_lowercase();
            let val = value.trim().to_string();
            if key_lower == "sec-websocket-key" {
                ws_key = Some(val);
            } else if key_lower == "origin" {
                origin = Some(val);
            }
        }
    }

    if let Some(orig) = origin {
        let allowed = orig.starts_with("chrome-extension://")
            || orig.starts_with("moz-extension://")
            || orig.starts_with("extension://");
        if !allowed {
            let _ = writer.write_all(b"HTTP/1.1 403 Forbidden\r\nConnection: close\r\n\r\n");
            return false;
        }
    }

    let key = match ws_key {
        Some(k) if !k.is_empty() => k,
        _ => {
            let _ = writer.write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n");
            return false;
        }
    };

    let accept = compute_ws_accept(&key);
    let response = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
        accept
    );
    writer.write_all(response.as_bytes()).is_ok() && writer.flush().is_ok()
}

#[derive(Debug, PartialEq, Eq)]
enum WsFrame {
    Binary(Vec<u8>),
    Ping(Vec<u8>),
    Close,
    Other,
}

#[derive(Debug, PartialEq, Eq)]
enum WsError {
    Timeout,
    Closed,
}

fn read_exact_ws<R: Read>(reader: &mut R, buf: &mut [u8]) -> Result<(), WsError> {
    match reader.read_exact(buf) {
        Ok(()) => Ok(()),
        Err(e)
            if e.kind() == std::io::ErrorKind::WouldBlock
                || e.kind() == std::io::ErrorKind::TimedOut =>
        {
            Err(WsError::Timeout)
        }
        Err(_) => Err(WsError::Closed),
    }
}

fn read_ws_frame<R: Read>(reader: &mut R) -> Result<WsFrame, WsError> {
    let mut header = [0u8; 2];
    read_exact_ws(reader, &mut header)?;

    let opcode = header[0] & 0x0F;
    let masked = (header[1] & 0x80) != 0;
    let len_code = (header[1] & 0x7F) as usize;

    let payload_len = match len_code {
        0..=125 => len_code,
        126 => {
            let mut ext = [0u8; 2];
            read_exact_ws(reader, &mut ext)?;
            u16::from_be_bytes(ext) as usize
        }
        127 => {
            let mut ext = [0u8; 8];
            read_exact_ws(reader, &mut ext)?;
            let l = u64::from_be_bytes(ext);
            if l > MAX_FRAME_LEN as u64 {
                return Err(WsError::Closed);
            }
            l as usize
        }
        _ => return Err(WsError::Closed),
    };

    if payload_len > MAX_FRAME_LEN {
        return Err(WsError::Closed);
    }

    let mut mask = [0u8; 4];
    if masked {
        read_exact_ws(reader, &mut mask)?;
    }

    let mut payload = vec![0u8; payload_len];
    if payload_len > 0 {
        read_exact_ws(reader, &mut payload)?;
        if masked {
            for (i, byte) in payload.iter_mut().enumerate() {
                *byte ^= mask[i & 3];
            }
        }
    }

    match opcode {
        0x02 => Ok(WsFrame::Binary(payload)),
        0x08 => Ok(WsFrame::Close),
        0x09 => Ok(WsFrame::Ping(payload)),
        _ => Ok(WsFrame::Other),
    }
}

fn write_ws_control_frame<W: Write>(writer: &mut W, opcode: u8, payload: &[u8]) -> std::io::Result<()> {
    let len = payload.len().min(125);
    let header = [0x80 | (opcode & 0x0F), len as u8];
    writer.write_all(&header)?;
    writer.write_all(&payload[..len])?;
    writer.flush()
}

pub fn compute_ws_accept(client_key: &str) -> String {
    let mut combined = String::with_capacity(client_key.len() + WS_GUID.len());
    combined.push_str(client_key);
    combined.push_str(WS_GUID);
    let digest = sha1(combined.as_bytes());
    base64_encode(&digest)
}

/// Pure-Rust RFC 3174 SHA-1 implementation for WebSocket handshake.
fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xEFCD_AB89;
    let mut h2: u32 = 0x98BA_DCFE;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xC3D2_E1F0;

    let bit_len = (data.len() as u64) * 8;
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    let mut w = [0u32; 80];
    for chunk in padded.chunks_exact(64) {
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }

        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }

        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    let mut out = [0u8; 20];
    out[0..4].copy_from_slice(&h0.to_be_bytes());
    out[4..8].copy_from_slice(&h1.to_be_bytes());
    out[8..12].copy_from_slice(&h2.to_be_bytes());
    out[12..16].copy_from_slice(&h3.to_be_bytes());
    out[16..20].copy_from_slice(&h4.to_be_bytes());
    out
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;

        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn rfc6455_websocket_accept_vector_matches() {
        assert_eq!(
            compute_ws_accept("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
    }

    #[test]
    fn decodes_masked_binary_frame() {
        let payload = b"YTAL\x02\x03\x00\x00";
        let mask = [0x37u8, 0xFA, 0x21, 0x3D];
        let mut frame = vec![0x82u8, 0x80 | (payload.len() as u8)];
        frame.extend_from_slice(&mask);
        for (i, &b) in payload.iter().enumerate() {
            frame.push(b ^ mask[i & 3]);
        }

        let mut cursor = Cursor::new(frame);
        let decoded = read_ws_frame(&mut cursor).expect("frame decodes");
        assert_eq!(decoded, WsFrame::Binary(payload.to_vec()));
    }

    #[test]
    fn handshake_rejects_non_extension_origin() {
        let req = b"GET / HTTP/1.1\r\nHost: 127.0.0.1:28765\r\nOrigin: https://evil.example\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n";
        let mut reader = Cursor::new(req.as_slice());
        let mut writer = Vec::new();
        assert!(!perform_handshake(&mut reader, &mut writer));
        assert!(String::from_utf8_lossy(&writer).starts_with("HTTP/1.1 403"));
    }

    #[test]
    fn handshake_accepts_chrome_extension_origin() {
        let req = b"GET / HTTP/1.1\r\nHost: 127.0.0.1:28765\r\nOrigin: chrome-extension://abcdef\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n";
        let mut reader = Cursor::new(req.as_slice());
        let mut writer = Vec::new();
        assert!(perform_handshake(&mut reader, &mut writer));
        let resp = String::from_utf8_lossy(&writer);
        assert!(resp.starts_with("HTTP/1.1 101 Switching Protocols"));
        assert!(resp.contains("Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo="));
    }

    #[test]
    fn ping_endpoint_returns_200_ok() {
        let req = b"GET /ping HTTP/1.1\r\nHost: 127.0.0.1:28765\r\n\r\n";
        let mut reader = Cursor::new(req.as_slice());
        let mut writer = Vec::new();
        assert!(!perform_handshake(&mut reader, &mut writer));
        let resp = String::from_utf8_lossy(&writer);
        assert!(resp.starts_with("HTTP/1.1 200 OK"));
        assert!(resp.contains("Access-Control-Allow-Origin: *"));
        assert!(resp.ends_with("OK"));
    }
}
