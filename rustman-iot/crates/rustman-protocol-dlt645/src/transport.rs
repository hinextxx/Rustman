use dlt645_2007::{Error, Frame};
use rustman_iot_api::{
    dlt645::{Dlt645Connection, Dlt645Transport},
    SerialParity,
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite};

pub(crate) trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}
pub(crate) type Stream = Box<dyn Io>;

pub(crate) async fn open(config: &Dlt645Connection) -> Result<Stream, String> {
    config.validate()?;
    match &config.transport {
        Dlt645Transport::Tcp { host, port } => {
            let stream = tokio::net::TcpStream::connect((host.as_str(), *port))
                .await
                .map_err(|e| e.to_string())?;
            stream.set_nodelay(true).map_err(|e| e.to_string())?;
            Ok(Box::new(stream))
        }
        Dlt645Transport::Serial { settings } => {
            let port = rustman_serial::open(&rustman_serial::SerialConfig {
                device: settings.device.clone(),
                baud_rate: settings.baud_rate,
                parity: match settings.parity {
                    SerialParity::None => rustman_serial::Parity::None,
                    SerialParity::Even => rustman_serial::Parity::Even,
                    SerialParity::Odd => rustman_serial::Parity::Odd,
                },
                stop_bits: settings.stop_bits,
                virtual_port: settings.virtual_port,
                ..Default::default()
            })?;
            Ok(Box::new(port))
        }
    }
}

pub(crate) async fn receive(stream: &mut Stream, buffered: &mut Vec<u8>) -> Result<Frame, String> {
    loop {
        if buffered.iter().take_while(|byte| **byte == 0xfe).count() > 16 {
            return Err("Wake-up preamble exceeds 16 bytes".into());
        }
        match Frame::decode(buffered) {
            Ok((frame, used)) => {
                buffered.drain(..used);
                return Ok(frame);
            }
            Err(Error::UnexpectedEof { .. }) => {}
            Err(error) => return Err(format!("Invalid DL/T 645 frame: {error}")),
        }
        if buffered.len() >= 228 {
            return Err("Frame or wake-up preamble exceeds the receive limit".into());
        }
        let mut bytes = [0u8; 64];
        let available = bytes.len().min(228 - buffered.len());
        let count = stream
            .read(&mut bytes[..available])
            .await
            .map_err(|e| e.to_string())?;
        if count == 0 {
            return Err("Peer closed the transport".into());
        }
        buffered.extend_from_slice(&bytes[..count]);
    }
}
