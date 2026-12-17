fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(gcloud_plugins::run_proxy::run_cloud_run_proxy(&args));
}
