use std::io;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const THREE_E_REQUEST_HEADER: [u8; 2] = [0x50, 0x00];
const FOUR_E_REQUEST_HEADER: [u8; 2] = [0x54, 0x00];
const THREE_E_RESPONSE_HEADER: [u8; 2] = [0xD0, 0x00];
const FOUR_E_RESPONSE_HEADER: [u8; 2] = [0xD4, 0x00];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum McFrameType {
    ThreeE,
    FourE,
}

#[derive(Debug)]
pub struct McRequestFrame {
    pub frame_type: McFrameType,
    pub serial: u16,
    pub target: [u8; 5],
    pub command: u16,
    pub subcommand: u16,
    pub payload: Vec<u8>,
    pub raw: Vec<u8>,
}

pub async fn read_request_frame(stream: &mut TcpStream) -> io::Result<McRequestFrame> {
    let mut prefix = [0; 2];
    stream.read_exact(&mut prefix).await?;
    let (frame_type, fixed_remaining, length_offset, target_offset, serial) = match prefix {
        THREE_E_REQUEST_HEADER => (McFrameType::ThreeE, 7, 7, 2, 0),
        FOUR_E_REQUEST_HEADER => (McFrameType::FourE, 11, 11, 6, 0),
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unsupported Mitsubishi MC request subheader",
            ))
        }
    };
    let header_size = 2 + fixed_remaining;
    let mut header = vec![0; header_size];
    header[..2].copy_from_slice(&prefix);
    stream.read_exact(&mut header[2..]).await?;
    let serial = if frame_type == McFrameType::FourE {
        u16::from_le_bytes([header[2], header[3]])
    } else {
        serial
    };
    if frame_type == McFrameType::FourE && header[4..6] != [0, 0] {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Mitsubishi MC 4E reserved bytes must be zero",
        ));
    }
    let data_length = usize::from(u16::from_le_bytes([
        header[length_offset],
        header[length_offset + 1],
    ]));
    if data_length < 6 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Mitsubishi MC request data length is shorter than the command prefix",
        ));
    }
    let mut body = vec![0; data_length];
    stream.read_exact(&mut body).await?;
    let target = header[target_offset..target_offset + 5]
        .try_into()
        .expect("MC target length");
    let mut raw = header;
    raw.extend_from_slice(&body);
    Ok(McRequestFrame {
        frame_type,
        serial,
        target,
        command: u16::from_le_bytes([body[2], body[3]]),
        subcommand: u16::from_le_bytes([body[4], body[5]]),
        payload: body[6..].to_vec(),
        raw,
    })
}

pub async fn write_response_frame(
    stream: &mut TcpStream,
    request: &McRequestFrame,
    end_code: u16,
    payload: &[u8],
) -> io::Result<Vec<u8>> {
    let data_length = payload
        .len()
        .checked_add(2)
        .and_then(|length| u16::try_from(length).ok())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "MC response is too large"))?;
    let header_size = match request.frame_type {
        McFrameType::ThreeE => 9,
        McFrameType::FourE => 13,
    };
    let mut response = vec![0; header_size + usize::from(data_length)];
    match request.frame_type {
        McFrameType::ThreeE => {
            response[..2].copy_from_slice(&THREE_E_RESPONSE_HEADER);
            response[2..7].copy_from_slice(&request.target);
            response[7..9].copy_from_slice(&data_length.to_le_bytes());
        }
        McFrameType::FourE => {
            response[..2].copy_from_slice(&FOUR_E_RESPONSE_HEADER);
            response[2..4].copy_from_slice(&request.serial.to_le_bytes());
            response[6..11].copy_from_slice(&request.target);
            response[11..13].copy_from_slice(&data_length.to_le_bytes());
        }
    }
    response[header_size..header_size + 2].copy_from_slice(&end_code.to_le_bytes());
    response[header_size + 2..].copy_from_slice(payload);
    stream.write_all(&response).await?;
    Ok(response)
}
