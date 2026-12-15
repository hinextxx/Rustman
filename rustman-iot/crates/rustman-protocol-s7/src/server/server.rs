use std::net::SocketAddr;
use std::sync::Arc;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;

use super::{
    dispatch::dispatch_loop,
    error::Result,
    handshake::server_handshake,
    store::{CpuState, DataStore, EventInfo, ServerStatus},
};

/// Configuration for [`S7Server`].
#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub bind_addr: SocketAddr,
    pub max_connections: usize,
}

/// TCP listener that accepts connections and runs the full S7 pipeline per connection.
pub struct S7Server {
    listener: TcpListener,
    semaphore: Arc<Semaphore>,
}

impl S7Server {
    /// Bind a TCP listener at `config.bind_addr`.
    pub async fn bind(config: ServerConfig) -> Result<Self> {
        let listener = TcpListener::bind(config.bind_addr).await?;
        let semaphore = Arc::new(Semaphore::new(config.max_connections));
        Ok(Self {
            listener,
            semaphore,
        })
    }

    /// Bind to a specific address string (e.g. `"0.0.0.0:102"`).
    pub async fn start_to(addr: &str, max_connections: usize) -> Result<Self> {
        let bind_addr: SocketAddr = addr.parse().map_err(|e| {
            super::error::Error::Io(std::io::Error::new(std::io::ErrorKind::InvalidInput, e))
        })?;
        Self::bind(ServerConfig {
            bind_addr,
            max_connections,
        })
        .await
    }

    /// Return the local address the server is listening on.
    pub fn local_addr(&self) -> std::io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    /// Accept connections and serve them against `store` until an accept error occurs.
    pub async fn serve(self, store: DataStore) -> Result<()> {
        loop {
            let permit = Arc::clone(&self.semaphore)
                .acquire_owned()
                .await
                .expect("semaphore closed");

            let (stream, _peer) = self.listener.accept().await?;
            let store = store.clone();

            tokio::spawn(async move {
                let _permit = permit;
                store.client_connected();
                let _ = serve_one(stream, store.clone()).await;
                store.client_disconnected();
            });
        }
    }

    // -- Delegated store management API (mirrors C snap7 Srv_* functions) ----

    /// Return server/CPU status and connected client count.
    pub fn get_status(store: &DataStore) -> ServerStatus {
        store.get_status()
    }

    /// Set the simulated CPU state.
    pub fn set_cpu_status(store: &DataStore, state: CpuState) {
        store.set_cpu_state(state);
    }

    /// Lock an area: writes to this area are silently ignored until unlocked.
    pub fn lock_area(store: &DataStore, area_code: u8) {
        store.lock_area(area_code);
    }

    /// Unlock a previously locked area.
    pub fn unlock_area(store: &DataStore, area_code: u8) {
        store.unlock_area(area_code);
    }

    /// Drain the event queue.
    pub fn clear_events(store: &DataStore) {
        store.clear_events();
    }

    /// Pop the oldest event from the queue. Returns `None` when empty.
    pub fn pick_event(store: &DataStore) -> Option<EventInfo> {
        store.pick_event()
    }

    /// Get the current event filter mask.
    pub fn get_mask(store: &DataStore) -> u32 {
        store.get_mask()
    }

    /// Set the event filter mask.
    pub fn set_mask(store: &DataStore, mask: u32) {
        store.set_mask(mask);
    }
}

/// Handle a single accepted connection: set TCP_NODELAY, run handshake, then dispatch loop.
async fn serve_one(mut stream: TcpStream, store: DataStore) -> Result<()> {
    stream.set_nodelay(true)?;
    let pdu_size = server_handshake(&mut stream).await?;
    dispatch_loop(&mut stream, pdu_size, store).await
}
