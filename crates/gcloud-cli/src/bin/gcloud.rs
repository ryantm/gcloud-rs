fn main() {
    let code = gcloud_cli::run_cli(std::env::args().skip(1));
    std::process::exit(code);
}
