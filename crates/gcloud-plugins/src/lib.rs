pub mod bq;
pub mod catalog;
pub mod cbt;
pub mod crc32c;
pub mod docker_cred;
pub mod emulators;
pub mod git_cred;
pub mod gke_auth;
pub mod gsutil;
pub mod run_proxy;

use std::path::{Path, PathBuf};

/// All companion plugin applets compiled directly into the single multicall `gcloud` binary.
/// Symlinking any of these names to `gcloud` dispatches directly in O(1) via `argv[0]`.
pub const MULTICALL_APPLETS: &[&str] = &[
    "docker-credential-gcloud",
    "docker-credential-gcr",
    "git-credential-gcloud",
    "git-credential-gcloud.sh",
    "gke-gcloud-auth-plugin",
    "gcloud-crc32c",
    "bq",
    "gsutil",
    "cbt",
    "cloud-run-proxy",
];

/// Inspect `argv[0]` (or an explicit applet name) and dispatch directly to the compiled-in
/// companion plugin in O(1) without touching the SDK registry.
pub fn dispatch_multicall(argv0: &str, args: &[String]) -> Option<i32> {
    let base = Path::new(argv0)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(argv0);
    let name = base.strip_suffix(".exe").unwrap_or(base);
    match name {
        "docker-credential-gcloud" => Some(docker_cred::run_docker_credential(args, false)),
        "docker-credential-gcr" => Some(docker_cred::run_docker_credential(args, true)),
        "git-credential-gcloud" | "git-credential-gcloud.sh" => {
            Some(git_cred::run_git_credential(args))
        }
        "gke-gcloud-auth-plugin" => Some(gke_auth::run_gke_auth_plugin(args)),
        "gcloud-crc32c" => Some(crc32c::run_cli(args)),
        "bq" => Some(bq::run_bq(args)),
        "gsutil" => Some(gsutil::run_gsutil(args)),
        "cbt" => Some(cbt::run_cbt(args)),
        "cloud-run-proxy" => Some(run_proxy::run_cloud_run_proxy(args)),
        _ => None,
    }
}

/// Create (or refresh) symlinks in `dest_dir` for all compiled-in companion plugins pointing
/// to the single multicall `target_bin` executable.
pub fn install_multicall_links(
    target_bin: &Path,
    dest_dir: &Path,
) -> std::io::Result<Vec<PathBuf>> {
    std::fs::create_dir_all(dest_dir)?;
    let mut created = Vec::with_capacity(MULTICALL_APPLETS.len());
    for applet in MULTICALL_APPLETS {
        let link_path = dest_dir.join(applet);
        if link_path.exists() || link_path.symlink_metadata().is_ok() {
            let _ = std::fs::remove_file(&link_path);
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(target_bin, &link_path)?;
        #[cfg(windows)]
        std::fs::hard_link(target_bin, &link_path)?;
        created.push(link_path);
    }
    Ok(created)
}
