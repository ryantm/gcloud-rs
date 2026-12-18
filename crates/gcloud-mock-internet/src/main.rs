use anyhow::Result;
use gcloud_mock_internet::{
    FixtureStore, MockGCloudInternet, MockGcpBackend, RecordModeConfig, RedactionConfig,
};
use std::path::PathBuf;

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let mut bind = "127.0.0.1:8443".to_string();
    let mut ca_out = PathBuf::from("mock-gcloud-ca.pem");
    let mut record_out: Option<PathBuf> = None;
    let mut fixtures_in: Option<PathBuf> = None;
    let mut redact_project: Option<String> = None;
    let mut redact_email: Option<String> = None;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--bind" if i + 1 < args.len() => {
                i += 1;
                bind = args[i].clone();
            }
            "--ca-out" if i + 1 < args.len() => {
                i += 1;
                ca_out = PathBuf::from(&args[i]);
            }
            "--record" if i + 1 < args.len() => {
                i += 1;
                record_out = Some(PathBuf::from(&args[i]));
            }
            "--fixtures" if i + 1 < args.len() => {
                i += 1;
                fixtures_in = Some(PathBuf::from(&args[i]));
            }
            "--redact-project" if i + 1 < args.len() => {
                i += 1;
                redact_project = Some(args[i].clone());
            }
            "--redact-email" if i + 1 < args.len() => {
                i += 1;
                redact_email = Some(args[i].clone());
            }
            "--help" | "-h" => {
                println!(
                    "Usage: gcloud-mock-internet [OPTIONS]
  --bind <ADDR:PORT>          Listen address (default: 127.0.0.1:8443)
  --ca-out <PATH>             Path to write generated Root CA PEM (default: mock-gcloud-ca.pem)
  --record <FIXTURES.json>    Pass-through live HTTPS MITM mode: forward to real Google APIs and record sanitized fixtures
  --fixtures <FIXTURES.json>  Replay golden recorded fixtures (falling back to synthetic state for unrecorded paths)
  --redact-project <PROJ>     Replace real project ID with `demo-proj` when recording
  --redact-email <EMAIL>      Replace real email with `test@example.com` when recording"
                );
                return Ok(());
            }
            _ => {}
        }
        i += 1;
    }

    let backend = if let Some(ref out_path) = record_out {
        println!(
            "Mode: LIVE PASS-THROUGH RECORDING -> {}",
            out_path.display()
        );
        let store = FixtureStore::for_recording(RecordModeConfig {
            output_path: out_path.clone(),
            redaction: RedactionConfig {
                real_project: redact_project,
                real_email: redact_email,
            },
        });
        MockGcpBackend::with_fixture_store(store)
    } else if let Some(ref in_path) = fixtures_in {
        println!("Mode: GOLDEN FIXTURE REPLAY <- {}", in_path.display());
        let store = FixtureStore::from_file(in_path)?;
        MockGcpBackend::with_fixture_store(store)
    } else {
        println!("Mode: SYNTHETIC MOCK GCLOUD INTERNET");
        MockGcpBackend::new()
    };

    let srv = MockGCloudInternet::start_with_backend(&bind, backend)?;
    srv.ca.write_ca_pem(&ca_out)?;
    println!("Mock GCloud Internet listening on {}", srv.addr);
    println!("Root CA written to {}", ca_out.display());
    println!("Configure any gcloud client (Python or Rust) with:");
    println!("  export CLOUDSDK_PROXY_TYPE=http");
    println!("  export CLOUDSDK_PROXY_ADDRESS={}", srv.addr.ip());
    println!("  export CLOUDSDK_PROXY_PORT={}", srv.addr.port());
    println!(
        "  export CLOUDSDK_CORE_CUSTOM_CA_CERTS_FILE={}",
        ca_out.display()
    );
    loop {
        std::thread::sleep(std::time::Duration::from_secs(3600));
    }
}
