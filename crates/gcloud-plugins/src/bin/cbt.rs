fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(gcloud_plugins::cbt::run_cbt(&args));
}
