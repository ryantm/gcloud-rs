use std::collections::BTreeMap;

#[derive(Debug, Clone)]
pub struct PropertyDef {
    pub section: &'static str,
    pub name: &'static str,
    pub default: Option<&'static str>,
    pub is_bool: bool,
    pub description: &'static str,
}

#[derive(Debug)]
pub struct PropertyRegistry {
    defs: BTreeMap<(String, String), PropertyDef>,
}

impl Default for PropertyRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl PropertyRegistry {
    pub fn new() -> Self {
        let mut defs = BTreeMap::new();
        let list = [
            // core
            (
                "core",
                "account",
                None,
                false,
                "Account gcloud should use for authentication.",
            ),
            (
                "core",
                "project",
                None,
                false,
                "Project ID of the Cloud Platform project to operate on by default.",
            ),
            (
                "core",
                "universe_domain",
                Some("googleapis.com"),
                false,
                "Universe domain for Google Cloud APIs.",
            ),
            (
                "core",
                "disable_usage_reporting",
                Some("false"),
                true,
                "If True, anonymous usage statistics will not be collected.",
            ),
            (
                "core",
                "disable_prompts",
                Some("false"),
                true,
                "If True, default answer is assumed for all prompts.",
            ),
            (
                "core",
                "user_output_enabled",
                Some("true"),
                true,
                "If False, user-intended output will not be printed.",
            ),
            (
                "core",
                "verbosity",
                Some("warning"),
                false,
                "Default logging verbosity.",
            ),
            (
                "core",
                "log_http",
                Some("false"),
                true,
                "If True, log HTTP requests and responses.",
            ),
            (
                "core",
                "custom_ca_certs_file",
                None,
                false,
                "Path to custom CA certificates PEM file.",
            ),
            (
                "core",
                "disable_ssl_validation",
                Some("false"),
                true,
                "If True, disable SSL certificate validation.",
            ),
            (
                "core",
                "pass_credentials_to_gsutil",
                Some("true"),
                true,
                "Pass credentials to gsutil.",
            ),
            (
                "core",
                "trace_token",
                None,
                false,
                "Token used to route traces of service requests.",
            ),
            (
                "core",
                "max_log_days",
                Some("30"),
                false,
                "Maximum days to keep log files.",
            ),
            (
                "core",
                "show_structured_logs",
                Some("never"),
                false,
                "Show structured logs.",
            ),
            // auth
            (
                "auth",
                "access_token_file",
                None,
                false,
                "Path to a file containing an OAuth2 access token.",
            ),
            (
                "auth",
                "impersonate_service_account",
                None,
                false,
                "Service account email to impersonate.",
            ),
            (
                "auth",
                "disable_credentials",
                Some("false"),
                true,
                "If True, gcloud will not attempt to load credentials.",
            ),
            (
                "auth",
                "credential_file_override",
                None,
                false,
                "Path to a credentials file override.",
            ),
            // billing
            (
                "billing",
                "quota_project",
                None,
                false,
                "Google Cloud project used for billing and quota.",
            ),
            // compute
            (
                "compute",
                "zone",
                None,
                false,
                "Default Compute Engine zone.",
            ),
            (
                "compute",
                "region",
                None,
                false,
                "Default Compute Engine region.",
            ),
            // run
            ("run", "region", None, false, "Default Cloud Run region."),
            (
                "run",
                "platform",
                Some("managed"),
                false,
                "Default Cloud Run platform.",
            ),
            ("run", "cluster", None, false, "Default Cloud Run cluster."),
            (
                "run",
                "cluster_location",
                None,
                false,
                "Default Cloud Run cluster location.",
            ),
            // container
            ("container", "cluster", None, false, "Default GKE cluster."),
            (
                "container",
                "use_application_default_credentials",
                Some("false"),
                true,
                "Use ADC for GKE.",
            ),
            // proxy
            (
                "proxy",
                "type",
                None,
                false,
                "Proxy type: http, http_no_tunnel, socks4, socks5.",
            ),
            (
                "proxy",
                "address",
                None,
                false,
                "Hostname or IP address of proxy server.",
            ),
            ("proxy", "port", None, false, "Port number of proxy server."),
            (
                "proxy",
                "username",
                None,
                false,
                "Username for proxy authentication.",
            ),
            (
                "proxy",
                "password",
                None,
                false,
                "Password for proxy authentication.",
            ),
            (
                "proxy",
                "rdns",
                Some("true"),
                true,
                "Resolve DNS through proxy.",
            ),
            // artifacts
            (
                "artifacts",
                "location",
                None,
                false,
                "Default Artifact Registry location.",
            ),
            (
                "artifacts",
                "repository",
                None,
                false,
                "Default Artifact Registry repository.",
            ),
            // builds
            (
                "builds",
                "region",
                None,
                false,
                "Default Cloud Build region.",
            ),
            // functions
            (
                "functions",
                "region",
                None,
                false,
                "Default Cloud Functions region.",
            ),
            // dataproc
            (
                "dataproc",
                "region",
                None,
                false,
                "Default Dataproc region.",
            ),
            // sql
            ("sql", "region", None, false, "Default Cloud SQL region."),
            // storage
            (
                "storage",
                "parallel_composite_upload_enabled",
                None,
                true,
                "Parallel composite uploads.",
            ),
            // accessibility
            (
                "accessibility",
                "screen_reader",
                Some("false"),
                true,
                "Enable screen reader mode.",
            ),
            // core (additional)
            (
                "core",
                "http_timeout",
                None,
                false,
                "Timeout in seconds for HTTP requests.",
            ),
            // component_manager
            (
                "component_manager",
                "disable_update_check",
                Some("false"),
                true,
                "Disable update checks.",
            ),
        ];
        for (section, name, default, is_bool, description) in list {
            defs.insert(
                (section.to_string(), name.to_string()),
                PropertyDef {
                    section,
                    name,
                    default,
                    is_bool,
                    description,
                },
            );
        }
        // Register all 301 upstream Google Cloud SDK properties so validation & --all match 100%
        for &(section, name) in crate::upstream_properties::UPSTREAM_ALL_PROPERTIES {
            let inferred_bool = matches!(
                (section, name),
                ("auth", "disable_load_config_context")
                    | ("auth", "service_account_disable_id_token_refresh")
                    | ("auth", "service_account_use_self_signed_jwt")
                    | ("core", "default_regional_backend_service")
                    | ("core", "disable_color")
                    | ("core", "disable_file_logging")
                    | ("core", "enable_gri")
                    | ("context_aware", "use_client_certificate")
                    | ("dataflow", "print_only")
                    | ("deployment_manager", "glob_imports")
                    | ("functions", "gen2")
                    | ("gcloudignore", "enabled")
                    | ("interactive", "bottom_bindings_line")
                    | ("interactive", "bottom_status_line")
                    | ("interactive", "hidden")
                    | ("interactive", "justify_bottom_lines")
                    | ("interactive", "multi_column_completion_menu")
                    | ("interactive", "show_help")
                    | ("interactive", "suggest")
                    | ("ssh", "putty_force_connect")
                    | ("ssh", "verify_internal_ip")
                    | ("storage", "check_mv_early_deletion_fee")
                    | ("storage", "convert_incompatible_windows_path_characters")
                    | ("storage", "parallel_composite_upload_compatibility_check")
                    | ("storage", "suggest_transfer")
                    | ("storage", "use_gcloud_crc32c")
                    | ("survey", "disable_prompts")
                    | ("compute", "use_new_list_usable_subnets_api")
                    | ("builds", "use_kaniko")
                    | ("app", "use_runtime_builders")
                    | ("app", "promote_by_default")
                    | ("app", "stop_previous_version")
                    | ("proxy", "rdns")
            ) || name.starts_with("disable_")
                || name.starts_with("enable_")
                || name.starts_with("use_");
            defs.entry((section.to_string(), name.to_string()))
                .or_insert(PropertyDef {
                    section,
                    name,
                    default: None,
                    is_bool: inferred_bool,
                    description: "",
                });
        }
        Self { defs }
    }

    pub fn get(&self, section: &str, name: &str) -> Option<&PropertyDef> {
        self.defs.get(&(section.to_string(), name.to_string()))
    }

    pub fn all(&self) -> impl Iterator<Item = &PropertyDef> {
        self.defs.values()
    }

    pub fn is_valid_section(&self, section: &str) -> bool {
        matches!(section, "api_endpoint_overrides" | "api_client_overrides")
            || self.defs.keys().any(|(s, _)| s == section)
    }

    pub fn is_valid_property(&self, section: &str, name: &str) -> bool {
        if self
            .defs
            .contains_key(&(section.to_string(), name.to_string()))
        {
            return true;
        }
        // Dynamic sections like api_endpoint_overrides/* and api_client_overrides/* accept valid API names
        matches!(section, "api_endpoint_overrides" | "api_client_overrides")
            && !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    }

    pub fn parse_property_name(raw: &str) -> (&str, &str) {
        if let Some((sec, prop)) = raw.split_once('/') {
            (sec, prop)
        } else {
            ("core", raw)
        }
    }
}
