use std::io;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::target::FinsTarget;

pub const TCP_COMMAND_NODE_ADDRESS: u32 = 0;
pub const TCP_COMMAND_FINS_FRAME: u32 = 2;
const TCP_HEADER_SIZE: usize = 16;
const MAX_TCP_BODY_SIZE: usize = 1_048_576;

#[derive(Debug)]
pub struct TcpFrame {
    pub command: u32,
    pub error: u32,
    pub payload: Vec<u8>,
    pub raw: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct MemoryRequest {
    pub fins_header: [u8; 10],
    pub command: [u8; 2],
    pub memory_code: u8,
    pub word_address: u16,
    pub bit_offset: u8,
    pub count: u16,
    pub data: Vec<u8>,
}

#[derive(Clone, Copy, Debug)]
pub struct FinsRoute {
    pub source_node: u8,
    pub destination_node: u8,
    pub unit: u8,
    pub sid: u8,
}

pub async fn read_tcp_frame<R>(reader: &mut R) -> io::Result<TcpFrame>
where
    R: AsyncRead + Unpin,
{
    let mut prefix = [0_u8; 8];
    reader.read_exact(&mut prefix).await?;
    if &prefix[..4] != b"FINS" {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Omron FINS/TCP frame is missing the FINS magic",
        ));
    }
    let body_length =
        usize::try_from(u32::from_be_bytes(prefix[4..8].try_into().expect("size")))
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "FINS body is too large"))?;
    if !(8..=MAX_TCP_BODY_SIZE).contains(&body_length) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid Omron FINS/TCP body length {body_length}"),
        ));
    }
    let mut body = vec![0_u8; body_length];
    reader.read_exact(&mut body).await?;
    let command = u32::from_be_bytes(body[..4].try_into().expect("command size"));
    let error = u32::from_be_bytes(body[4..8].try_into().expect("error size"));
    let mut raw = Vec::with_capacity(8 + body.len());
    raw.extend_from_slice(&prefix);
    raw.extend_from_slice(&body);
    Ok(TcpFrame {
        command,
        error,
        payload: body[8..].to_vec(),
        raw,
    })
}

pub async fn write_tcp_frame<W>(
    writer: &mut W,
    command: u32,
    error: u32,
    payload: &[u8],
) -> io::Result<Vec<u8>>
where
    W: AsyncWrite + Unpin,
{
    let frame = encode_tcp_frame(command, error, payload)?;
    writer.write_all(&frame).await?;
    writer.flush().await?;
    Ok(frame)
}

pub fn encode_tcp_frame(command: u32, error: u32, payload: &[u8]) -> io::Result<Vec<u8>> {
    let body_length = 8_usize
        .checked_add(payload.len())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "FINS frame is too large"))?;
    let body_length = u32::try_from(body_length)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "FINS frame is too large"))?;
    let mut frame = Vec::with_capacity(TCP_HEADER_SIZE + payload.len());
    frame.extend_from_slice(b"FINS");
    frame.extend_from_slice(&body_length.to_be_bytes());
    frame.extend_from_slice(&command.to_be_bytes());
    frame.extend_from_slice(&error.to_be_bytes());
    frame.extend_from_slice(payload);
    Ok(frame)
}

pub fn build_memory_request(
    route: FinsRoute,
    write: bool,
    target: FinsTarget,
    count: u16,
    data: &[u8],
) -> Vec<u8> {
    let mut request = Vec::with_capacity(18 + data.len());
    request.extend_from_slice(&[
        0x80,
        0x00,
        0x02,
        0x00,
        route.destination_node,
        route.unit,
        0x00,
        route.source_node,
        0x00,
        route.sid,
    ]);
    request.extend_from_slice(&[0x01, if write { 0x02 } else { 0x01 }]);
    request.push(target.memory_code());
    request.extend_from_slice(&target.word_address.to_be_bytes());
    request.push(target.bit_offset.unwrap_or(0));
    request.extend_from_slice(&count.to_be_bytes());
    request.extend_from_slice(data);
    request
}

pub fn parse_memory_request(payload: &[u8]) -> io::Result<MemoryRequest> {
    if payload.len() < 18 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Omron FINS memory request is shorter than 18 bytes",
        ));
    }
    let fins_header = payload[..10].try_into().expect("FINS header size");
    let command: [u8; 2] = payload[10..12].try_into().expect("FINS command size");
    if command != [0x01, 0x01] && command != [0x01, 0x02] {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "unsupported Omron FINS command {:02X}{:02X}",
                command[0], command[1]
            ),
        ));
    }
    Ok(MemoryRequest {
        fins_header,
        command,
        memory_code: payload[12],
        word_address: u16::from_be_bytes(payload[13..15].try_into().expect("address size")),
        bit_offset: payload[15],
        count: u16::from_be_bytes(payload[16..18].try_into().expect("count size")),
        data: payload[18..].to_vec(),
    })
}

pub fn build_memory_response(
    request: &MemoryRequest,
    main_end_code: u8,
    sub_end_code: u8,
    data: &[u8],
) -> Vec<u8> {
    let header = request.fins_header;
    let mut response = Vec::with_capacity(14 + data.len());
    response.extend_from_slice(&[
        0xC0, header[1], header[2], header[6], header[7], header[8], header[3], header[4],
        header[5], header[9],
    ]);
    response.extend_from_slice(&request.command);
    response.extend_from_slice(&[main_end_code, sub_end_code]);
    response.extend_from_slice(data);
    response
}

pub fn parse_memory_response(
    payload: &[u8],
    expected_sid: u8,
    expected_command: [u8; 2],
) -> io::Result<&[u8]> {
    if payload.len() < 14 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Omron FINS response is shorter than 14 bytes",
        ));
    }
    if payload[9] != expected_sid {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "Omron FINS response SID {} does not match request SID {expected_sid}",
                payload[9]
            ),
        ));
    }
    if payload[10..12] != expected_command {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Omron FINS response command does not match the request",
        ));
    }
    if payload[12] != 0 || payload[13] != 0 {
        return Err(io::Error::other(format!(
            "Omron FINS PLC returned end code {:02X}{:02X}",
            payload[12], payload[13]
        )));
    }
    Ok(&payload[14..])
}
