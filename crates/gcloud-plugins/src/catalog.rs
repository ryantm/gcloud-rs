use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComponentSpec {
    pub id: &'static str,
    pub display_name: &'static str,
    pub category: &'static str,
    pub native_rust_support: &'static str,
    pub binary_name: Option<&'static str>,
}

/// Complete catalog of all 38 official visible Google Cloud SDK components and plugins
/// (synchronized with `dl.google.com/dl/cloudsdk/channels/rapid/components-2.json`).
pub const OFFICIAL_COMPONENTS: &[ComponentSpec] = &[
    ComponentSpec {
        id: "alpha",
        display_name: "gcloud Alpha Commands",
        category: "Release Track",
        native_rust_support: "Native Built-in",
        binary_name: None,
    },
    ComponentSpec {
        id: "anthos-auth",
        display_name: "anthos-auth",
        category: "Auth Plugin",
        native_rust_support: "Plugin Manager / Auth",
        binary_name: Some("kubectl-anthos"),
    },
    ComponentSpec {
        id: "app-engine-go",
        display_name: "App Engine Go Extensions",
        category: "App Engine",
        native_rust_support: "SDK Extension",
        binary_name: None,
    },
    ComponentSpec {
        id: "app-engine-java",
        display_name: "gcloud app Java Extensions",
        category: "App Engine",
        native_rust_support: "SDK Extension",
        binary_name: None,
    },
    ComponentSpec {
        id: "app-engine-python",
        display_name: "App Engine Python Extensions",
        category: "App Engine",
        native_rust_support: "SDK Extension",
        binary_name: None,
    },
    ComponentSpec {
        id: "app-engine-python-extras",
        display_name: "App Engine Python Extensions (Extra Libraries)",
        category: "App Engine",
        native_rust_support: "SDK Extension",
        binary_name: None,
    },
    ComponentSpec {
        id: "beta",
        display_name: "gcloud Beta Commands",
        category: "Release Track",
        native_rust_support: "Native Built-in",
        binary_name: None,
    },
    ComponentSpec {
        id: "bigtable",
        display_name: "Cloud Bigtable Emulator",
        category: "Emulator",
        native_rust_support: "Native Rust Emulator",
        binary_name: None,
    },
    ComponentSpec {
        id: "bq",
        display_name: "BigQuery Command Line Tool",
        category: "Companion CLI",
        native_rust_support: "Native Rust Binary",
        binary_name: Some("bq"),
    },
    ComponentSpec {
        id: "bqms",
        display_name: "BigQuery Migration Service CLI",
        category: "Companion CLI",
        native_rust_support: "Plugin Manager",
        binary_name: Some("bqms"),
    },
    ComponentSpec {
        id: "bundled-python3-unix",
        display_name: "Bundled Python 3 (Replaced by Native Rust)",
        category: "Runtime",
        native_rust_support: "Not Needed (Native Rust)",
        binary_name: None,
    },
    ComponentSpec {
        id: "cbt",
        display_name: "Cloud Bigtable Command Line Tool",
        category: "Companion CLI",
        native_rust_support: "Native Rust Binary",
        binary_name: Some("cbt"),
    },
    ComponentSpec {
        id: "cloud-datastore-emulator",
        display_name: "Cloud Datastore Emulator",
        category: "Emulator",
        native_rust_support: "Native Rust Emulator",
        binary_name: None,
    },
    ComponentSpec {
        id: "cloud-firestore-emulator",
        display_name: "Cloud Firestore Emulator",
        category: "Emulator",
        native_rust_support: "Native Rust Emulator",
        binary_name: None,
    },
    ComponentSpec {
        id: "cloud-run-proxy",
        display_name: "Cloud Run Proxy",
        category: "Proxy Plugin",
        native_rust_support: "Native Rust Binary",
        binary_name: Some("cloud-run-proxy"),
    },
    ComponentSpec {
        id: "cloud-spanner-emulator",
        display_name: "Cloud Spanner Emulator",
        category: "Emulator",
        native_rust_support: "Native Rust Emulator",
        binary_name: None,
    },
    ComponentSpec {
        id: "cloud-sql-proxy",
        display_name: "Cloud SQL Proxy v2",
        category: "Proxy Plugin",
        native_rust_support: "Plugin Manager",
        binary_name: Some("cloud-sql-proxy"),
    },
    ComponentSpec {
        id: "config-connector",
        display_name: "config-connector",
        category: "Kubernetes",
        native_rust_support: "Plugin Manager",
        binary_name: Some("config-connector"),
    },
    ComponentSpec {
        id: "core",
        display_name: "Google Cloud CLI Core Libraries",
        category: "Core",
        native_rust_support: "Native Built-in",
        binary_name: Some("gcloud"),
    },
    ComponentSpec {
        id: "docker-credential-gcr",
        display_name: "Google Container Registry's Docker credential helper",
        category: "Credential Helper",
        native_rust_support: "Native Rust Binary",
        binary_name: Some("docker-credential-gcr"),
    },
    ComponentSpec {
        id: "enterprise-certificate-proxy",
        display_name: "enterprise-certificate-proxy",
        category: "Auth Plugin",
        native_rust_support: "Plugin Manager",
        binary_name: Some("ecp"),
    },
    ComponentSpec {
        id: "gcloud-crc32c",
        display_name: "Google Cloud CRC32C Hash Tool",
        category: "Utility Binary",
        native_rust_support: "Native Rust Binary",
        binary_name: Some("gcloud-crc32c"),
    },
    ComponentSpec {
        id: "gke-gcloud-auth-plugin",
        display_name: "gke-gcloud-auth-plugin",
        category: "Kubernetes Auth Plugin",
        native_rust_support: "Native Rust Binary",
        binary_name: Some("gke-gcloud-auth-plugin"),
    },
    ComponentSpec {
        id: "gsutil",
        display_name: "Cloud Storage Command Line Tool",
        category: "Companion CLI",
        native_rust_support: "Native Rust Binary",
        binary_name: Some("gsutil"),
    },
    ComponentSpec {
        id: "istioctl",
        display_name: "istioctl",
        category: "Kubernetes",
        native_rust_support: "Plugin Manager",
        binary_name: Some("istioctl"),
    },
    ComponentSpec {
        id: "kubectl",
        display_name: "kubectl",
        category: "Kubernetes",
        native_rust_support: "Plugin Manager",
        binary_name: Some("kubectl"),
    },
    ComponentSpec {
        id: "kubectl-oidc",
        display_name: "kubectl-oidc",
        category: "Kubernetes Auth Plugin",
        native_rust_support: "Plugin Manager",
        binary_name: Some("kubectl-oidc"),
    },
    ComponentSpec {
        id: "local-extract",
        display_name: "On-Demand Scanning API extraction helper",
        category: "Security",
        native_rust_support: "Plugin Manager",
        binary_name: Some("local-extract"),
    },
    ComponentSpec {
        id: "log-streaming",
        display_name: "Log Streaming",
        category: "Logging",
        native_rust_support: "Native Built-in",
        binary_name: None,
    },
    ComponentSpec {
        id: "nomos",
        display_name: "Nomos CLI",
        category: "Kubernetes",
        native_rust_support: "Plugin Manager",
        binary_name: Some("nomos"),
    },
    ComponentSpec {
        id: "package-go-module",
        display_name: "Artifact Registry Go Module Package Helper",
        category: "Artifact Registry",
        native_rust_support: "Plugin Manager",
        binary_name: Some("package-go-module"),
    },
    ComponentSpec {
        id: "pkg",
        display_name: "pkg",
        category: "Packaging",
        native_rust_support: "Plugin Manager",
        binary_name: None,
    },
    ComponentSpec {
        id: "preview",
        display_name: "gcloud Preview Commands",
        category: "Release Track",
        native_rust_support: "Native Built-in",
        binary_name: None,
    },
    ComponentSpec {
        id: "pubsub-emulator",
        display_name: "Cloud Pub/Sub Emulator",
        category: "Emulator",
        native_rust_support: "Native Rust Emulator",
        binary_name: None,
    },
    ComponentSpec {
        id: "sbom-extractor",
        display_name: "SBOM Extractor",
        category: "Security",
        native_rust_support: "Plugin Manager",
        binary_name: Some("sbom-extractor"),
    },
    ComponentSpec {
        id: "spanner-cli",
        display_name: "Spanner Cli",
        category: "Companion CLI",
        native_rust_support: "Plugin Manager",
        binary_name: Some("spanner-cli"),
    },
    ComponentSpec {
        id: "spanner-migration-tool",
        display_name: "Spanner migration tool",
        category: "Companion CLI",
        native_rust_support: "Plugin Manager",
        binary_name: Some("spanner-migration-tool"),
    },
    ComponentSpec {
        id: "universal-maker",
        display_name: "universal-maker",
        category: "Build",
        native_rust_support: "Plugin Manager",
        binary_name: Some("universal-maker"),
    },
];

pub fn find_component(id: &str) -> Option<&'static ComponentSpec> {
    OFFICIAL_COMPONENTS.iter().find(|c| c.id == id)
}

pub fn is_native_builtin(id: &str) -> bool {
    matches!(
        id,
        "core"
            | "alpha"
            | "beta"
            | "preview"
            | "bq"
            | "gsutil"
            | "cbt"
            | "gcloud-crc32c"
            | "gke-gcloud-auth-plugin"
            | "docker-credential-gcr"
            | "cloud-run-proxy"
            | "pubsub-emulator"
            | "cloud-firestore-emulator"
            | "cloud-datastore-emulator"
            | "bigtable"
            | "cloud-spanner-emulator"
            | "log-streaming"
    )
}
