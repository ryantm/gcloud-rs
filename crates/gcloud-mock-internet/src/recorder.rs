use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use std::sync::Mutex;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecordedExchange {
    pub connect_target: Option<String>,
    pub raw_connect_bytes: Option<Vec<u8>>,
    pub host: String,
    pub method: String,
    pub target: String,
    pub headers: IndexMap<String, String>,
    pub body: Vec<u8>,
    /// Exact raw decrypted HTTP/1.1 bytes transmitted by the client on the wire.
    pub raw_request_bytes: Vec<u8>,
    pub response_status: u16,
    pub response_body: Vec<u8>,
}

#[derive(Default)]
pub struct WireRecorder {
    exchanges: Mutex<Vec<RecordedExchange>>,
}

impl WireRecorder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record(&self, ex: RecordedExchange) {
        self.exchanges.lock().unwrap().push(ex);
    }

    pub fn snapshot(&self) -> Vec<RecordedExchange> {
        self.exchanges.lock().unwrap().clone()
    }

    pub fn clear(&self) {
        self.exchanges.lock().unwrap().clear();
    }
}
