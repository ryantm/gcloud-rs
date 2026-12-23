use crate::error::{GcloudError, Result};
use crate::properties::PropertyRegistry;
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};

pub const DEFAULT_SDK_VERSION: &str = "594.0.0";

#[derive(Debug, Clone, Default)]
pub struct GlobalFlags {
    pub project: Option<String>,
    pub account: Option<String>,
    pub access_token_file: Option<String>,
    pub billing_project: Option<String>,
    pub configuration: Option<String>,
    pub impersonate_service_account: Option<String>,
    pub format: Option<String>,
    pub filter: Option<String>,
    pub flatten: Vec<String>,
    pub limit: Option<usize>,
    pub page_size: Option<usize>,
    pub sort_by: Vec<String>,
    pub uri: bool,
    pub quiet: bool,
    pub verbosity: Option<String>,
    pub user_output_enabled: Option<bool>,
    pub log_http: Option<bool>,
    pub trace_token: Option<String>,
    pub help: bool,
    pub short_help: bool,
    pub version: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConfigurationInfo {
    pub name: String,
    pub is_active: bool,
    pub properties: BTreeMap<String, BTreeMap<String, String>>,
}

#[derive(Debug, Clone)]
pub struct ConfigStore {
    pub config_dir: PathBuf,
    pub active_config_name: String,
    pub registry: std::sync::Arc<PropertyRegistry>,
}

impl ConfigStore {
    pub fn open(config_override: Option<&str>) -> Self {
        let config_dir = if let Ok(dir) = std::env::var("CLOUDSDK_CONFIG")
            && !dir.trim().is_empty()
        {
            PathBuf::from(dir)
        } else if let Some(home) = dirs::home_dir() {
            home.join(".config").join("gcloud")
        } else {
            PathBuf::from(".config/gcloud")
        };

        // Match Python `gcloud`: empty/whitespace `--configuration` falls back to env/active_config,
        // while non-empty invalid names (e.g. `--configuration=BAD_UPPER`) fail closed on validation.
        let active_config_name = config_override
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.to_string())
            .or_else(|| {
                std::env::var("CLOUDSDK_ACTIVE_CONFIG_NAME")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
            })
            .or_else(|| {
                fs::read_to_string(config_dir.join("active_config"))
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or_else(|| "default".to_string());

        Self {
            config_dir,
            active_config_name,
            registry: std::sync::Arc::new(PropertyRegistry::new()),
        }
    }

    pub fn validate_active_config(&self) -> Result<()> {
        if self.active_config_name != "NONE" {
            validate_config_name(&self.active_config_name)?;
        }
        Ok(())
    }

    pub fn configurations_dir(&self) -> PathBuf {
        self.config_dir.join("configurations")
    }

    pub fn config_file_path(&self, name: &str) -> PathBuf {
        self.configurations_dir().join(format!("config_{name}"))
    }

    pub fn active_config_file(&self) -> PathBuf {
        self.config_file_path(&self.active_config_name)
    }

    pub fn ensure_default_config(&self) -> Result<()> {
        if self.active_config_name == "NONE" {
            return Err(GcloudError::CommandError {
                command: "gcloud.config".into(),
                message: "Configuration [NONE] cannot be modified.".into(),
            });
        }
        self.validate_active_config()?;
        let cfg_dir = self.configurations_dir();
        if !cfg_dir.exists() {
            fs::create_dir_all(&cfg_dir)?;
        }
        let default_file = self.config_file_path("default");
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&default_file)
        {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if fs::symlink_metadata(&default_file)
                    .map(|m| m.file_type().is_symlink())
                    .unwrap_or(false)
                {
                    return Err(GcloudError::CommandError {
                        command: "gcloud.config".into(),
                        message: format!(
                            "Refusing to follow symlink at configuration file [{}].",
                            default_file.display()
                        ),
                    });
                }
            }
            Err(e) => return Err(e.into()),
        }
        let active_path = self.config_dir.join("active_config");
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&active_path)
        {
            Ok(mut f) => {
                use std::io::Write;
                // Only initialize `active_config` with `"default"`, never persisting an ephemeral
                // `--configuration` / `CLOUDSDK_ACTIVE_CONFIG_NAME` override!
                f.write_all(b"default")?;
                f.sync_all()?;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if fs::symlink_metadata(&active_path)
                    .map(|m| m.file_type().is_symlink())
                    .unwrap_or(false)
                {
                    return Err(GcloudError::CommandError {
                        command: "gcloud.config".into(),
                        message: format!(
                            "Refusing to follow symlink at [{}].",
                            active_path.display()
                        ),
                    });
                }
            }
            Err(e) => return Err(e.into()),
        }
        Ok(())
    }

    fn atomic_write_file(path: &Path, bytes: &[u8]) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("config");
        let tmp_path = path.with_file_name(format!(
            ".{file_name}.tmp.{}.{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        let write_res = (|| -> Result<()> {
            use std::io::Write;
            let mut f = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp_path)?;
            f.write_all(bytes)?;
            f.sync_all()?;
            fs::rename(&tmp_path, path)?;
            Ok(())
        })();
        if write_res.is_err() {
            let _ = fs::remove_file(&tmp_path);
        }
        write_res
    }

    pub fn read_ini(path: &Path) -> BTreeMap<String, BTreeMap<String, String>> {
        let mut sections: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        let Ok(content) = fs::read_to_string(path) else {
            return sections;
        };
        let mut current_section = "core".to_string();
        for raw_line in content.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                current_section = line[1..line.len() - 1].trim().to_string();
                sections.entry(current_section.clone()).or_default();
                continue;
            }
            let delim_pos = match (line.find('='), line.find(':')) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (Some(a), None) => Some(a),
                (None, Some(b)) => Some(b),
                (None, None) => None,
            };
            if let Some(pos) = delim_pos {
                let k = line[..pos].trim().to_ascii_lowercase();
                let v = line[pos + 1..].trim().replace("%%", "%");
                if !k.is_empty() {
                    sections
                        .entry(current_section.clone())
                        .or_default()
                        .insert(k, v);
                }
            }
        }
        sections
    }

    pub fn write_ini(
        path: &Path,
        sections: &BTreeMap<String, BTreeMap<String, String>>,
    ) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut out = String::new();
        let mut first = true;
        for (sec, props) in sections {
            if !first {
                out.push('\n');
            }
            first = false;
            out.push_str(&format!("[{sec}]\n"));
            for (k, v) in props {
                let escaped = v.replace('%', "%%");
                out.push_str(&format!("{k} = {escaped}\n"));
            }
        }
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("config");
        let tmp_path = path.with_file_name(format!(
            ".{file_name}.tmp.{}.{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        let preserve_private = {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let existing_private = fs::metadata(path)
                    .map(|m| (m.permissions().mode() & 0o077) == 0)
                    .unwrap_or(false);
                let has_secret = sections
                    .get("proxy")
                    .is_some_and(|m| m.contains_key("password"));
                existing_private || has_secret
            }
            #[cfg(not(unix))]
            {
                false
            }
        };
        let write_res = (|| -> Result<()> {
            use std::io::Write;
            let mut opts = fs::OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            if preserve_private {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            let mut f = opts.open(&tmp_path)?;
            f.write_all(out.as_bytes())?;
            f.sync_all()?;
            fs::rename(&tmp_path, path)?;
            Ok(())
        })();
        if write_res.is_err() {
            let _ = fs::remove_file(&tmp_path);
        }
        write_res
    }

    pub fn get_property(&self, section: &str, name: &str, flags: &GlobalFlags) -> Option<String> {
        // 1. CLI flags take highest precedence
        match (section, name) {
            ("core", "project") if flags.project.is_some() => return flags.project.clone(),
            ("core", "account") if flags.account.is_some() => return flags.account.clone(),
            ("billing", "quota_project") if flags.billing_project.is_some() => {
                return flags.billing_project.clone();
            }
            ("auth", "access_token_file") if flags.access_token_file.is_some() => {
                return flags.access_token_file.clone();
            }
            ("auth", "impersonate_service_account")
                if flags.impersonate_service_account.is_some() =>
            {
                return flags.impersonate_service_account.clone();
            }
            ("core", "verbosity") if flags.verbosity.is_some() => return flags.verbosity.clone(),
            ("core", "user_output_enabled") if flags.user_output_enabled.is_some() => {
                return flags
                    .user_output_enabled
                    .map(|b| if b { "true" } else { "false" }.to_string());
            }
            ("core", "log_http") if flags.log_http.is_some() => {
                return flags
                    .log_http
                    .map(|b| if b { "true" } else { "false" }.to_string());
            }
            ("core", "disable_prompts") if flags.quiet => {
                return Some("True".to_string());
            }
            ("core", "trace_token") if flags.trace_token.is_some() => {
                return flags.trace_token.clone();
            }
            _ => {}
        }

        // 2. Environment variables: CLOUDSDK_<SECTION>_<NAME>
        // An explicit empty env var (`CLOUDSDK_FOO_BAR=""`) clears/overrides any persisted INI,
        // installation, or default value (matches upstream `core/properties`).
        let env_key = format!(
            "CLOUDSDK_{}_{}",
            section.to_ascii_uppercase(),
            name.to_ascii_uppercase()
        );
        if let Ok(val) = std::env::var(&env_key) {
            return Some(val);
        }

        // 3. Active configuration INI file
        if self.active_config_name != "NONE" && self.validate_active_config().is_ok() {
            let ini = Self::read_ini(&self.active_config_file());
            if let Some(sec_map) = ini.get(section)
                && let Some(val) = sec_map.get(name)
            {
                return Some(val.clone());
            }
        }

        // 3b. Installation-level properties file (<sdk_root>/properties)
        if let Some(sdk_root) = Self::find_sdk_root() {
            let inst_ini = Self::read_ini(&sdk_root.join("properties"));
            if let Some(sec_map) = inst_ini.get(section)
                && let Some(val) = sec_map.get(name)
            {
                return Some(val.clone());
            }
        }

        // 4. Default from registry
        self.registry
            .get(section, name)
            .and_then(|d| d.default)
            .map(|s| s.to_string())
    }

    pub fn get_explicit_property(
        &self,
        section: &str,
        name: &str,
        flags: &GlobalFlags,
    ) -> Option<String> {
        match (section, name) {
            ("core", "project") if flags.project.is_some() => return flags.project.clone(),
            ("core", "account") if flags.account.is_some() => return flags.account.clone(),
            ("billing", "quota_project") if flags.billing_project.is_some() => {
                return flags.billing_project.clone();
            }
            ("auth", "access_token_file") if flags.access_token_file.is_some() => {
                return flags.access_token_file.clone();
            }
            ("auth", "impersonate_service_account")
                if flags.impersonate_service_account.is_some() =>
            {
                return flags.impersonate_service_account.clone();
            }
            ("core", "verbosity") if flags.verbosity.is_some() => return flags.verbosity.clone(),
            ("core", "user_output_enabled") if flags.user_output_enabled.is_some() => {
                return flags
                    .user_output_enabled
                    .map(|b| if b { "true" } else { "false" }.to_string());
            }
            ("core", "log_http") if flags.log_http.is_some() => {
                return flags
                    .log_http
                    .map(|b| if b { "true" } else { "false" }.to_string());
            }
            ("core", "disable_prompts") if flags.quiet => {
                return Some("True".to_string());
            }
            ("core", "trace_token") if flags.trace_token.is_some() => {
                return flags.trace_token.clone();
            }
            _ => {}
        }

        let env_key = format!(
            "CLOUDSDK_{}_{}",
            section.to_ascii_uppercase(),
            name.to_ascii_uppercase()
        );
        if let Ok(val) = std::env::var(&env_key) {
            return Some(val);
        }

        if self.active_config_name != "NONE" && self.validate_active_config().is_ok() {
            let ini = Self::read_ini(&self.active_config_file());
            if let Some(val) = ini.get(section).and_then(|m| m.get(name)).cloned() {
                return Some(val);
            }
        }
        if let Some(sdk_root) = Self::find_sdk_root() {
            let inst_ini = Self::read_ini(&sdk_root.join("properties"));
            if let Some(val) = inst_ini.get(section).and_then(|m| m.get(name)).cloned() {
                return Some(val);
            }
        }
        None
    }

    pub fn get_bool(&self, section: &str, name: &str, flags: &GlobalFlags) -> bool {
        self.get_property(section, name, flags)
            .map(|v| {
                matches!(
                    v.trim().to_ascii_lowercase().as_str(),
                    "true" | "1" | "yes" | "y" | "on"
                )
            })
            .unwrap_or(false)
    }

    fn validate_ini_kv(section: &str, name: &str, value: &str) -> Result<()> {
        if section.contains('\n')
            || section.contains('\r')
            || name.contains('\n')
            || name.contains('\r')
            || value.contains('\n')
            || value.contains('\r')
        {
            return Err(GcloudError::CommandError {
                command: "gcloud.config.set".into(),
                message: "Property sections, names, and values may not contain newline characters."
                    .into(),
            });
        }
        if section.is_empty()
            || name.is_empty()
            || section.contains(['[', ']', '=', '#', ';'])
            || name.contains(['[', ']', '=', '#', ';'])
            || name.chars().any(char::is_whitespace)
        {
            return Err(GcloudError::CommandError {
                command: "gcloud.config.set".into(),
                message: format!("Invalid property name [{section}/{name}]."),
            });
        }
        let prop_spec = crate::upstream_properties::UPSTREAM_ALL_PROPERTIES
            .iter()
            .find(|p| p.section == section && p.name == name);
        if let Some(spec) = prop_spec {
            if let Some(validator) = spec.validator {
                Self::run_property_validator(validator, section, name, value)?;
            }
        } else if section == "api_endpoint_overrides" {
            Self::run_property_validator(
                crate::upstream_properties::PropertyValidator::EndpointOverride,
                section,
                name,
                value,
            )?;
        }
        if section == "core" && name == "universe_domain" && !is_valid_universe_domain(value.trim())
        {
            return Err(GcloudError::CommandError {
                command: "gcloud.config.set".into(),
                message: format!(
                    "Invalid value [{value}] for property [core/universe_domain]: must be a valid DNS hostname."
                ),
            });
        }
        Ok(())
    }

    fn run_property_validator(
        validator: crate::upstream_properties::PropertyValidator,
        section: &str,
        name: &str,
        value: &str,
    ) -> Result<()> {
        use crate::upstream_properties::PropertyValidator as PV;
        let err = |msg: String| GcloudError::CommandError {
            command: "gcloud.config.set".into(),
            message: msg,
        };
        match validator {
            PV::Project => {
                if value.is_empty() {
                    return Err(err(
                        "The project property is set to the empty string, which is invalid.".into(),
                    ));
                }
                if !is_valid_project_id(value) {
                    return Err(err(format!(
                        "Invalid value [{value}] for property [core/project]: Project IDs must be lowercase letters, digits, or hyphens (with optional domain prefix)."
                    )));
                }
            }
            PV::EndpointOverride => {
                if !is_valid_endpoint_override(value) {
                    return Err(err(format!(
                        "The endpoint_overrides property must be an absolute URI beginning with http:// or https:// and ending with a trailing '/'. [{value}] is not a valid endpoint override."
                    )));
                }
            }
            PV::StorageGrpcEndpointOverride => {
                if !is_valid_storage_grpc_endpoint_override(value) {
                    return Err(err(format!(
                        "The endpoint_overrides property must be an absolute URI (http:// or https:// ending with '/'), a gRPC Target (dns:///, google-c2p:///), or a valid hostname:port. [{value}] is not a valid endpoint override."
                    )));
                }
            }
            PV::ExistingAbsoluteFilepath => {
                let p = Path::new(value);
                if !p.is_file() {
                    return Err(err("The provided path must exist.".into()));
                }
                if !p.is_absolute() {
                    return Err(err("The provided path must be absolute.".into()));
                }
            }
            PV::UserAgentHeaderValue => {
                if value.trim().is_empty() {
                    return Err(err("Value cannot be empty or whitespace only.".into()));
                }
                if value.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0) {
                    return Err(err(
                        "Value cannot contain newline or control characters.".into()
                    ));
                }
                if !value.is_ascii() {
                    return Err(err("Value must contain only ASCII characters.".into()));
                }
            }
            PV::AccessPolicy => {
                if value.is_empty() || !value.chars().all(|c| c.is_ascii_digit()) {
                    return Err(err(
                        "The access_context_manager.policy property must be set to the policy number, not a string.".into(),
                    ));
                }
            }
            PV::AccessContextManagerOrganization => {
                if value.is_empty() || !value.chars().all(|c| c.is_ascii_digit()) {
                    return Err(err(
                        "The access_context_manager.organization property must be set to the organization ID number, not a string.".into(),
                    ));
                }
            }
            PV::BuildTimeout => {
                if !is_valid_positive_duration(value) {
                    return Err(err("Timeout must be a positive time duration.".into()));
                }
            }
            PV::HumanReadableByteAmount => {
                if !is_valid_human_readable_byte_amount(value) {
                    return Err(err(format!(
                        "Invalid value [{value}] for property [{section}/{name}]: expected a human-readable byte amount (e.g., 100MiB)."
                    )));
                }
            }
            PV::Integer => match value.trim().parse::<i64>() {
                Ok(n) if n >= 0 => {}
                Ok(_) => {
                    return Err(err(format!(
                        "The value [{value}] is not valid. Only integer values greater than or equal to 0 are allowed."
                    )));
                }
                Err(_) => {
                    return Err(err(format!(
                        "The value [{value}] is not valid. Only integer values are allowed."
                    )));
                }
            },
            PV::PositiveInteger => match value.trim().parse::<i64>() {
                Ok(n) if n > 0 => {}
                Ok(_) => {
                    return Err(err(format!(
                        "The value [{value}] is not valid. Only positive integer values are allowed."
                    )));
                }
                Err(_) => {
                    return Err(err(format!(
                        "The value [{value}] is not valid. Only integer values are allowed."
                    )));
                }
            },
        }
        Ok(())
    }

    pub fn set_property(&self, section: &str, name: &str, value: &str) -> Result<()> {
        Self::validate_ini_kv(section, name, value)?;
        if self.active_config_name == "NONE" {
            return Err(GcloudError::CommandError {
                command: "gcloud.config.set".into(),
                message: "Properties in configuration [NONE] cannot be set.".into(),
            });
        }
        self.validate_active_config()?;
        let path = self.active_config_file();
        if self.active_config_name != "default" && !path.exists() {
            return Err(GcloudError::CommandError {
                command: "gcloud.config.set".into(),
                message: format!(
                    "Cannot set property in configuration [{}], it does not exist.",
                    self.active_config_name
                ),
            });
        }
        if self.active_config_name == "default" {
            self.ensure_default_config()?;
        }
        let mut ini = Self::read_ini(&path);
        ini.entry(section.to_string())
            .or_default()
            .insert(name.to_string(), value.to_string());
        Self::write_ini(&path, &ini)
    }

    pub fn set_installation_property(&self, section: &str, name: &str, value: &str) -> Result<()> {
        Self::validate_ini_kv(section, name, value)?;
        let root = Self::find_sdk_root().ok_or_else(|| GcloudError::CommandError {
            command: "gcloud.config.set".into(),
            message: "Unable to locate Google Cloud SDK installation directory.".into(),
        })?;
        let path = root.join("properties");
        let mut ini = Self::read_ini(&path);
        ini.entry(section.to_string())
            .or_default()
            .insert(name.to_string(), value.to_string());
        Self::write_ini(&path, &ini)
    }

    pub fn unset_installation_property(&self, section: &str, name: &str) -> Result<bool> {
        let root = Self::find_sdk_root().ok_or_else(|| GcloudError::CommandError {
            command: "gcloud.config.unset".into(),
            message: "Unable to locate Google Cloud SDK installation directory.".into(),
        })?;
        let path = root.join("properties");
        let mut ini = Self::read_ini(&path);
        let removed = ini.get_mut(section).and_then(|m| m.remove(name)).is_some();
        if removed {
            Self::write_ini(&path, &ini)?;
        }
        Ok(removed)
    }

    pub fn unset_property(&self, section: &str, name: &str) -> Result<bool> {
        if self.active_config_name == "NONE" {
            return Err(GcloudError::CommandError {
                command: "gcloud.config.unset".into(),
                message: "Properties in configuration [NONE] cannot be unset.".into(),
            });
        }
        self.validate_active_config()?;
        let path = self.active_config_file();
        if self.active_config_name != "default" && !path.exists() {
            return Err(GcloudError::CommandError {
                command: "gcloud.config.unset".into(),
                message: format!(
                    "Cannot unset property in configuration [{}], it does not exist.",
                    self.active_config_name
                ),
            });
        }
        let mut ini = Self::read_ini(&path);
        let removed = ini.get_mut(section).and_then(|m| m.remove(name)).is_some();
        if removed {
            Self::write_ini(&path, &ini)?;
        }
        Ok(removed)
    }

    /// Locate an installed Google Cloud SDK root directory (for `<sdk_root>/properties`,
    /// `.install/*.snapshot.json`, and `gcloud info` installation metadata).
    pub fn find_sdk_root() -> Option<PathBuf> {
        fn is_sdk_dir(p: &Path) -> bool {
            (p.join("properties").is_file() && p.join(".install").is_dir())
                || p.join("lib/googlecloudsdk").is_dir()
                || (p.join("VERSION").is_file() && p.join("bin/gcloud").exists())
        }

        fn check_ancestors_for_sdk(path: &Path) -> Option<PathBuf> {
            let mut cur = path.to_path_buf();
            for _ in 0..5 {
                if is_sdk_dir(&cur) {
                    return Some(cur);
                }
                let nested = cur.join("google-cloud-sdk");
                if is_sdk_dir(&nested) {
                    return Some(nested);
                }
                if !cur.pop() {
                    break;
                }
            }
            None
        }

        fn resolve_from_binary(candidate: &Path, depth: usize) -> Option<PathBuf> {
            if depth > 4 {
                return None;
            }
            let real = fs::canonicalize(candidate).ok()?;
            if let Some(found) = check_ancestors_for_sdk(&real) {
                return Some(found);
            }
            // Follow distro/Nix/container shell wrapper scripts (e.g. `/usr/bin/gcloud` or
            // `/run/current-system/sw/bin/gcloud` exec'ing `/nix/store/.../bin/gcloud`)
            if let Ok(meta) = fs::metadata(&real)
                && meta.len() <= 32_768
                && let Ok(script) = fs::read_to_string(&real)
            {
                for line in script.lines() {
                    if line.trim_start().starts_with('#') {
                        continue;
                    }
                    for token in line.split(|c: char| {
                        c.is_whitespace() || matches!(c, '"' | '\'' | '=' | ';' | '(' | ')' | '`')
                    }) {
                        if !token.starts_with('/') {
                            continue;
                        }
                        if token.contains("google-cloud-sdk")
                            || token.ends_with("/gcloud")
                            || token.ends_with("/.gcloud-wrapped")
                        {
                            let p = Path::new(token);
                            if p == real {
                                continue;
                            }
                            if let Ok(canon) = fs::canonicalize(p)
                                && let Some(found) = check_ancestors_for_sdk(&canon)
                            {
                                return Some(found);
                            }
                            if let Some(found) = check_ancestors_for_sdk(p) {
                                return Some(found);
                            }
                            if p.is_file()
                                && let Some(found) = resolve_from_binary(p, depth + 1)
                            {
                                return Some(found);
                            }
                        }
                    }
                }
            }
            None
        }

        for env_key in ["GCLOUD_SDK_ROOT", "CLOUDSDK_ROOT_DIR"] {
            if let Ok(root) = std::env::var(env_key)
                && !root.is_empty()
            {
                let p = PathBuf::from(root);
                if p.exists() {
                    return Some(p);
                }
            }
        }
        let mut found_gcloud_on_path = false;
        if let Ok(path_env) = std::env::var("PATH") {
            for dir in std::env::split_paths(&path_env) {
                let candidate = dir.join("gcloud");
                if candidate.exists() {
                    found_gcloud_on_path = true;
                    if let Some(sdk) = resolve_from_binary(&candidate, 0) {
                        return Some(sdk);
                    }
                }
            }
        }
        if found_gcloud_on_path {
            for std_dir in [
                "/usr/lib/google-cloud-sdk",
                "/usr/share/google-cloud-sdk",
                "/opt/google-cloud-sdk",
                "/snap/google-cloud-cli/current",
            ] {
                let p = PathBuf::from(std_dir);
                if is_sdk_dir(&p) {
                    return Some(p);
                }
            }
        }
        None
    }

    pub fn list_effective_properties_opt(
        &self,
        flags: &GlobalFlags,
        include_all: bool,
    ) -> BTreeMap<String, BTreeMap<String, Option<String>>> {
        let mut props: BTreeMap<String, BTreeMap<String, Option<String>>> = BTreeMap::new();

        // 1. Installation-level properties (<sdk_root>/properties)
        if let Some(sdk_root) = Self::find_sdk_root() {
            for (sec, map) in Self::read_ini(&sdk_root.join("properties")) {
                let sec_map = props.entry(sec).or_default();
                for (k, v) in map {
                    sec_map.insert(k, Some(v));
                }
            }
        }

        // 2. Active configuration INI file
        if self.active_config_name != "NONE" && self.validate_active_config().is_ok() {
            for (sec, map) in Self::read_ini(&self.active_config_file()) {
                let sec_map = props.entry(sec).or_default();
                for (k, v) in map {
                    sec_map.insert(k, Some(v));
                }
            }
        }

        // 3. Apply CLOUDSDK_* environment overrides for known properties/override sections
        // (including empty strings, which override persisted INI values to `""`).
        for (k, v) in std::env::vars() {
            if let Some(rest) = k.strip_prefix("CLOUDSDK_") {
                if rest == "CONFIG"
                    || rest == "ACTIVE_CONFIG_NAME"
                    || rest == "PYTHON"
                    || rest == "AUTH_ACCESS_TOKEN"
                {
                    continue;
                }
                if let Some((sec, name)) = split_env_property(rest)
                    && self.registry.is_valid_property(&sec, &name)
                {
                    props.entry(sec).or_default().insert(name, Some(v));
                }
            }
        }

        // 4. CLI flags
        if let Some(p) = &flags.project {
            props
                .entry("core".into())
                .or_default()
                .insert("project".into(), Some(p.clone()));
        }
        if let Some(a) = &flags.account {
            props
                .entry("core".into())
                .or_default()
                .insert("account".into(), Some(a.clone()));
        }
        if let Some(atf) = &flags.access_token_file {
            props
                .entry("auth".into())
                .or_default()
                .insert("access_token_file".into(), Some(atf.clone()));
        }
        if let Some(b) = &flags.billing_project {
            props
                .entry("billing".into())
                .or_default()
                .insert("quota_project".into(), Some(b.clone()));
        }
        if let Some(imp) = &flags.impersonate_service_account {
            props
                .entry("auth".into())
                .or_default()
                .insert("impersonate_service_account".into(), Some(imp.clone()));
        }
        if let Some(v) = &flags.verbosity {
            props
                .entry("core".into())
                .or_default()
                .insert("verbosity".into(), Some(v.clone()));
        }
        if let Some(lh) = flags.log_http {
            props.entry("core".into()).or_default().insert(
                "log_http".into(),
                Some(if lh { "true" } else { "false" }.into()),
            );
        }
        if let Some(tt) = &flags.trace_token {
            props
                .entry("core".into())
                .or_default()
                .insert("trace_token".into(), Some(tt.clone()));
        }
        if let Some(uoe) = flags.user_output_enabled {
            props.entry("core".into()).or_default().insert(
                "user_output_enabled".into(),
                Some(if uoe { "true" } else { "false" }.into()),
            );
        }
        if flags.quiet {
            props
                .entry("core".into())
                .or_default()
                .insert("disable_prompts".into(), Some("True".into()));
        }

        if include_all {
            for spec in crate::upstream_properties::UPSTREAM_ALL_PROPERTIES {
                if spec.is_hidden {
                    continue;
                }
                props
                    .entry(spec.section.to_string())
                    .or_default()
                    .entry(spec.name.to_string())
                    .or_insert(None);
            }
        }

        props.retain(|_, m| !m.is_empty());
        props
    }

    pub fn list_effective_properties(
        &self,
        flags: &GlobalFlags,
        include_all: bool,
    ) -> BTreeMap<String, BTreeMap<String, String>> {
        self.list_effective_properties_opt(flags, include_all)
            .into_iter()
            .map(|(sec, m)| {
                let inner = m
                    .into_iter()
                    .map(|(k, v)| (k, v.unwrap_or_else(|| "(unset)".to_string())))
                    .collect();
                (sec, inner)
            })
            .collect()
    }

    pub fn list_configurations(&self) -> Vec<ConfigurationInfo> {
        let mut out = Vec::new();
        let cfg_dir = self.configurations_dir();
        if let Ok(entries) = fs::read_dir(&cfg_dir) {
            for e in entries.flatten() {
                let fname = e.file_name().to_string_lossy().to_string();
                if let Some(name) = fname.strip_prefix("config_")
                    && validate_config_name(name).is_ok()
                {
                    let props = Self::read_ini(&e.path());
                    out.push(ConfigurationInfo {
                        name: name.to_string(),
                        is_active: name == self.active_config_name,
                        properties: props,
                    });
                }
            }
        }
        if out.is_empty() && self.active_config_name == "default" {
            out.push(ConfigurationInfo {
                name: "default".to_string(),
                is_active: true,
                properties: BTreeMap::new(),
            });
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }

    pub fn create_configuration(&self, name: &str, activate: bool) -> Result<()> {
        validate_config_name(name)?;
        let path = self.config_file_path(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        // Atomic O_CREAT|O_EXCL prevents TOCTOU races and dangling-symlink arbitrary file creation.
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                return Err(GcloudError::CommandError {
                    command: "gcloud.config.configurations.create".into(),
                    message: format!("Cannot create configuration [{name}], it already exists."),
                });
            }
            Err(e) => return Err(e.into()),
        }
        if activate {
            self.activate_configuration(name)?;
        }
        Ok(())
    }

    pub fn activate_configuration(&self, name: &str) -> Result<()> {
        if name == "NONE" {
            Self::atomic_write_file(&self.config_dir.join("active_config"), b"NONE")?;
            return Ok(());
        }
        validate_config_name(name)?;
        let path = self.config_file_path(name);
        if !path.exists() {
            return Err(GcloudError::CommandError {
                command: "gcloud.config.configurations.activate".into(),
                message: format!("Cannot activate configuration [{name}], it does not exist."),
            });
        }
        Self::atomic_write_file(&self.config_dir.join("active_config"), name.as_bytes())?;
        Ok(())
    }

    pub fn can_delete_configuration(&self, name: &str) -> Result<()> {
        validate_config_name(name)?;
        let persisted_active = fs::read_to_string(self.config_dir.join("active_config"))
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if name == self.active_config_name
            || persisted_active.as_deref() == Some(name)
            || (persisted_active.is_none() && name == "default")
        {
            return Err(GcloudError::CommandError {
                command: "gcloud.config.configurations.delete".into(),
                message: format!(
                    "Deleting named configuration failed because configuration [{name}] is set as active. Use `gcloud config configurations activate` to change the active configuration."
                ),
            });
        }
        let path = self.config_file_path(name);
        if !path.exists() {
            return Err(GcloudError::CommandError {
                command: "gcloud.config.configurations.delete".into(),
                message: format!("Cannot delete configuration [{name}], it does not exist."),
            });
        }
        Ok(())
    }

    pub fn delete_configuration(&self, name: &str) -> Result<()> {
        self.can_delete_configuration(name)?;
        fs::remove_file(self.config_file_path(name))?;
        Ok(())
    }

    pub fn rename_configuration(&self, old_name: &str, new_name: &str) -> Result<()> {
        validate_config_name(old_name)?;
        validate_config_name(new_name)?;
        let persisted_active = fs::read_to_string(self.config_dir.join("active_config"))
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if old_name == self.active_config_name {
            return Err(GcloudError::CommandError {
                command: "gcloud.config.configurations.rename".into(),
                message: format!(
                    "Cannot rename configuration [{old_name}], it is the currently active configuration."
                ),
            });
        }
        if persisted_active.as_deref() == Some(old_name)
            || (persisted_active.is_none() && old_name == "default")
        {
            return Err(GcloudError::CommandError {
                command: "gcloud.config.configurations.rename".into(),
                message: format!(
                    "Cannot rename configuration [{old_name}], it is currently set as the active configuration in your gcloud properties."
                ),
            });
        }
        let old_path = self.config_file_path(old_name);
        let new_path = self.config_file_path(new_name);
        if !old_path.exists() {
            return Err(GcloudError::CommandError {
                command: "gcloud.config.configurations.rename".into(),
                message: format!("Cannot rename configuration [{old_name}], it does not exist."),
            });
        }
        if new_path.exists() {
            return Err(GcloudError::CommandError {
                command: "gcloud.config.configurations.rename".into(),
                message: format!("Cannot rename to [{new_name}], it already exists."),
            });
        }
        fs::rename(&old_path, &new_path)?;
        Ok(())
    }
}

/// Match upstream `core/properties/validators.py:ProjectValidator` (`_VALID_PROJECT_REGEX`):
/// `^(?:(?:[-a-z0-9]{1,63}\.)*(?:[a-z](?:[-a-z0-9]{0,61}[a-z0-9])?):)?(?:[a-z0-9](?:[-a-z0-9]{0,61}[a-z0-9])?)$`
fn is_valid_project_id(s: &str) -> bool {
    let is_id_part = |p: &str| -> bool {
        let b = p.as_bytes();
        if b.is_empty() || b.len() > 63 {
            return false;
        }
        let first = b[0];
        let last = b[b.len() - 1];
        (first.is_ascii_lowercase() || first.is_ascii_digit())
            && (last.is_ascii_lowercase() || last.is_ascii_digit())
            && b.iter()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
    };
    if let Some((domain, id)) = s.split_once(':') {
        if domain.is_empty() || !is_id_part(id) {
            return false;
        }
        let labels: Vec<&str> = domain.split('.').collect();
        if labels.is_empty() {
            return false;
        }
        let last_label = labels[labels.len() - 1];
        let last_b = last_label.as_bytes();
        if last_b.is_empty()
            || last_b.len() > 63
            || !last_b[0].is_ascii_lowercase()
            || !(last_b[last_b.len() - 1].is_ascii_lowercase()
                || last_b[last_b.len() - 1].is_ascii_digit())
            || !last_b
                .iter()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
        {
            return false;
        }
        for &lbl in &labels[..labels.len() - 1] {
            let lb = lbl.as_bytes();
            if lb.is_empty()
                || lb.len() > 63
                || !lb
                    .iter()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
            {
                return false;
            }
        }
        true
    } else {
        is_id_part(s)
    }
}

fn is_valid_universe_domain(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('.')
        && !s.ends_with('.')
        && !s.contains("..")
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
}

fn validate_config_name(name: &str) -> Result<()> {
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        || !name.chars().next().unwrap().is_ascii_lowercase()
    {
        return Err(GcloudError::Message(format!(
            "Invalid name [{name}] for a configuration. Except for special cases (NONE), configuration names start with a lower case letter and contain only lower case letters a-z, digits 0-9, and hyphens '-'."
        )));
    }
    Ok(())
}

fn split_env_property(rest: &str) -> Option<(String, String)> {
    // Match all 18 upstream multi-word section prefixes (longest-first).
    for sec in crate::upstream_properties::UPSTREAM_MULTI_SECTIONS {
        let upper = sec.to_ascii_uppercase();
        if let Some(after_sec) = rest.strip_prefix(&upper)
            && let Some(prop) = after_sec.strip_prefix('_')
        {
            if prop.is_empty() {
                return None;
            }
            return Some(((*sec).to_string(), prop.to_ascii_lowercase()));
        }
    }
    if let Some((sec, prop)) = rest.split_once('_') {
        if sec.is_empty() || prop.is_empty() {
            return None;
        }
        return Some((sec.to_ascii_lowercase(), prop.to_ascii_lowercase()));
    }
    None
}

#[derive(Debug, Clone)]
pub struct RuntimeContext {
    pub config: ConfigStore,
    pub flags: GlobalFlags,
    pub invocation_id: String,
    pub sdk_version: String,
    pub command_dot_path: String,
    pub extra_env: IndexMap<String, String>,
}

impl RuntimeContext {
    pub fn new(flags: GlobalFlags, command_dot_path: String) -> Self {
        let config = ConfigStore::open(flags.configuration.as_deref());
        let invocation_id = std::env::var("GCLOUD_RS_INVOCATION_ID")
            .ok()
            .filter(|s| s.len() == 32)
            .unwrap_or_else(|| uuid::Uuid::new_v4().simple().to_string());
        let sdk_version = std::env::var("GCLOUD_RS_SDK_VERSION")
            .unwrap_or_else(|_| DEFAULT_SDK_VERSION.to_string());
        Self {
            config,
            flags,
            invocation_id,
            sdk_version,
            command_dot_path,
            extra_env: IndexMap::new(),
        }
    }

    pub fn project(&self) -> Option<String> {
        self.config
            .get_property("core", "project", &self.flags)
            .filter(|s| !s.trim().is_empty())
    }

    pub fn require_project(&self) -> Result<String> {
        self.project().ok_or_else(|| GcloudError::CommandError {
            command: self.command_dot_path.clone(),
            message: "The required property [project] is not currently set.\nIt can be set on a per-command basis by re-running your command with the [--project] flag.\n\nYou may set it for your current workspace by running:\n\n  $ gcloud config set project VALUE\n\nor it can be set temporarily by the environment variable [CLOUDSDK_CORE_PROJECT]".into(),
        })
    }

    pub fn account(&self) -> Option<String> {
        self.config
            .get_property("core", "account", &self.flags)
            .filter(|s| !s.trim().is_empty())
    }

    pub fn validated_universe_domain(&self) -> Result<String> {
        match self
            .config
            .get_property("core", "universe_domain", &self.flags)
        {
            None => Ok("googleapis.com".to_string()),
            Some(raw) => {
                let s = raw.trim().to_string();
                if s.is_empty() {
                    Ok("googleapis.com".to_string())
                } else if is_valid_universe_domain(&s) {
                    Ok(s)
                } else {
                    Err(GcloudError::CommandError {
                        command: self.command_dot_path.clone(),
                        message: format!(
                            "Invalid value [{raw}] for property [core/universe_domain]: must be a valid DNS hostname."
                        ),
                    })
                }
            }
        }
    }

    pub fn universe_domain(&self) -> String {
        self.validated_universe_domain()
            .unwrap_or_else(|_| "googleapis.com".to_string())
    }

    pub fn api_endpoint_override(&self, api_name: &str) -> Option<String> {
        self.config
            .get_property("api_endpoint_overrides", api_name, &self.flags)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    pub fn resolve_api_base_url(&self, api_name: &str, default_base: &str) -> String {
        if let Some(ov) = self.api_endpoint_override(api_name) {
            if ov.ends_with('/') {
                ov
            } else {
                format!("{ov}/")
            }
        } else {
            let universe = self.universe_domain();
            let url = if universe != "googleapis.com" {
                if let Some((scheme, rest)) = default_base.split_once("://") {
                    let (authority, tail) = rest
                        .find('/')
                        .map(|i| (&rest[..i], &rest[i..]))
                        .unwrap_or((rest, ""));
                    let new_auth = authority.replace("googleapis.com", &universe);
                    format!("{scheme}://{new_auth}{tail}")
                } else {
                    default_base.replace("googleapis.com", &universe)
                }
            } else {
                default_base.to_string()
            };
            if url.ends_with('/') {
                url
            } else {
                format!("{url}/")
            }
        }
    }

    pub fn user_output_enabled(&self) -> bool {
        self.config
            .get_bool("core", "user_output_enabled", &self.flags)
    }

    /// Build exact Python gcloud User-Agent string for 100% wire parity.
    pub fn build_user_agent(&self) -> String {
        let os_release = read_kernel_release();
        let os_name = match std::env::consts::OS {
            "linux" => "LINUX",
            "macos" => "MACOSX",
            "windows" => "WINDOWS",
            other => other,
        };
        let os_pretty = match std::env::consts::OS {
            "linux" => "Linux",
            "macos" => "Darwin",
            "windows" => "Windows",
            other => other,
        };
        let arch = match std::env::consts::ARCH {
            "x86_64" => "x86_64",
            "aarch64" => "arm64",
            other => other,
        };
        let interactive = if std::io::stdin().is_terminal() && std::io::stdout().is_terminal() {
            "True"
        } else {
            "False"
        };
        let from_script = if is_run_from_shell_script() {
            "True"
        } else {
            "False"
        };
        let term = std::env::var("TERM").unwrap_or_else(|_| "dumb".to_string());
        let term = if term.is_empty() {
            "dumb".to_string()
        } else {
            term
        };

        // Detect agent-name fragment identically to Python gcloud if set or running under an agent
        let agent_fragment = if let Ok(agent) = std::env::var("GCLOUD_RS_AGENT_NAME") {
            if agent.is_empty() {
                String::new()
            } else {
                format!(" agent-name/{agent}")
            }
        } else if std::env::var("ANTIGRAVITY_AGENT").is_ok()
            || std::env::var("AGY_SESSION_ID").is_ok()
            || std::env::var("PATH")
                .map(|p| p.contains("antigravity"))
                .unwrap_or(false)
        {
            " agent-name/antigravity".to_string()
        } else {
            String::new()
        };

        let runtime_fragment = if let Ok(py_ver) = std::env::var("GCLOUD_RS_COMPAT_PYTHON_VERSION")
        {
            format!("python/{py_ver}")
        } else {
            format!("gl-rust/{}", env!("CARGO_PKG_VERSION"))
        };

        let env_name = self
            .config
            .get_property("metrics", "environment", &self.flags)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "None".to_string());
        let env_ver = self
            .config
            .get_property("metrics", "environment_version", &self.flags)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "None".to_string());
        let os_ver_short = os_release.split('-').next().unwrap_or(&os_release);

        let req_attr = self
            .config
            .get_property("metrics", "request_attribution", &self.flags)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(|s| format!(" {s}"))
            .unwrap_or_default();

        format!(
            "google-cloud-sdk gcloud/{}{} command/{} invocation-id/{} environment/{} environment-version/{} client-os/{} client-os-ver/{} client-pltf-arch/{} interactive/{} from-script/{} {} term/{}  ({} {}){}",
            self.sdk_version,
            agent_fragment,
            self.command_dot_path,
            self.invocation_id,
            env_name,
            env_ver,
            os_name,
            os_ver_short,
            arch,
            interactive,
            from_script,
            runtime_fragment,
            term,
            os_pretty,
            os_release,
            req_attr
        )
    }
}

fn is_valid_netloc_host(host: &str) -> bool {
    if host.is_empty() {
        return false;
    }
    // IPv6 literal (with or without brackets)
    let stripped_v6 = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host);
    if stripped_v6.contains(':')
        && stripped_v6
            .chars()
            .all(|c| c.is_ascii_hexdigit() || c == ':')
        && stripped_v6.chars().any(|c| c.is_ascii_hexdigit())
    {
        return true;
    }
    // IPv4 address
    let parts: Vec<&str> = host.split('.').collect();
    if parts.len() == 4
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.len() <= 3 && p.chars().all(|c| c.is_ascii_digit()))
    {
        return true;
    }
    // Domain name or localhost: starts with alnum, length >= 2, chars in [A-Za-z0-9-.]
    let bytes = host.as_bytes();
    bytes.len() >= 2
        && bytes[0].is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'-' || *b == b'.')
}

fn split_host_and_optional_port(authority: &str) -> Option<(&str, Option<&str>)> {
    if authority.is_empty() {
        return None;
    }
    if let Some(rest) = authority.strip_prefix('[') {
        let close = rest.find(']')?;
        let host = &authority[..=close + 1];
        let after = &rest[close + 1..];
        if after.is_empty() {
            return Some((host, None));
        }
        let port = after.strip_prefix(':')?;
        if port.is_empty() || !port.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        return Some((host, Some(port)));
    }
    // If multiple colons, treat as bare IPv6 without port
    let colon_count = authority.bytes().filter(|&b| b == b':').count();
    if colon_count > 1 {
        return Some((authority, None));
    }
    if let Some((h, p)) = authority.split_once(':') {
        if p.is_empty() || !p.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        return Some((h, Some(p)));
    }
    Some((authority, None))
}

fn is_valid_endpoint_override(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    let rest = if lower.starts_with("https://") {
        &value[8..]
    } else if lower.starts_with("http://") {
        &value[7..]
    } else {
        return false;
    };
    let Some(slash_idx) = rest.find(['/', '?']) else {
        return false;
    };
    let authority = &rest[..slash_idx];
    let tail = &rest[slash_idx..];
    if !tail.ends_with('/') || tail.chars().any(char::is_whitespace) {
        return false;
    }
    let Some((host, _port)) = split_host_and_optional_port(authority) else {
        return false;
    };
    is_valid_netloc_host(host)
}

fn is_valid_storage_grpc_endpoint_override(value: &str) -> bool {
    if is_valid_endpoint_override(value) {
        return true;
    }
    let lower = value.to_ascii_lowercase();
    if let Some(rest) = lower
        .strip_prefix("dns:///")
        .or_else(|| lower.strip_prefix("google-c2p:///"))
    {
        let orig_rest = &value[value.len() - rest.len()..];
        let (authority, tail) = match orig_rest.find(['/', '?']) {
            Some(idx) => (&orig_rest[..idx], Some(&orig_rest[idx..])),
            None => (orig_rest, None),
        };
        if let Some(t) = tail
            && (!t.ends_with('/') || t.chars().any(char::is_whitespace))
        {
            return false;
        }
        if let Some((host, _)) = split_host_and_optional_port(authority) {
            return is_valid_netloc_host(host);
        }
        return false;
    }
    // Pure gRPC: host:port
    if let Some((host, Some(_port))) = split_host_and_optional_port(value) {
        return is_valid_netloc_host(host);
    }
    false
}

/// Parse an upstream `times.ParseDuration` shorthand or ISO-8601 duration into signed seconds.
/// Supports optional leading `+`/`-`, ISO-8601 (`P[nY][nM][nW][nD][T[nH][nM][nS]]`),
/// and shorthand (`10`, `30s`, `2m`, `1h30m`, `500ms`, `1d`, etc.).
pub fn parse_duration_seconds(raw: &str, default_suffix: &str) -> std::result::Result<f64, String> {
    let s = raw.trim();
    if s.is_empty() {
        return Err("Duration cannot be empty.".into());
    }
    let (sign, body) = if let Some(rest) = s.strip_prefix('-') {
        (-1.0f64, rest)
    } else if let Some(rest) = s.strip_prefix('+') {
        (1.0f64, rest)
    } else {
        (1.0f64, s)
    };
    if body.is_empty() {
        return Err(format!("Invalid duration [{raw}]."));
    }
    let upper = body.to_ascii_uppercase();
    if let Some(iso) = upper.strip_prefix('P') {
        if iso.is_empty() || iso == "T" {
            return Err(format!("Invalid ISO-8601 duration [{raw}]."));
        }
        let mut total = 0.0f64;
        let mut in_time = false;
        let mut num_buf = String::new();
        let mut any_unit = false;
        for ch in iso.chars() {
            if ch == 'T' {
                if in_time || !num_buf.is_empty() {
                    return Err(format!("Invalid ISO-8601 duration [{raw}]."));
                }
                in_time = true;
                continue;
            }
            if ch.is_ascii_digit() || ch == '.' {
                num_buf.push(ch);
                continue;
            }
            if num_buf.is_empty() {
                return Err(format!(
                    "Duration unit '{ch}' must be preceded by a number."
                ));
            }
            let val: f64 = num_buf
                .parse()
                .map_err(|_| format!("Invalid number '{num_buf}' in duration [{raw}]."))?;
            num_buf.clear();
            let mult = match (in_time, ch) {
                (false, 'Y') => 365.0 * 86400.0,
                (false, 'M') => 30.0 * 86400.0,
                (false, 'W') => 7.0 * 86400.0,
                (false, 'D') => 86400.0,
                (true, 'H') => 3600.0,
                (true, 'M') => 60.0,
                (true, 'S') => 1.0,
                _ => {
                    return Err(format!("Unknown duration unit '{ch}' in [{raw}]."));
                }
            };
            total += val * mult;
            any_unit = true;
        }
        if !num_buf.is_empty() || !any_unit {
            return Err(format!("Invalid ISO-8601 duration [{raw}]."));
        }
        return Ok(sign * total);
    }

    // Bare number -> use default_suffix
    if body.chars().all(|c| c.is_ascii_digit() || c == '.') {
        let val: f64 = body
            .parse()
            .map_err(|_| format!("Invalid duration [{raw}]."))?;
        let mult = duration_unit_mult(default_suffix)
            .ok_or_else(|| format!("Invalid default suffix [{default_suffix}]."))?;
        return Ok(sign * val * mult);
    }

    // Shorthand like `2m`, `1h30m`, `500ms`, `1.5s`
    let mut total = 0.0f64;
    let mut chars = body.chars().peekable();
    let mut any = false;
    while let Some(&c) = chars.peek() {
        if c.is_ascii_whitespace() {
            chars.next();
            continue;
        }
        let mut num_buf = String::new();
        while let Some(&ch) = chars.peek() {
            if ch.is_ascii_digit() || ch == '.' {
                num_buf.push(ch);
                chars.next();
            } else {
                break;
            }
        }
        let mut unit_buf = String::new();
        while let Some(&ch) = chars.peek() {
            if ch.is_ascii_alphabetic() {
                unit_buf.push(ch);
                chars.next();
            } else {
                break;
            }
        }
        if num_buf.is_empty() {
            let bad = if unit_buf.is_empty() {
                chars.next().map(|x| x.to_string()).unwrap_or_default()
            } else {
                unit_buf
            };
            return Err(format!(
                "Duration unit '{bad}' must be preceded by a number."
            ));
        }
        let val: f64 = num_buf
            .parse()
            .map_err(|_| format!("Invalid number '{num_buf}' in duration [{raw}]."))?;
        let unit_str = if unit_buf.is_empty() {
            default_suffix
        } else {
            unit_buf.as_str()
        };
        let mult = duration_unit_mult(unit_str)
            .ok_or_else(|| format!("Unknown duration unit '{unit_str}' in [{raw}]."))?;
        total += val * mult;
        any = true;
    }
    if !any {
        return Err(format!("Invalid duration [{raw}]."));
    }
    Ok(sign * total)
}

fn duration_unit_mult(unit: &str) -> Option<f64> {
    match unit.to_ascii_lowercase().as_str() {
        "ns" => Some(1e-9),
        "us" => Some(1e-6),
        "ms" => Some(1e-3),
        "s" => Some(1.0),
        "m" => Some(60.0),
        "h" => Some(3600.0),
        "d" => Some(86400.0),
        "w" => Some(7.0 * 86400.0),
        "y" => Some(365.0 * 86400.0),
        _ => None,
    }
}

fn is_valid_positive_duration(raw: &str) -> bool {
    parse_duration_seconds(raw, "s").is_ok_and(|secs| secs > 0.0)
}

fn is_valid_human_readable_byte_amount(raw: &str) -> bool {
    if raw.is_empty() {
        return false;
    }
    let idx = raw.find(|c: char| !c.is_ascii_digit()).unwrap_or(raw.len());
    if idx == 0 {
        return false;
    }
    let suffix = &raw[idx..];
    if suffix.is_empty() {
        return true;
    }
    // Strip optional trailing 'B'/'b'
    let prefix = if suffix.ends_with(['B', 'b']) {
        &suffix[..suffix.len() - 1]
    } else {
        suffix
    };
    if prefix.is_empty() {
        return true;
    }
    let bytes = prefix.as_bytes();
    let unit_ok = matches!(
        bytes[0].to_ascii_uppercase(),
        b'K' | b'M' | b'G' | b'T' | b'P'
    );
    if !unit_ok {
        return false;
    }
    match bytes.len() {
        1 => true,
        2 => matches!(bytes[1], b'i' | b'I'),
        _ => false,
    }
}

fn read_kernel_release() -> String {
    if let Ok(s) = fs::read_to_string("/proc/sys/kernel/osrelease") {
        let trimmed = s.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    "unknown".to_string()
}

/// Exact match for Python gcloud's `console_io.IsRunFromShellScript()`:
/// returns true iff `os.getppid() == os.getpgrp()`.
fn is_run_from_shell_script() -> bool {
    if let Ok(stat) = fs::read_to_string("/proc/self/stat")
        && let Some(rparen) = stat.rfind(')')
    {
        let fields: Vec<&str> = stat[rparen + 2..].split_whitespace().collect();
        // After ") ": [0]=state, [1]=ppid, [2]=pgrp
        if fields.len() >= 3 {
            return fields[1] == fields[2];
        }
    }
    false
}
