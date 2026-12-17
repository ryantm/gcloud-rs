use anyhow::Result;
use gcloud_mock_internet::MockGCloudInternet;
use std::path::PathBuf;

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let mut bind = "127.0.0.1:8443".to_string();
    let mut ca_out = PathBuf::from("mock-gcloud-ca.pem");

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--bind" => {
                i += 1;
                bind = args[i].clone();
            }
            "--ca-out" => {
                i += 1;
                ca_out = PathBuf::from(&args[i]);
            }
            _ => {}
        }
        i += 1;
    }

    let srv = MockGCloudInternet::start(&bind)?;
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
