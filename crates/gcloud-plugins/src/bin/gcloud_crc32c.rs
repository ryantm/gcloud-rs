fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(gcloud_plugins::crc32c::run_cli(&args));
}
