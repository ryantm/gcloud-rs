pub mod extra_services;
pub mod fixtures;
pub mod recorder;
pub mod server;
pub mod state;
pub mod tls;

pub use fixtures::{FixtureStore, RecordModeConfig, RecordedFixture, RedactionConfig};
pub use recorder::{RecordedExchange, WireRecorder};
pub use server::MockGCloudInternet;
pub use state::{MockGcpBackend, MockGcpState, MockHttpResponse};
pub use tls::MockCa;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mock_internet_starts_and_generates_ca() {
        let mock = MockGCloudInternet::start("127.0.0.1:0").unwrap();
        assert!(mock.ca.ca_pem().contains("BEGIN CERTIFICATE"));
        let cfg = mock
            .ca
            .server_config_for_host("cloudresourcemanager.googleapis.com")
            .unwrap();
        assert!(std::sync::Arc::strong_count(&cfg) >= 1);
    }
}
