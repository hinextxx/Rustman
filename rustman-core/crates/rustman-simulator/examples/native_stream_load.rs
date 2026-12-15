//! Finite, loopback-only traffic source for native receive-view acceptance.
//! Connect manually and send `sustain` or `burst`, terminated by LF.
use std::time::Duration;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::{sleep, timeout},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
const RECORDS: usize = 2_400;
const RECORD_BYTES: usize = 4_096;

#[tokio::main]
async fn main() -> Result<()> {
    timeout(Duration::from_secs(900), serve()).await?
}

async fn serve() -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    println!("LISTEN {} records={RECORDS} record_bytes={RECORD_BYTES}", listener.local_addr()?);
    // Reconnect is deliberate; no product client configuration is changed here.
    for session in 1..=3 {
        let (mut socket, _) = listener.accept().await?;
        socket.set_nodelay(true)?;
        println!("CONNECTED session={session}");
        if let Err(error) = run_session(&mut socket, session).await {
            println!("CLOSED session={session} error={error}");
        }
    }
    println!("DONE: three native sessions retired");
    Ok(())
}

async fn run_session(socket: &mut TcpStream, session: usize) -> Result<()> {
    for run in 1..=3 {
        let mut command = Vec::new();
        loop {
            let byte = socket.read_u8().await?;
            if byte == b'\n' { break; }
            if command.len() == 16 { return Err("Command exceeds 16 bytes".into()); }
            command.push(byte);
        }
        let command = std::str::from_utf8(&command)?.trim();
        let interval = match command {
            "sustain" => Some(Duration::from_millis(25)),
            "burst" => None,
            _ => return Err("Expected sustain or burst followed by LF".into()),
        };
        println!("START session={session} run={run} mode={command}");
        for sequence in 0..RECORDS {
            let prefix = format!("native-load session={session} run={run} seq={sequence:04} ");
            let mut record = vec![b'x'; RECORD_BYTES];
            record[..prefix.len()].copy_from_slice(prefix.as_bytes());
            record[RECORD_BYTES - 1] = b'\n';
            socket.write_all(&record).await?;
            if let Some(interval) = interval { sleep(interval).await; }
        }
        let end = format!("END session={session} run={run} records={RECORDS}\n");
        socket.write_all(end.as_bytes()).await?;
        println!("SENT session={session} run={run} bytes={}", RECORDS * RECORD_BYTES + end.len());
    }
    Ok(())
}
