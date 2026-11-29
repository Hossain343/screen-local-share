use crate::config::PROTOCOL_VERSION;
use crate::input::RemoteInputEvent;
use bytes::{Buf, BufMut, Bytes, BytesMut};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Magic bytes identifying Screen Local Share UDP video packets.
pub const VIDEO_PACKET_MAGIC: [u8; 2] = [0x53, 0x4C]; // "SL"

/// Fixed header size for each UDP video fragment.
pub const VIDEO_HEADER_SIZE: usize = 20;

/// Safe LAN UDP payload size per fragment (well below 1500-byte Ethernet MTU).
pub const MAX_UDP_CHUNK_PAYLOAD: usize = 1200;

/// Maximum TCP control message payload (1 MiB safety cap).
pub const MAX_CONTROL_MESSAGE_BYTES: usize = 1024 * 1024;

#[derive(Debug, Error)]
pub enum ProtocolError {
    #[error("packet too short: expected at least {expected} bytes, got {actual}")]
    TooShort { expected: usize, actual: usize },
    #[error("invalid packet magic")]
    InvalidMagic,
    #[error("serialization error: {0}")]
    Serialization(#[from] bincode::Error),
    #[error("message exceeds maximum allowed size ({0} bytes)")]
    MessageTooLarge(usize),
}

/// Reliable control-plane messages exchanged over TCP.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ControlMessage {
    /// Sent by Receiver immediately after TCP connect.
    HandshakeRequest {
        protocol_version: u16,
        client_name: String,
        pairing_code: String,
        /// Local UDP port on which this Receiver is listening for video frames.
        client_video_udp_port: u16,
    },
    /// Sent by Sender in response to `HandshakeRequest`.
    HandshakeResponse {
        accepted: bool,
        client_id: u64,
        reason: Option<String>,
        host_name: String,
        window_title: String,
        video_port: u16,
    },
    /// Interactive remote input event from Receiver -> Sender.
    Input(RemoteInputEvent),
    /// Bidirectional keepalive / RTT probe.
    Heartbeat { timestamp_ms: u64 },
    /// Graceful disconnect notification.
    Disconnect { reason: String },
}

impl ControlMessage {
    /// Encodes a control message into a 4-byte length-prefixed binary buffer.
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        let payload = bincode::serialize(self)?;
        if payload.len() > MAX_CONTROL_MESSAGE_BYTES {
            return Err(ProtocolError::MessageTooLarge(payload.len()));
        }
        let mut out = Vec::with_capacity(4 + payload.len());
        out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        out.extend_from_slice(&payload);
        Ok(out)
    }

    /// Decodes a control message from its payload bytes (without the 4-byte length prefix).
    pub fn decode_payload(payload: &[u8]) -> Result<Self, ProtocolError> {
        if payload.len() > MAX_CONTROL_MESSAGE_BYTES {
            return Err(ProtocolError::MessageTooLarge(payload.len()));
        }
        Ok(bincode::deserialize(payload)?)
    }
}

/// UDP broadcast beacon sent periodically by an active Sender on the LAN.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveryBeacon {
    pub protocol_version: u16,
    pub host_name: String,
    pub window_title: String,
    pub control_port: u16,
    pub video_port: u16,
    pub requires_code: bool,
}

impl DiscoveryBeacon {
    pub fn new(
        host_name: String,
        window_title: String,
        control_port: u16,
        video_port: u16,
        requires_code: bool,
    ) -> Self {
        Self {
            protocol_version: PROTOCOL_VERSION,
            host_name,
            window_title,
            control_port,
            video_port,
            requires_code,
        }
    }

    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        Ok(bincode::serialize(self)?)
    }

    pub fn decode(data: &[u8]) -> Result<Self, ProtocolError> {
        Ok(bincode::deserialize(data)?)
    }
}

/// Header for a single UDP video frame fragment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoChunkHeader {
    pub frame_id: u32,
    pub chunk_index: u16,
    pub total_chunks: u16,
    pub width: u16,
    pub height: u16,
    pub timestamp_ms: u32,
    pub payload_len: u16,
}

/// Splits an encoded JPEG video frame into MTU-safe UDP datagrams.
pub fn fragment_video_frame(
    frame_id: u32,
    width: u16,
    height: u16,
    timestamp_ms: u32,
    jpeg_bytes: &[u8],
) -> Vec<Bytes> {
    if jpeg_bytes.is_empty() {
        return Vec::new();
    }
    let total_chunks = jpeg_bytes.len().div_ceil(MAX_UDP_CHUNK_PAYLOAD);
    let total_chunks_u16 = total_chunks.min(u16::MAX as usize) as u16;
    let mut packets = Vec::with_capacity(total_chunks_u16 as usize);

    for (idx, chunk) in jpeg_bytes.chunks(MAX_UDP_CHUNK_PAYLOAD).enumerate() {
        if idx >= u16::MAX as usize {
            break;
        }
        let mut buf = BytesMut::with_capacity(VIDEO_HEADER_SIZE + chunk.len());
        buf.put_slice(&VIDEO_PACKET_MAGIC);
        buf.put_u32(frame_id);
        buf.put_u16(idx as u16);
        buf.put_u16(total_chunks_u16);
        buf.put_u16(width);
        buf.put_u16(height);
        buf.put_u32(timestamp_ms);
        buf.put_u16(chunk.len() as u16);
        buf.put_slice(chunk);
        packets.push(buf.freeze());
    }

    packets
}

/// Parses a single UDP video datagram into its header and payload slice.
pub fn parse_video_chunk(datagram: &[u8]) -> Result<(VideoChunkHeader, &[u8]), ProtocolError> {
    if datagram.len() < VIDEO_HEADER_SIZE {
        return Err(ProtocolError::TooShort {
            expected: VIDEO_HEADER_SIZE,
            actual: datagram.len(),
        });
    }
    if datagram[0..2] != VIDEO_PACKET_MAGIC {
        return Err(ProtocolError::InvalidMagic);
    }
    let mut cursor = &datagram[2..VIDEO_HEADER_SIZE];
    let frame_id = cursor.get_u32();
    let chunk_index = cursor.get_u16();
    let total_chunks = cursor.get_u16();
    let width = cursor.get_u16();
    let height = cursor.get_u16();
    let timestamp_ms = cursor.get_u32();
    let payload_len = cursor.get_u16();

    let payload = &datagram[VIDEO_HEADER_SIZE..];
    if payload.len() < payload_len as usize {
        return Err(ProtocolError::TooShort {
            expected: VIDEO_HEADER_SIZE + payload_len as usize,
            actual: datagram.len(),
        });
    }

    Ok((
        VideoChunkHeader {
            frame_id,
            chunk_index,
            total_chunks,
            width,
            height,
            timestamp_ms,
            payload_len,
        },
        &payload[..payload_len as usize],
    ))
}

/// A fully reassembled video frame ready for decoding & display.
#[derive(Debug, Clone)]
pub struct AssembledFrame {
    pub frame_id: u32,
    pub width: u16,
    pub height: u16,
    pub timestamp_ms: u32,
    pub jpeg_data: Vec<u8>,
}

/// Latest-frame-wins UDP video frame reassembler.
///
/// Drops stale incomplete frames immediately when a newer `frame_id` arrives,
/// guaranteeing zero queue buildup and minimal end-to-end latency on LAN.
#[derive(Debug, Default)]
pub struct FrameAssembler {
    current_frame_id: Option<u32>,
    width: u16,
    height: u16,
    timestamp_ms: u32,
    total_chunks: u16,
    received_chunks: usize,
    chunks: Vec<Option<Vec<u8>>>,
}

impl FrameAssembler {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds a received UDP chunk. Returns `Some(AssembledFrame)` as soon as
    /// all chunks for the current frame have arrived.
    pub fn push_chunk(
        &mut self,
        header: VideoChunkHeader,
        payload: &[u8],
    ) -> Option<AssembledFrame> {
        if header.total_chunks == 0 || header.chunk_index >= header.total_chunks {
            return None;
        }

        // Ignore packets belonging to an older frame than the one we're assembling.
        if let Some(cur_id) = self.current_frame_id {
            if header.frame_id < cur_id {
                return None;
            }
            if header.frame_id > cur_id {
                self.reset_for(header);
            }
        } else {
            self.reset_for(header);
        }

        let idx = header.chunk_index as usize;
        if idx < self.chunks.len() && self.chunks[idx].is_none() {
            self.chunks[idx] = Some(payload.to_vec());
            self.received_chunks += 1;
        }

        if self.received_chunks == self.total_chunks as usize {
            let total_size: usize = self
                .chunks
                .iter()
                .map(|c| c.as_ref().map_or(0, Vec::len))
                .sum();
            let mut jpeg_data = Vec::with_capacity(total_size);
            for chunk in self.chunks.drain(..) {
                if let Some(bytes) = chunk {
                    jpeg_data.extend_from_slice(&bytes);
                }
            }
            let frame = AssembledFrame {
                frame_id: header.frame_id,
                width: self.width,
                height: self.height,
                timestamp_ms: self.timestamp_ms,
                jpeg_data,
            };
            self.received_chunks = 0;
            self.total_chunks = 0;
            return Some(frame);
        }

        None
    }

    fn reset_for(&mut self, header: VideoChunkHeader) {
        self.current_frame_id = Some(header.frame_id);
        self.width = header.width;
        self.height = header.height;
        self.timestamp_ms = header.timestamp_ms;
        self.total_chunks = header.total_chunks;
        self.received_chunks = 0;
        self.chunks = vec![None; header.total_chunks as usize];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_fragment_and_assemble() {
        let fake_jpeg: Vec<u8> = (0..5000).map(|i| (i % 251) as u8).collect();
        let packets = fragment_video_frame(42, 1280, 720, 123456, &fake_jpeg);
        assert!(packets.len() >= 5);

        let mut assembler = FrameAssembler::new();
        let mut assembled = None;
        for pkt in packets {
            let (hdr, payload) = parse_video_chunk(&pkt).expect("valid chunk");
            if let Some(frame) = assembler.push_chunk(hdr, payload) {
                assembled = Some(frame);
            }
        }
        let frame = assembled.expect("frame should complete");
        assert_eq!(frame.frame_id, 42);
        assert_eq!(frame.width, 1280);
        assert_eq!(frame.height, 720);
        assert_eq!(frame.jpeg_data, fake_jpeg);
    }
}
