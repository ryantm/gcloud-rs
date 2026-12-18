fn main() {
    let mut args = std::env::args();
    let argv0 = args.next().unwrap_or_else(|| "gcloud-rs".to_string());
    let code = gcloud_cli::run_multicall_cli(&argv0, args);
    std::process::exit(code);
}
