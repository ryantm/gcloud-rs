fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(gcloud_plugins::docker_cred::run_docker_credential(
        &args, false,
    ));
}
