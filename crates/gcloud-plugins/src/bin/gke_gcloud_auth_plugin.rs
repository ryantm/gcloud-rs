fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(gcloud_plugins::gke_auth::run_gke_auth_plugin(&args));
}
