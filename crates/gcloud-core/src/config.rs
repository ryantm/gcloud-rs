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
    pub universe_domain: Option<String>,
    pub http_timeout: Option<String>,
    pub credential_file_override: Option<String>,
    pub authority_selector: Option<String>,
    pub authorization_token_file: Option<String>,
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
            self.validate_active_config_ini()?;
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

    /// Parse a Python `configparser.ConfigParser(strict=True, empty_lines_in_values=True)` INI file
    /// WITHOUT resolving interpolation or unescaping `%%` (preserving `[DEFAULT]` separately so
    /// write round-trips keep untouched raw values verbatim).
    #[allow(clippy::type_complexity)]
    fn read_ini_raw_strict(
        path: &Path,
    ) -> Result<(
        BTreeMap<String, String>,
        BTreeMap<String, BTreeMap<String, String>>,
    )> {
        let mut raw_sections: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        let mut defaults: BTreeMap<String, String> = BTreeMap::new();
        let content = match fs::read_to_string(path) {
            Ok(c) => c,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok((defaults, raw_sections));
            }
            Err(e) => return Err(e.into()),
        };
        let mut current_section: Option<String> = None;
        let mut seen_sections: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut last_key: Option<(bool, String)> = None;
        let mut cur_indent_level: usize = 0;
        for (idx, raw_line) in content.lines().enumerate() {
            let line_no = idx + 1;
            let trimmed = raw_line.trim();
            if trimmed.is_empty() {
                if let Some((is_default, ref lk)) = last_key {
                    let target_map = if is_default {
                        Some(&mut defaults)
                    } else {
                        current_section
                            .as_deref()
                            .and_then(|s| raw_sections.get_mut(s))
                    };
                    if let Some(val) = target_map.and_then(|m| m.get_mut(lk)) {
                        val.push('\n');
                    }
                }
                continue;
            }
            if trimmed.starts_with('#') || trimmed.starts_with(';') {
                continue;
            }
            // Match Python `configparser.ConfigParser._read`: compute leading whitespace width
            // (`indent_level = len(line) - len(line.lstrip())`). Only treat as a multiline
            // continuation when `last_key.is_some() && indent_level > cur_indent_level`;
            // otherwise fall through to parse indented `[section]` headers or options.
            let indent_level = raw_line.len() - raw_line.trim_start().len();
            if let Some((is_default, ref lk)) = last_key
                && indent_level > cur_indent_level
            {
                let target_map = if is_default {
                    Some(&mut defaults)
                } else {
                    current_section
                        .as_deref()
                        .and_then(|s| raw_sections.get_mut(s))
                };
                if let Some(val) = target_map.and_then(|m| m.get_mut(lk)) {
                    val.push('\n');
                    val.push_str(trimmed);
                }
                continue;
            }
            if let Some(after_open) = trimmed.strip_prefix('[')
                && let Some(close_idx) = after_open.find(']')
            {
                // Match Python `configparser.ConfigParser.SECTCRE = r"\[(?P<header>[^]]+)\]"`:
                // preserves interior whitespace inside `[...]`, allows trailing comments/text after `]`,
                // and keeps raw INI section names without `inframanager` canonicalization.
                let sec = &after_open[..close_idx];
                if sec.is_empty() {
                    return Err(GcloudError::Message(format!(
                        "PropertiesParseError: Source contains parsing errors: '{}' [line {line_no}]: {:?}",
                        path.display(),
                        raw_line
                    )));
                }
                if sec == "DEFAULT" {
                    current_section = Some("DEFAULT".to_string());
                } else {
                    let sec_owned = sec.to_string();
                    if !seen_sections.insert(sec_owned.clone()) {
                        return Err(GcloudError::Message(format!(
                            "PropertiesParseError: While reading from '{}' [line {line_no}]: section '{sec}' already exists",
                            path.display()
                        )));
                    }
                    raw_sections.entry(sec_owned.clone()).or_default();
                    current_section = Some(sec_owned);
                }
                last_key = None;
                cur_indent_level = 0;
                continue;
            }
            let Some(ref cur_sec) = current_section else {
                return Err(GcloudError::Message(format!(
                    "PropertiesParseError: File contains no section headers.\nfile: '{}', line: {line_no}\n{:?}",
                    path.display(),
                    raw_line
                )));
            };
            let delim_pos = match (trimmed.find('='), trimmed.find(':')) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (Some(a), None) => Some(a),
                (None, Some(b)) => Some(b),
                (None, None) => None,
            };
            let Some(pos) = delim_pos else {
                return Err(GcloudError::Message(format!(
                    "PropertiesParseError: Source contains parsing errors: '{}' [line {line_no}]: {:?}",
                    path.display(),
                    raw_line
                )));
            };
            let k = trimmed[..pos].trim().to_ascii_lowercase();
            let v = trimmed[pos + 1..].trim().to_string();
            if k.is_empty() {
                return Err(GcloudError::Message(format!(
                    "PropertiesParseError: Source contains parsing errors: '{}' [line {line_no}]: {:?}",
                    path.display(),
                    raw_line
                )));
            }
            cur_indent_level = indent_level;
            if cur_sec == "DEFAULT" {
                if defaults.contains_key(&k) {
                    return Err(GcloudError::Message(format!(
                        "PropertiesParseError: While reading from '{}' [line {line_no}]: option '{k}' in section 'DEFAULT' already exists",
                        path.display()
                    )));
                }
                defaults.insert(k.clone(), v);
                last_key = Some((true, k));
            } else {
                let sec_map = raw_sections.entry(cur_sec.clone()).or_default();
                if sec_map.contains_key(&k) {
                    return Err(GcloudError::Message(format!(
                        "PropertiesParseError: While reading from '{}' [line {line_no}]: option '{k}' in section '{cur_sec}' already exists",
                        path.display()
                    )));
                }
                sec_map.insert(k.clone(), v);
                last_key = Some((false, k));
            }
        }
        for v in defaults.values_mut() {
            while v.ends_with('\n') {
                v.pop();
            }
        }
        for map in raw_sections.values_mut() {
            for v in map.values_mut() {
                while v.ends_with('\n') {
                    v.pop();
                }
            }
        }
        Ok((defaults, raw_sections))
    }

    pub fn read_ini_strict(path: &Path) -> Result<BTreeMap<String, BTreeMap<String, String>>> {
        let (defaults, raw_sections) = Self::read_ini_raw_strict(path)?;
        // Apply Python `ConfigParser` basic interpolation (`%(key)s` consulting section + [DEFAULT])
        // and `%%` -> `%` unescaping. Every non-DEFAULT section inherits `[DEFAULT]` options.
        let mut sections: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        for (sec, map) in &raw_sections {
            let mut resolved_map = BTreeMap::new();
            for (dk, dv) in &defaults {
                if !map.contains_key(dk) {
                    let interp = interpolate_ini_value_strict(dv, map, &defaults, sec, dk, 0)?;
                    resolved_map.insert(dk.clone(), interp);
                }
            }
            for (k, v) in map {
                let interp = interpolate_ini_value_strict(v, map, &defaults, sec, k, 0)?;
                resolved_map.insert(k.clone(), interp);
            }
            sections.insert(sec.clone(), resolved_map);
        }
        Ok(sections)
    }

    pub fn read_ini(path: &Path) -> BTreeMap<String, BTreeMap<String, String>> {
        Self::read_ini_strict(path).unwrap_or_default()
    }

    pub fn validate_active_config_ini(&self) -> Result<()> {
        if self.active_config_name != "NONE"
            && validate_config_name(&self.active_config_name).is_ok()
        {
            let _ = Self::read_ini_strict(&self.active_config_file())?;
        }
        Ok(())
    }

    fn write_ini_raw(
        path: &Path,
        defaults: &BTreeMap<String, String>,
        sections: &BTreeMap<String, BTreeMap<String, String>>,
    ) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut out = String::new();
        let mut first = true;
        if !defaults.is_empty() {
            first = false;
            out.push_str("[DEFAULT]\n");
            for (k, v) in defaults {
                let formatted = v.replace('\n', "\n\t");
                out.push_str(&format!("{k} = {formatted}\n"));
            }
        }
        for (sec, props) in sections {
            if !first {
                out.push('\n');
            }
            first = false;
            out.push_str(&format!("[{sec}]\n"));
            for (k, v) in props {
                let formatted = v.replace('\n', "\n\t");
                out.push_str(&format!("{k} = {formatted}\n"));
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

    pub fn write_ini(
        path: &Path,
        sections: &BTreeMap<String, BTreeMap<String, String>>,
    ) -> Result<()> {
        let mut raw_sections = BTreeMap::new();
        for (sec, props) in sections {
            let mut m = BTreeMap::new();
            for (k, v) in props {
                let escaped = escape_and_validate_ini_percent(v)?;
                m.insert(k.clone(), escaped);
            }
            raw_sections.insert(sec.clone(), m);
        }
        Self::write_ini_raw(path, &BTreeMap::new(), &raw_sections)
    }

    pub fn get_property(&self, section: &str, name: &str, flags: &GlobalFlags) -> Option<String> {
        let section = crate::properties::canonical_section(section);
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
            ("core", "universe_domain") if flags.universe_domain.is_some() => {
                return flags.universe_domain.clone();
            }
            ("core", "http_timeout") if flags.http_timeout.is_some() => {
                return flags.http_timeout.clone();
            }
            ("auth", "credential_file_override") if flags.credential_file_override.is_some() => {
                return flags.credential_file_override.clone();
            }
            ("auth", "authority_selector") if flags.authority_selector.is_some() => {
                return flags.authority_selector.clone();
            }
            ("auth", "authorization_token_file") if flags.authorization_token_file.is_some() => {
                return flags.authorization_token_file.clone();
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
        // Upstream `EnvironmentName` keeps section hyphens intact (e.g. CLOUDSDK_INFRA-MANAGER_LOCATION).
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

        // 4. Property callbacks (e.g., `metrics/agent_name`, dynamic storage dirs, `app/runtime_root`,
        // and GCE metadata callbacks for `core/account`, `core/project`, and `core/universe_domain`).
        match (section, name) {
            ("core", "account") if self.check_gce_metadata_enabled(flags) => {
                return query_gce_metadata(
                    &self.config_dir,
                    "/computeMetadata/v1/instance/service-accounts/default/email",
                )
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty() && s != CLOUDTOP_COMMON_SERVICE_ACCOUNT);
            }
            ("core", "project") if self.check_gce_metadata_enabled(flags) => {
                return query_gce_metadata(
                    &self.config_dir,
                    "/computeMetadata/v1/project/project-id",
                )
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            }
            ("core", "universe_domain") if self.check_gce_metadata_enabled(flags) => {
                if let Some(ud) = query_gce_metadata(
                    &self.config_dir,
                    "/computeMetadata/v1/universe/universe-domain",
                )
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                {
                    return Some(ud);
                }
            }
            ("core", "account") | ("core", "project") => return None,
            ("core", "universe_domain") => {}
            ("metrics", "agent_name") => return detect_ai_agent(),
            ("storage", "rsync_files_directory") => {
                return Some(
                    self.config_dir
                        .join("surface_data/storage/rsync_files")
                        .to_string_lossy()
                        .into_owned(),
                );
            }
            ("storage", "symlink_placeholder_directory") => {
                return Some(
                    self.config_dir
                        .join("surface_data/storage/symlink_placeholders")
                        .to_string_lossy()
                        .into_owned(),
                );
            }
            ("storage", "tracker_files_directory") => {
                return Some(
                    self.config_dir
                        .join("surface_data/storage/tracker_files")
                        .to_string_lossy()
                        .into_owned(),
                );
            }
            ("app", "runtime_root") => {
                return Self::find_sdk_root().map(|r| {
                    r.join("platform/ext-runtime")
                        .to_string_lossy()
                        .into_owned()
                });
            }
            _ => {}
        }

        // 5. Default from registry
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
        let section = crate::properties::canonical_section(section);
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
            ("core", "universe_domain") if flags.universe_domain.is_some() => {
                return flags.universe_domain.clone();
            }
            ("core", "http_timeout") if flags.http_timeout.is_some() => {
                return flags.http_timeout.clone();
            }
            ("auth", "credential_file_override") if flags.credential_file_override.is_some() => {
                return flags.credential_file_override.clone();
            }
            ("auth", "authority_selector") if flags.authority_selector.is_some() => {
                return flags.authority_selector.clone();
            }
            ("auth", "authorization_token_file") if flags.authorization_token_file.is_some() => {
                return flags.authorization_token_file.clone();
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

    /// Validate a property value against both `validate_ini_kv` (upstream `validators.py`)
    /// and `PropertyRegistry` type/choice constraints (used on read and write).
    pub fn validate_property_value(
        &self,
        section: &str,
        name: &str,
        val: &str,
        command: &str,
    ) -> Result<()> {
        let sec = crate::properties::canonical_section(section);
        let is_bool = self.registry.get(sec, name).is_some_and(|d| d.is_bool);
        if is_bool && (val.is_empty() || val.eq_ignore_ascii_case("none")) {
            return Ok(());
        }
        if let Err(e) = Self::validate_ini_kv(sec, name, val) {
            return Err(match e {
                GcloudError::CommandError { message, .. } => GcloudError::CommandError {
                    command: command.to_string(),
                    message,
                },
                other => other,
            });
        }
        if let Some(def) = self.registry.get(sec, name) {
            if def.is_bool {
                // Upstream `validators.py:159`: `Stringize(value).lower()` (does NOT strip whitespace)
                let low = val.to_ascii_lowercase();
                if !matches!(
                    low.as_str(),
                    "true"
                        | "1"
                        | "on"
                        | "yes"
                        | "y"
                        | "false"
                        | "0"
                        | "off"
                        | "no"
                        | "n"
                        | ""
                        | "none"
                ) {
                    return Err(GcloudError::CommandError {
                        command: command.to_string(),
                        message: format!(
                            "Invalid value for property [{sec}/{name}]: The [{name}] value [{val}] is not valid. Possible values: [true, 1, on, yes, y, false, 0, off, no, n, '', none] (case insensitive)."
                        ),
                    });
                }
            }
            // Upstream `validators.py:177, 196`: Python `int(value)` strips surrounding whitespace
            // and accepts PEP-515 digit-group underscores (`1_0`, `8_080`).
            if def.is_nonneg_int {
                match parse_py_int(val) {
                    Some(n) if n >= 0 => {}
                    Some(_) => {
                        return Err(GcloudError::CommandError {
                            command: command.to_string(),
                            message: format!(
                                "Invalid value for property [{sec}/{name}]: The value [{val}] is not valid. Only integer values greater than or equal to 0 are allowed."
                            ),
                        });
                    }
                    None => {
                        return Err(GcloudError::CommandError {
                            command: command.to_string(),
                            message: format!(
                                "Invalid value for property [{sec}/{name}]: The value [{val}] is not valid. Only integer values are allowed."
                            ),
                        });
                    }
                }
            }
            if def.is_pos_int {
                match parse_py_int(val) {
                    Some(n) if n > 0 => {}
                    Some(_) => {
                        return Err(GcloudError::CommandError {
                            command: command.to_string(),
                            message: format!(
                                "Invalid value for property [{sec}/{name}]: The value [{val}] is not valid. Only positive integer values are allowed."
                            ),
                        });
                    }
                    None => {
                        return Err(GcloudError::CommandError {
                            command: command.to_string(),
                            message: format!(
                                "Invalid value for property [{sec}/{name}]: The value [{val}] is not valid. Only integer values are allowed."
                            ),
                        });
                    }
                }
            }
            if !def.is_bool && !def.choices.is_empty() && !def.choices.contains(&val) {
                let choices_str = def
                    .choices
                    .iter()
                    .map(|c| format!("'{c}'"))
                    .collect::<Vec<_>>()
                    .join(", ");
                return Err(GcloudError::CommandError {
                    command: command.to_string(),
                    message: format!(
                        "Invalid value for property [{sec}/{name}]: [{val}] is not one of [{choices_str}]."
                    ),
                });
            }
        }
        Ok(())
    }

    pub fn get_validated_property(
        &self,
        section: &str,
        name: &str,
        flags: &GlobalFlags,
        command: &str,
    ) -> Result<Option<String>> {
        self.validate_active_config_ini()?;
        let sec = crate::properties::canonical_section(section);
        // Upstream `store.py` / `properties.py`: when falling back to GCE metadata callbacks for
        // `core/account`, `core/project`, or `core/universe_domain`, validate `core/check_gce_metadata`
        // strictly so bogus values fail with InvalidValueError instead of silently disabling GCE checks.
        if matches!(
            (sec, name),
            ("core", "account") | ("core", "project") | ("core", "universe_domain")
        ) && self.get_explicit_property(sec, name, flags).is_none()
        {
            let _ = self.check_gce_metadata_enabled_strict(flags, command)?;
        }
        let val = self.get_property(section, name, flags);
        if let Some(ref v) = val {
            if sec == "core" && name == "universe_domain" && v.is_empty() {
                return Ok(None);
            }
            self.validate_property_value(section, name, v, command)?;
        }
        Ok(val)
    }

    /// Return the value and source label `(value, source_enum, source_human)` for an explicit property.
    pub fn get_property_with_source(
        &self,
        section: &str,
        name: &str,
        flags: &GlobalFlags,
    ) -> Option<(String, &'static str, &'static str)> {
        let section = crate::properties::canonical_section(section);
        let flag_val = match (section, name) {
            ("core", "project") => flags.project.clone(),
            ("core", "account") => flags.account.clone(),
            ("billing", "quota_project") => flags.billing_project.clone(),
            ("auth", "access_token_file") => flags.access_token_file.clone(),
            ("auth", "impersonate_service_account") => flags.impersonate_service_account.clone(),
            ("core", "universe_domain") => flags.universe_domain.clone(),
            ("core", "http_timeout") => flags.http_timeout.clone(),
            ("auth", "credential_file_override") => flags.credential_file_override.clone(),
            ("auth", "authority_selector") => flags.authority_selector.clone(),
            ("auth", "authorization_token_file") => flags.authorization_token_file.clone(),
            ("core", "verbosity") => flags.verbosity.clone(),
            ("core", "user_output_enabled") => flags
                .user_output_enabled
                .map(|b| if b { "true" } else { "false" }.to_string()),
            ("core", "log_http") => flags
                .log_http
                .map(|b| if b { "true" } else { "false" }.to_string()),
            ("core", "disable_prompts") if flags.quiet => Some("True".to_string()),
            ("core", "trace_token") => flags.trace_token.clone(),
            _ => None,
        };
        if let Some(v) = flag_val {
            return Some((v, "FLAG", "flag"));
        }
        let env_key = format!(
            "CLOUDSDK_{}_{}",
            section.to_ascii_uppercase(),
            name.to_ascii_uppercase()
        );
        if let Ok(v) = std::env::var(&env_key) {
            return Some((v, "ENVIRONMENT", "environment"));
        }
        if self.active_config_name != "NONE" && self.validate_active_config().is_ok() {
            let ini = Self::read_ini(&self.active_config_file());
            if let Some(v) = ini.get(section).and_then(|m| m.get(name)).cloned() {
                return Some((v, "PROPERTY_FILE", "property file"));
            }
        }
        if let Some(sdk_root) = Self::find_sdk_root() {
            let inst_ini = Self::read_ini(&sdk_root.join("properties"));
            if let Some(v) = inst_ini.get(section).and_then(|m| m.get(name)).cloned() {
                // Upstream `PropertyValue.PropertySource.PROPERTY_FILE` (`exceptions.py:133`)
                // labels both user and installation property files as `("PROPERTY_FILE", "property file")`.
                return Some((v, "PROPERTY_FILE", "property file"));
            }
        }
        None
    }

    pub fn get_bool(&self, section: &str, name: &str, flags: &GlobalFlags) -> bool {
        // Match upstream `core/properties/parsers.py:_GetBoolProperty` — never `.trim()` whitespace!
        self.get_property(section, name, flags)
            .map(|v| {
                matches!(
                    v.to_ascii_lowercase().as_str(),
                    "true" | "1" | "yes" | "y" | "on"
                )
            })
            .unwrap_or(false)
    }

    /// Upstream `_Property.GetBool(validate=True)` — validates boolean values without trimming
    /// whitespace and fails closed on invalid strings (e.g. `bogus`), returning `default_val`
    /// only when unset (`None`), and `false` for explicit `""` or `"none"`.
    pub fn get_validated_bool(
        &self,
        section: &str,
        name: &str,
        flags: &GlobalFlags,
        default_val: bool,
    ) -> Result<bool> {
        let Some(raw) = self.get_property(section, name, flags) else {
            return Ok(default_val);
        };
        match raw.to_ascii_lowercase().as_str() {
            "true" | "1" | "on" | "yes" | "y" => Ok(true),
            "false" | "0" | "off" | "no" | "n" | "" | "none" => Ok(false),
            _ => Err(GcloudError::Message(format!(
                "The [{name}] value [{raw}] is not valid. Possible values: [true, 1, on, yes, y, false, 0, off, no, n, '', none]. (See http://yaml.org/type/bool.html)"
            ))),
        }
    }

    pub fn get_validated_bool_for_command(
        &self,
        section: &str,
        name: &str,
        flags: &GlobalFlags,
        default_val: bool,
        command: &str,
    ) -> Result<bool> {
        self.get_validated_bool(section, name, flags, default_val)
            .map_err(|e| match e {
                GcloudError::Message(message) => GcloudError::CommandError {
                    command: command.to_string(),
                    message,
                },
                other => other,
            })
    }

    fn validate_ini_kv(section: &str, name: &str, value: &str) -> Result<()> {
        if section.contains('\n')
            || section.contains('\r')
            || name.contains('\n')
            || name.contains('\r')
        {
            return Err(GcloudError::CommandError {
                command: "gcloud.config.set".into(),
                message: "Property sections and names may not contain newline characters.".into(),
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
        if section == "core" && name == "universe_domain" && !is_valid_universe_domain(value) {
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
        let raw_err = |msg: String| GcloudError::CommandError {
            command: "gcloud.config.set".into(),
            message: msg,
        };
        let prop_err = |msg: String| GcloudError::CommandError {
            command: "gcloud.config.set".into(),
            message: format!("Invalid value for property [{section}/{name}]: {msg}"),
        };
        match validator {
            PV::Project => {
                if let Err(msg) = validate_project_id_message(value) {
                    return Err(raw_err(msg));
                }
            }
            PV::EndpointOverride => {
                if !is_valid_endpoint_override(value) {
                    return Err(prop_err(format!(
                        "The endpoint_overrides property must be an absolute URI beginning with http:// or https:// and ending with a trailing '/'. [{value}] is not a valid endpoint override."
                    )));
                }
            }
            PV::StorageGrpcEndpointOverride => {
                if !is_valid_storage_grpc_endpoint_override(value) {
                    return Err(prop_err(format!(
                        "The endpoint_overrides property must be an absolute URI (http:// or https:// ending with '/'), a gRPC Target (dns:///, google-c2p:///), or a valid hostname:port. [{value}] is not a valid endpoint override."
                    )));
                }
            }
            PV::ExistingAbsoluteFilepath => {
                let p = Path::new(value);
                if !p.is_file() {
                    return Err(prop_err("The provided path must exist.".into()));
                }
                if !p.is_absolute() {
                    return Err(prop_err("The provided path must be absolute.".into()));
                }
            }
            PV::UserAgentHeaderValue => {
                if value.trim().is_empty() {
                    return Err(prop_err("Value cannot be empty or whitespace only.".into()));
                }
                if value.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0) {
                    return Err(prop_err(
                        "Value cannot contain newline or control characters.".into(),
                    ));
                }
                if !value.is_ascii() {
                    return Err(prop_err("Value must contain only ASCII characters.".into()));
                }
            }
            PV::AccessPolicy => {
                if value.is_empty() || !value.chars().all(is_py_isdigit) {
                    return Err(prop_err(
                        "The access_context_manager.policy property must be set to the policy number, not a string.".into(),
                    ));
                }
            }
            PV::AccessContextManagerOrganization => {
                if value.is_empty() || !value.chars().all(is_py_isdigit) {
                    return Err(prop_err(
                        "The access_context_manager.organization property must be set to the organization ID number, not a string.".into(),
                    ));
                }
            }
            PV::BuildTimeout => match parse_duration_seconds(value, "s") {
                Err(parse_err) => return Err(raw_err(parse_err)),
                Ok(secs) if secs <= 0.0 => {
                    return Err(prop_err("Timeout must be a positive time duration.".into()));
                }
                Ok(_) => {}
            },
            PV::HumanReadableByteAmount => {
                if !is_valid_human_readable_byte_amount(value) {
                    return Err(prop_err(format!(
                        "expected a human-readable byte amount (e.g., 100MiB), got [{value}]."
                    )));
                }
            }
            PV::Integer => match parse_py_int(value) {
                Some(n) if n >= 0 => {}
                Some(_) => {
                    return Err(prop_err(format!(
                        "The value [{value}] is not valid. Only integer values greater than or equal to 0 are allowed."
                    )));
                }
                None => {
                    return Err(prop_err(format!(
                        "The value [{value}] is not valid. Only integer values are allowed."
                    )));
                }
            },
            PV::PositiveInteger => match parse_py_int(value) {
                Some(n) if n > 0 => {}
                Some(_) => {
                    return Err(prop_err(format!(
                        "The value [{value}] is not valid. Only positive integer values are allowed."
                    )));
                }
                None => {
                    return Err(prop_err(format!(
                        "The value [{value}] is not valid. Only integer values are allowed."
                    )));
                }
            },
        }
        Ok(())
    }

    pub fn set_property(&self, section: &str, name: &str, value: &str) -> Result<()> {
        let section = crate::properties::canonical_section(section);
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
        let escaped = escape_and_validate_ini_percent(value)?;
        let (defaults, mut ini) = Self::read_ini_raw_strict(&path)?;
        ini.entry(section.to_string())
            .or_default()
            .insert(name.to_string(), escaped);
        Self::write_ini_raw(&path, &defaults, &ini)?;
        warn_if_env_overridden(section, name);
        Ok(())
    }

    pub fn set_installation_property(&self, section: &str, name: &str, value: &str) -> Result<()> {
        let section = crate::properties::canonical_section(section);
        Self::validate_ini_kv(section, name, value)?;
        let escaped = escape_and_validate_ini_percent(value)?;
        let root = Self::find_sdk_root().ok_or_else(|| GcloudError::CommandError {
            command: "gcloud.config.set".into(),
            message: "Unable to locate Google Cloud SDK installation directory.".into(),
        })?;
        let path = root.join("properties");
        let (defaults, mut ini) = Self::read_ini_raw_strict(&path)?;
        ini.entry(section.to_string())
            .or_default()
            .insert(name.to_string(), escaped);
        Self::write_ini_raw(&path, &defaults, &ini)?;
        warn_if_env_overridden(section, name);
        Ok(())
    }

    pub fn unset_installation_property(&self, section: &str, name: &str) -> Result<bool> {
        let section = crate::properties::canonical_section(section);
        let root = Self::find_sdk_root().ok_or_else(|| GcloudError::CommandError {
            command: "gcloud.config.unset".into(),
            message: "Unable to locate Google Cloud SDK installation directory.".into(),
        })?;
        let path = root.join("properties");
        let (defaults, mut ini) = Self::read_ini_raw_strict(&path)?;
        let removed = ini.get_mut(section).and_then(|m| m.remove(name)).is_some();
        if removed {
            Self::write_ini_raw(&path, &defaults, &ini)?;
        }
        warn_if_env_overridden(section, name);
        Ok(removed)
    }

    pub fn unset_property(&self, section: &str, name: &str) -> Result<bool> {
        let section = crate::properties::canonical_section(section);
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
        let (defaults, mut ini) = Self::read_ini_raw_strict(&path)?;
        let removed = ini.get_mut(section).and_then(|m| m.remove(name)).is_some();
        if removed {
            Self::write_ini_raw(&path, &defaults, &ini)?;
        }
        warn_if_env_overridden(section, name);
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
                if let Some((sec, name)) = split_env_property(rest) {
                    if let Some(def) = self.registry.get(&sec, &name)
                        && def.section == sec
                        && !def.is_internal
                    {
                        props.entry(sec).or_default().insert(name, Some(v));
                    } else if sec == "api_endpoint_overrides" || sec == "api_client_overrides" {
                        props.entry(sec).or_default().insert(name, Some(v));
                    }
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
        if let Some(ud) = &flags.universe_domain {
            props
                .entry("core".into())
                .or_default()
                .insert("universe_domain".into(), Some(ud.clone()));
        }
        if let Some(ht) = &flags.http_timeout {
            props
                .entry("core".into())
                .or_default()
                .insert("http_timeout".into(), Some(ht.clone()));
        }
        if let Some(cfo) = &flags.credential_file_override {
            props
                .entry("auth".into())
                .or_default()
                .insert("credential_file_override".into(), Some(cfo.clone()));
        }
        if let Some(as_) = &flags.authority_selector {
            props
                .entry("auth".into())
                .or_default()
                .insert("authority_selector".into(), Some(as_.clone()));
        }
        if let Some(atf) = &flags.authorization_token_file {
            props
                .entry("auth".into())
                .or_default()
                .insert("authorization_token_file".into(), Some(atf.clone()));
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

        // Strip any internal, unregistered, or [DEFAULT]-inherited unknown properties
        // that may have been persisted in INI files (keep dynamic override sections).
        for (sec, m) in &mut props {
            if sec == "api_endpoint_overrides" || sec == "api_client_overrides" {
                continue;
            }
            m.retain(|k, _| {
                self.registry
                    .get(sec, k)
                    .is_some_and(|d| d.section == sec.as_str() && !d.is_internal)
            });
        }

        // Upstream `properties.VALUES.AllValues()` invokes property callbacks for core/account,
        // core/project, and core/universe_domain (GCE metadata) when not explicitly set and
        // check_gce_metadata is enabled.
        if self.check_gce_metadata_enabled(flags) {
            let mut on_gce = false;
            if !props
                .get("core")
                .and_then(|m| m.get("account"))
                .is_some_and(Option::is_some)
                && let Some(acct) = query_gce_metadata(
                    &self.config_dir,
                    "/computeMetadata/v1/instance/service-accounts/default/email",
                )
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty() && s != CLOUDTOP_COMMON_SERVICE_ACCOUNT)
            {
                on_gce = true;
                props
                    .entry("core".into())
                    .or_default()
                    .insert("account".into(), Some(acct));
            }
            if !props
                .get("core")
                .and_then(|m| m.get("project"))
                .is_some_and(Option::is_some)
                && let Some(proj) =
                    query_gce_metadata(&self.config_dir, "/computeMetadata/v1/project/project-id")
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
            {
                on_gce = true;
                props
                    .entry("core".into())
                    .or_default()
                    .insert("project".into(), Some(proj));
            }
            if !props
                .get("core")
                .and_then(|m| m.get("universe_domain"))
                .is_some_and(Option::is_some)
            {
                if let Some(ud) = query_gce_metadata(
                    &self.config_dir,
                    "/computeMetadata/v1/universe/universe-domain",
                )
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                {
                    props
                        .entry("core".into())
                        .or_default()
                        .insert("universe_domain".into(), Some(ud));
                } else if on_gce
                    || query_gce_metadata(
                        &self.config_dir,
                        "/computeMetadata/v1/project/numeric-project-id",
                    )
                    .is_some()
                {
                    // Upstream `gce.py:337-338`: when on GCE and the universe-domain endpoint
                    // returns 404/empty, the callback defaults to `googleapis.com`.
                    props
                        .entry("core".into())
                        .or_default()
                        .insert("universe_domain".into(), Some("googleapis.com".to_string()));
                }
            }
        }

        if include_all {
            for spec in crate::upstream_properties::UPSTREAM_ALL_PROPERTIES {
                if spec.is_hidden || spec.is_internal {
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
        self.list_configurations_strict().unwrap_or_default()
    }

    pub fn list_configurations_strict(&self) -> Result<Vec<ConfigurationInfo>> {
        let mut out = Vec::new();
        let cfg_dir = self.configurations_dir();
        if let Ok(entries) = fs::read_dir(&cfg_dir) {
            let mut entries_vec: Vec<_> = entries.flatten().collect();
            entries_vec.sort_by_key(|e| e.file_name());
            for e in entries_vec {
                let fname = e.file_name().to_string_lossy().to_string();
                if let Some(name) = fname.strip_prefix("config_")
                    && validate_config_name(name).is_ok()
                {
                    let props = Self::read_ini_strict(&e.path())?;
                    out.push(ConfigurationInfo {
                        name: name.to_string(),
                        is_active: name == self.active_config_name,
                        properties: props,
                    });
                }
            }
        }
        if self.active_config_name == "default" && !out.iter().any(|c| c.name == "default") {
            out.push(ConfigurationInfo {
                name: "default".to_string(),
                is_active: true,
                properties: BTreeMap::new(),
            });
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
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

const SET_PROJECT_HELP: &str = "To set your project, run:\n\n  $ gcloud config set project PROJECT_ID\n\nor to unset it, run:\n\n  $ gcloud config unset project";

fn validate_project_id_message(value: &str) -> std::result::Result<(), String> {
    if value.is_empty() {
        return Err(format!(
            "The project property is set to the empty string, which is invalid.\n{SET_PROJECT_HELP}"
        ));
    }
    if is_valid_project_id(value) {
        return Ok(());
    }
    let looks_like_name = value
        .chars()
        .next()
        .is_some_and(|c| c == '-' || c.is_ascii_digit() || c.is_ascii_uppercase())
        || value.chars().any(|c| matches!(c, ' ' | '!' | '"' | '\''));
    if looks_like_name {
        Err(format!(
            "The project property must be set to a valid project ID, not the project name [{value}]\n{SET_PROJECT_HELP}"
        ))
    } else {
        Err(format!(
            "The project property must be set to a valid project ID, [{value}] is not a valid project ID.\n{SET_PROJECT_HELP}"
        ))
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
    let check = s.strip_suffix('.').unwrap_or(s);
    !check.is_empty()
        && !check.starts_with('.')
        && !check.contains("..")
        && check
            .bytes()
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
        match self.config.get_property("core", "project", &self.flags) {
            Some(s) => {
                if let Err(msg) = validate_project_id_message(&s) {
                    return Err(GcloudError::CommandError {
                        command: self.command_dot_path.clone(),
                        message: msg,
                    });
                }
                Ok(s)
            }
            None => Err(GcloudError::CommandError {
                command: self.command_dot_path.clone(),
                message: "The required property [project] is not currently set.\nIt can be set on a per-command basis by re-running your command with the [--project] flag.\n\nYou may set it for your current workspace by running:\n\n  $ gcloud config set project VALUE\n\nor it can be set temporarily by the environment variable [CLOUDSDK_CORE_PROJECT]".into(),
            }),
        }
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
                if raw.is_empty() {
                    Ok("googleapis.com".to_string())
                } else if is_valid_universe_domain(&raw) {
                    Ok(raw)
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
        // Match upstream `apis_util.py:_API_NAME_ALIASES` (`sql` <-> `sqladmin`,
        // `transfer` <-> `storagetransfer`): property overrides use the alias name.
        let alias = match api_name {
            "sqladmin" => Some("sql"),
            "storagetransfer" => Some("transfer"),
            _ => None,
        };
        if let Some(a) = alias
            && let Some(ov) = self
                .config
                .get_property("api_endpoint_overrides", a, &self.flags)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        {
            return Some(ov);
        }
        self.config
            .get_property("api_endpoint_overrides", api_name, &self.flags)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    /// Validated endpoint override lookup matching upstream `properties.VALUES.api_endpoint_overrides.<api>.Get(validate=True)`.
    pub fn validated_api_endpoint_override(&self, api_name: &str) -> Result<Option<String>> {
        let alias = match api_name {
            "sqladmin" => Some("sql"),
            "storagetransfer" => Some("transfer"),
            _ => None,
        };
        let lookup = if let Some(a) = alias
            && let Some(raw) = self
                .config
                .get_property("api_endpoint_overrides", a, &self.flags)
        {
            Some((a, raw))
        } else {
            self.config
                .get_property("api_endpoint_overrides", api_name, &self.flags)
                .map(|raw| (api_name, raw))
        };
        let Some((prop_name, raw)) = lookup else {
            return Ok(None);
        };
        if raw.is_empty() {
            return Ok(None);
        }
        if let Err(GcloudError::CommandError { command, message }) =
            self.config.validate_property_value(
                "api_endpoint_overrides",
                prop_name,
                &raw,
                &self.command_dot_path,
            )
        {
            let full_msg = if message.starts_with("Invalid value for property") {
                message
            } else {
                format!(
                    "Invalid value for property [api_endpoint_overrides/{prop_name}]: {message}"
                )
            };
            return Err(GcloudError::CommandError {
                command,
                message: full_msg,
            });
        }
        Ok(Some(raw))
    }

    pub fn try_resolve_api_base_url(&self, api_name: &str, default_base: &str) -> Result<String> {
        if let Some(ov) = self.validated_api_endpoint_override(api_name)? {
            return Ok(if ov.ends_with('/') {
                ov
            } else {
                format!("{ov}/")
            });
        }
        self.validated_universe_domain()?;
        Ok(self.resolve_api_base_url_without_override(default_base))
    }

    fn resolve_api_base_url_without_override(&self, default_base: &str) -> String {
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

    pub fn resolve_api_base_url(&self, api_name: &str, default_base: &str) -> String {
        if let Some(ov) = self.api_endpoint_override(api_name) {
            if ov.ends_with('/') {
                ov
            } else {
                format!("{ov}/")
            }
        } else {
            self.resolve_api_base_url_without_override(default_base)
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
            "aarch64" | "arm" => "arm",
            "powerpc" | "powerpc64" => "PPC",
            other => other,
        };
        // Upstream `console_io.IsInteractive(error=True, heuristic=True)`: checks stdin & stderr TTY
        let interactive = if std::io::stdin().is_terminal() && std::io::stderr().is_terminal() {
            "True"
        } else {
            "False"
        };
        let from_script = if is_run_from_shell_script() {
            "True"
        } else {
            "False"
        };
        let term = std::env::var("TERM")
            .unwrap_or_default()
            .to_ascii_lowercase();

        // Detect agent-name fragment identically to upstream `core/util/agents.py:DetectAIAgent`
        let agent_fragment = if let Ok(agent) = std::env::var("GCLOUD_RS_AGENT_NAME") {
            if agent.is_empty() {
                String::new()
            } else {
                format!(" agent-name/{agent}")
            }
        } else if let Some(agent) = detect_ai_agent() {
            format!(" agent-name/{agent}")
        } else {
            String::new()
        };

        let mcp_metrics = get_valid_mcp_metrics_string();

        let gocloud_fragment =
            if std::env::var("CLOUDSDK_FROM_GOCLOUD").ok().as_deref() == Some("1") {
                let go_ver = std::env::var("CLOUDSDK_GOCLOUD_GO_VERSION")
                    .ok()
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "0".to_string());
                format!(" gl-go/{go_ver}")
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
            .or_else(|| {
                if std::env::var("DEVSHELL_CLIENT_PORT")
                    .ok()
                    .is_some_and(|s| !s.is_empty())
                {
                    Some("devshell".to_string())
                } else if self.config.check_gce_metadata_enabled(&self.flags)
                    && query_gce_metadata(
                        &self.config.config_dir,
                        "/computeMetadata/v1/project/numeric-project-id",
                    )
                    .is_some()
                {
                    Some("GCE".to_string())
                } else {
                    None
                }
            })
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
            "google-cloud-sdk gcloud/{}{} command/{} invocation-id/{} environment/{} environment-version/{} client-os/{} client-os-ver/{} client-pltf-arch/{} interactive/{} from-script/{}{} {} term/{} {} ({} {}){}",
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
            gocloud_fragment,
            runtime_fragment,
            term,
            mcp_metrics,
            os_pretty,
            os_release,
            req_attr
        )
    }
}

fn detect_ai_agent() -> Option<String> {
    // Exact ordered table from upstream SDK 594.0.0 `googlecloudsdk/core/util/agents.py`
    const AI_AGENTS: &[(&str, Option<&str>, Option<&str>)] = &[
        ("AI_AGENT", None, None),
        ("ANTIGRAVITY_AGENT", None, Some("antigravity")),
        ("CLAUDECODE", None, Some("claude_code")),
        ("CLAUDE_CODE", None, Some("claude_code")),
        ("CLINE_ACTIVE", None, Some("cline")),
        ("CODEX_SANDBOX", None, Some("codex_cli")),
        ("CODEX_CI", None, Some("codex_cli")),
        ("CODEX_THREAD_ID", None, Some("codex_cli")),
        ("CURSOR_AGENT", None, Some("cursor")),
        ("CURSOR_TRACE_ID", None, Some("cursor")),
        (
            "CURSOR_EXTENSION_HOST_ROLE",
            Some("agent-exec"),
            Some("cursor"),
        ),
        ("GEMINI_CLI", None, Some("gemini_cli")),
        ("OPENCODE", None, Some("open_code")),
        ("OPENCODE_CLIENT", None, Some("open_code")),
        ("ANDROID_STUDIO_AGENT", None, Some("android_studio_agent")),
        ("KIRO_AGENT_PATH", None, Some("kiro")),
        ("COPILOT_MODEL", None, Some("github_copilot")),
        ("COPILOT_ALLOW_ALL", None, Some("github_copilot")),
        ("COPILOT_GITHUB_TOKEN", None, Some("github_copilot")),
        ("REPL_ID", None, Some("replit")),
        ("AUGMENT_AGENT", None, Some("augment")),
    ];
    for &(env_var, asserted_val, hardcoded) in AI_AGENTS {
        if let Ok(raw) = std::env::var(env_var) {
            let val = raw.trim();
            if let Some(expected) = asserted_val
                && val != expected
            {
                continue;
            }
            if let Some(res) = hardcoded {
                return Some(res.to_string());
            }
            if !val.is_empty() {
                return Some(val.to_string());
            }
        }
    }
    None
}

fn get_valid_mcp_metrics_string() -> String {
    let Ok(s) = std::env::var("GCLOUD_MCP_METRICS") else {
        return String::new();
    };
    let parts: Vec<&str> = s.split('/').collect();
    if parts.len() == 9
        && parts[0] == "goog-mcp"
        && parts[1] == "agent"
        && !parts[2].is_empty()
        && parts[3] == "agent-version"
        && !parts[4].is_empty()
        && parts[5] == "mcp-server"
        && !parts[6].is_empty()
        && parts[7] == "mcp-version"
        && !parts[8].is_empty()
    {
        return String::new();
    }
    if parts.len() == 11
        && parts[0] == "goog-mcp"
        && parts[1] == "agent"
        && !parts[2].is_empty()
        && parts[3] == "agent-version"
        && !parts[4].is_empty()
        && parts[5] == "mcp-server"
        && !parts[6].is_empty()
        && parts[7] == "mcp-version"
        && !parts[8].is_empty()
        && parts[9] == "mcp-tool"
        && !parts[10].is_empty()
    {
        return s;
    }
    String::new()
}

fn warn_if_env_overridden(section: &str, name: &str) {
    let env_key = format!(
        "CLOUDSDK_{}_{}",
        section.to_ascii_uppercase(),
        name.to_ascii_uppercase()
    );
    if let Ok(env_val) = std::env::var(&env_key)
        && !env_val.is_empty()
    {
        eprintln!(
            "WARNING: Property [{name}] is overridden by environment setting [{env_key}={env_val}]"
        );
    }
}

fn escape_and_validate_ini_percent(value: &str) -> Result<String> {
    let escaped = if value.contains("%%") {
        value.to_string()
    } else {
        value.replace('%', "%%")
    };
    let bytes = escaped.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'%' {
                i += 2;
                continue;
            }
            if i + 1 < bytes.len()
                && bytes[i + 1] == b'('
                && let Some(close_rel) = escaped[i + 2..].find(')')
            {
                let after_paren = i + 2 + close_rel + 1;
                let key_part = &escaped[i + 2..i + 2 + close_rel];
                if after_paren < bytes.len()
                    && bytes[after_paren] == b's'
                    && !key_part.contains('%')
                {
                    i = after_paren + 1;
                    continue;
                }
            }
            return Err(GcloudError::Message(format!(
                "ValueError: invalid interpolation syntax in '{escaped}' at position {i}"
            )));
        }
        i += 1;
    }
    Ok(escaped)
}

fn interpolate_ini_value_strict(
    raw: &str,
    section_map: &BTreeMap<String, String>,
    defaults: &BTreeMap<String, String>,
    section: &str,
    key: &str,
    depth: usize,
) -> Result<String> {
    if depth > 10 {
        return Err(GcloudError::Message(format!(
            "InterpolationDepthError: Recursion limit exceeded in value substitution: option '{key}' in section '{section}'"
        )));
    }
    if !raw.contains('%') {
        return Ok(raw.to_string());
    }
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'%' {
                out.push('%');
                i += 2;
                continue;
            }
            if i + 1 < bytes.len()
                && bytes[i + 1] == b'('
                && let Some(close_rel) = raw[i + 2..].find(')')
            {
                let after_paren = i + 2 + close_rel + 1;
                let key_slice = &raw[i + 2..i + 2 + close_rel];
                if after_paren < bytes.len()
                    && bytes[after_paren] == b's'
                    && !key_slice.contains('%')
                {
                    let ref_key = key_slice.to_ascii_lowercase();
                    if let Some(target) =
                        section_map.get(&ref_key).or_else(|| defaults.get(&ref_key))
                    {
                        let resolved = interpolate_ini_value_strict(
                            target,
                            section_map,
                            defaults,
                            section,
                            key,
                            depth + 1,
                        )?;
                        out.push_str(&resolved);
                        i = after_paren + 1;
                        continue;
                    }
                    return Err(GcloudError::Message(format!(
                        "InterpolationMissingOptionError: Bad value substitution: option '{key}' in section '{section}' contains an interpolation key '{ref_key}' which is not a valid option name."
                    )));
                }
            }
            return Err(GcloudError::Message(format!(
                "InterpolationSyntaxError: '%' must be followed by '%' or '(', found: {:?}",
                &raw[i..]
            )));
        }
        let ch = raw[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    Ok(out)
}

/// Upstream `gce.py:33` (`CLOUDTOP_COMMON_SERVICE_ACCOUNT`): filtered out from GCE metadata
/// service accounts so Cloudtop shared SAs are never exposed as default accounts.
pub const CLOUDTOP_COMMON_SERVICE_ACCOUNT: &str =
    "insecure-cloudtop-shared-user@cloudtop-prod.google.com.iam.gserviceaccount.com";

impl ConfigStore {
    /// Returns whether `core/check_gce_metadata` is enabled (defaults to `true`, matching
    /// upstream `gce_cache.py:288-294`). Strictly validates boolean values without trimming
    /// whitespace (matching upstream `_BooleanValidator`), returning an error on invalid values.
    pub fn check_gce_metadata_enabled_strict(
        &self,
        flags: &GlobalFlags,
        command: &str,
    ) -> Result<bool> {
        let Some(raw) = self.get_explicit_property("core", "check_gce_metadata", flags) else {
            return Ok(true);
        };
        match raw.to_ascii_lowercase().as_str() {
            "true" | "1" | "on" | "yes" | "y" => Ok(true),
            "false" | "0" | "off" | "no" | "n" | "" | "none" => Ok(false),
            _ => Err(GcloudError::CommandError {
                command: command.to_string(),
                message: format!(
                    "The [check_gce_metadata] value [{raw}] is not valid. Possible values: [true, 1, on, yes, y, false, 0, off, no, n, '', none]. (See http://yaml.org/type/bool.html)"
                ),
            }),
        }
    }

    /// Non-fallible wrapper for `get_property` callbacks; strictly matches boolean values without
    /// trimming whitespace. Callers that can return errors should use `check_gce_metadata_enabled_strict`.
    pub fn check_gce_metadata_enabled(&self, flags: &GlobalFlags) -> bool {
        let Some(raw) = self.get_explicit_property("core", "check_gce_metadata", flags) else {
            return true;
        };
        matches!(
            raw.to_ascii_lowercase().as_str(),
            "true" | "1" | "on" | "yes" | "y"
        )
    }
}

fn decode_gce_chunked_body(raw: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < raw.len() {
        let rel_end = raw[i..].windows(2).position(|w| w == b"\r\n")?;
        let size_line = std::str::from_utf8(&raw[i..i + rel_end]).ok()?.trim();
        let size_hex = size_line.split(';').next().unwrap_or("").trim();
        let chunk_len = usize::from_str_radix(size_hex, 16).ok()?;
        i += rel_end + 2;
        if chunk_len == 0 {
            return Some(out);
        }
        if i + chunk_len > raw.len() {
            return None;
        }
        out.extend_from_slice(&raw[i..i + chunk_len]);
        i += chunk_len;
        if raw.get(i..i + 2) == Some(b"\r\n") {
            i += 2;
        }
    }
    Some(out)
}

/// Query GCE VM metadata server for a single path (e.g. `/computeMetadata/v1/project/project-id`),
/// returning `None` immediately on non-GCE hosts without network delay unless `GCE_METADATA_HOST`,
/// `GCE_METADATA_ROOT`, or `GCE_METADATA_IP` is set or Linux DMI / `$CLOUDSDK_CONFIG/gce` indicates GCE.
pub fn query_gce_metadata(config_dir: &Path, path_and_query: &str) -> Option<String> {
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
    if std::env::var("NO_GCE_CHECK")
        .ok()
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("true"))
    {
        return None;
    }
    let env_host = std::env::var("GCE_METADATA_HOST")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            std::env::var("GCE_METADATA_ROOT")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        });
    let env_ip = std::env::var("GCE_METADATA_IP")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if env_host.is_none() && env_ip.is_none() {
        let gce_cache = config_dir.join("gce");
        if let Ok(meta) = fs::metadata(&gce_cache)
            && let Ok(modified) = meta.modified()
            && let Ok(age) = modified.elapsed()
            && age < std::time::Duration::from_secs(600)
            && let Ok(contents) = fs::read_to_string(&gce_cache)
        {
            if contents.trim().eq_ignore_ascii_case("false") {
                return None;
            }
        } else {
            let on_gce_dmi = [
                "/sys/class/dmi/id/product_name",
                "/sys/class/dmi/id/sys_vendor",
            ]
            .iter()
            .any(|p| {
                fs::read_to_string(p)
                    .ok()
                    .is_some_and(|s| s.contains("Google"))
            });
            if !on_gce_dmi {
                return None;
            }
        }
    }
    let format_host_addr = |raw: &str| -> (String, String) {
        if raw.starts_with('[') {
            if raw.contains("]:") {
                (raw.to_string(), raw.to_string())
            } else {
                (raw.to_string(), format!("{raw}:80"))
            }
        } else if raw.matches(':').count() >= 2 {
            (format!("[{raw}]"), format!("[{raw}]:80"))
        } else if raw.contains(':') {
            (raw.to_string(), raw.to_string())
        } else {
            (raw.to_string(), format!("{raw}:80"))
        }
    };
    let raw_host = env_host
        .as_deref()
        .unwrap_or("metadata.google.internal")
        .trim_start_matches("http://")
        .trim_start_matches("https://")
        .trim_end_matches('/');
    let (host_header, addr_str) = format_host_addr(raw_host);
    let fallback_ip = env_ip.unwrap_or_else(|| "169.254.169.254".to_string());
    let (_, fallback_addr) = format_host_addr(
        fallback_ip
            .trim_start_matches("http://")
            .trim_start_matches("https://")
            .trim_end_matches('/'),
    );
    let addrs: Vec<SocketAddr> = match addr_str.to_socket_addrs() {
        Ok(it) => {
            let v: Vec<SocketAddr> = it.collect();
            if v.is_empty() && env_host.is_none() {
                fallback_addr.parse().into_iter().collect()
            } else {
                v
            }
        }
        Err(_) if env_host.is_none() => fallback_addr.parse().into_iter().collect(),
        Err(_) => Vec::new(),
    };
    let mut connected = None;
    for addr in addrs {
        if let Ok(s) = TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(400)) {
            connected = Some(s);
            break;
        }
    }
    let mut s = connected?;
    let _ = s.set_read_timeout(Some(std::time::Duration::from_secs(2)));
    let _ = s.set_write_timeout(Some(std::time::Duration::from_secs(2)));
    let req = format!(
        "GET {path_and_query} HTTP/1.1\r\nHost: {host_header}\r\nMetadata-Flavor: Google\r\nConnection: close\r\n\r\n"
    );
    s.write_all(req.as_bytes()).ok()?;
    let mut resp = Vec::new();
    let mut buf = [0u8; 4096];
    let mut sep_pos: Option<usize> = None;
    let mut content_length: Option<usize> = None;
    loop {
        match s.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                resp.extend_from_slice(&buf[..n]);
                if sep_pos.is_none()
                    && let Some(pos) = resp.windows(4).position(|w| w == b"\r\n\r\n")
                {
                    sep_pos = Some(pos);
                    let hdr_str = String::from_utf8_lossy(&resp[..pos]);
                    for line in hdr_str.lines().skip(1) {
                        if let Some((k, v)) = line.split_once(':')
                            && k.trim().eq_ignore_ascii_case("content-length")
                        {
                            content_length = v.trim().parse::<usize>().ok();
                        }
                    }
                }
                if let (Some(pos), Some(cl)) = (sep_pos, content_length)
                    && resp.len() >= pos + 4 + cl
                {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    let pos = sep_pos?;
    let hdr_str = String::from_utf8_lossy(&resp[..pos]);
    let status_line = hdr_str.lines().next()?;
    let status: u16 = status_line.split_whitespace().nth(1)?.parse().ok()?;
    if !(200..300).contains(&status) {
        return None;
    }
    let has_google_flavor = hdr_str.lines().skip(1).any(|line| {
        line.split_once(':').is_some_and(|(k, v)| {
            k.trim().eq_ignore_ascii_case("metadata-flavor")
                && v.trim().eq_ignore_ascii_case("google")
        })
    });
    if !has_google_flavor {
        return None;
    }
    let is_chunked = hdr_str.lines().skip(1).any(|line| {
        line.split_once(':').is_some_and(|(k, v)| {
            k.trim().eq_ignore_ascii_case("transfer-encoding")
                && v.to_ascii_lowercase().contains("chunked")
        })
    });
    let body_slice = &resp[pos + 4..];
    if is_chunked {
        let decoded = decode_gce_chunked_body(body_slice)?;
        return Some(String::from_utf8_lossy(&decoded).into_owned());
    }
    let body_bytes = if let Some(cl) = content_length {
        &body_slice[..cl.min(body_slice.len())]
    } else {
        body_slice
    };
    Some(String::from_utf8_lossy(body_bytes).into_owned())
}

fn is_valid_netloc_host(host: &str) -> bool {
    if host.is_empty() {
        return false;
    }
    // Match upstream `validators.py:55-60` (`_VALID_ENDPOINT_OVERRIDE_REGEX`):
    // 1. Domain name: `[A-Z0-9](?:[A-Z0-9-.])+`
    let bytes = host.as_bytes();
    if bytes.len() >= 2
        && bytes[0].is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'-' || *b == b'.')
    {
        return true;
    }
    // 2. IPv4: `\d{1,3}\.\d{1,3}\.\d{1,3}\.\d{1,3}`
    let parts: Vec<&str> = host.split('.').collect();
    if parts.len() == 4
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.len() <= 3 && p.chars().all(|c| c.is_ascii_digit()))
    {
        return true;
    }
    // 3. IPv6: `\[?[A-F0-9]*:[A-F0-9:]+\]?` (case-insensitive)
    let stripped_v6 = host.strip_prefix('[').unwrap_or(host);
    let stripped_v6 = stripped_v6.strip_suffix(']').unwrap_or(stripped_v6);
    if let Some(colon_idx) = stripped_v6.find(':') {
        let after = &stripped_v6[colon_idx + 1..];
        if !after.is_empty()
            && stripped_v6
                .chars()
                .all(|c| c.is_ascii_hexdigit() || c == ':')
        {
            return true;
        }
    }
    false
}

fn split_host_and_optional_port(authority: &str) -> Option<(&str, Option<&str>)> {
    if authority.is_empty() {
        return None;
    }
    if is_valid_netloc_host(authority) {
        return Some((authority, None));
    }
    if let Some((h, p)) = authority.rsplit_once(':')
        && !p.is_empty()
        && p.chars().all(|c| c.is_ascii_digit())
        && is_valid_netloc_host(h)
    {
        return Some((h, Some(p)));
    }
    None
}

/// Returns `true` for any Unicode character where Python 3 `str.isdigit()` is true
/// (General Category `Nd` plus Unicode `Numeric_Type=Digit` superscripts/subscripts/circled digits).
pub fn is_py_isdigit(c: char) -> bool {
    if unicode_decimal_digit(c).is_some() {
        return true;
    }
    let cp = c as u32;
    const EXTRA_DIGIT_RANGES: &[(u32, u32)] = &[
        (0x00B2, 0x00B3),
        (0x00B9, 0x00B9),
        (0x1369, 0x1371),
        (0x19DA, 0x19DA),
        (0x2070, 0x2070),
        (0x2074, 0x2079),
        (0x2080, 0x2089),
        (0x2460, 0x2468),
        (0x2474, 0x247C),
        (0x2488, 0x2490),
        (0x24EA, 0x24EA),
        (0x24F5, 0x24FD),
        (0x24FF, 0x24FF),
        (0x2776, 0x277E),
        (0x2780, 0x2788),
        (0x278A, 0x2792),
        (0x10A40, 0x10A43),
        (0x10E60, 0x10E68),
        (0x11052, 0x1105A),
        (0x1F100, 0x1F10A),
    ];
    EXTRA_DIGIT_RANGES
        .iter()
        .any(|&(lo, hi)| cp >= lo && cp <= hi)
}

/// Map any Unicode General Category `Nd` decimal digit character to its 0..=9 digit value,
/// matching Python 3 `int()`, `str.isdigit()`, and `\d` regex semantics.
pub fn unicode_decimal_digit(c: char) -> Option<u8> {
    if c.is_ascii_digit() {
        return Some((c as u32 - '0' as u32) as u8);
    }
    let cp = c as u32;
    const ND_RANGES: &[(u32, u32)] = &[
        (0x0660, 0x0669),   // Arabic-Indic
        (0x06F0, 0x06F9),   // Extended Arabic-Indic
        (0x07C0, 0x07C9),   // NKo
        (0x0966, 0x096F),   // Devanagari
        (0x09E6, 0x09EF),   // Bengali
        (0x0A66, 0x0A6F),   // Gurmukhi
        (0x0AE6, 0x0AEF),   // Gujarati
        (0x0B66, 0x0B6F),   // Oriya
        (0x0BE6, 0x0BEF),   // Tamil
        (0x0C66, 0x0C6F),   // Telugu
        (0x0CE6, 0x0CEF),   // Kannada
        (0x0D66, 0x0D6F),   // Malayalam
        (0x0DE6, 0x0DEF),   // Sinhala Lith
        (0x0E50, 0x0E59),   // Thai
        (0x0ED0, 0x0ED9),   // Lao
        (0x0F20, 0x0F29),   // Tibetan
        (0x1040, 0x1049),   // Myanmar
        (0x1090, 0x1099),   // Myanmar Shan
        (0x17E0, 0x17E9),   // Khmer
        (0x1810, 0x1819),   // Mongolian
        (0x1946, 0x194F),   // Limbu
        (0x19D0, 0x19D9),   // New Tai Lue
        (0x1A80, 0x1A89),   // Tai Tham Hora
        (0x1A90, 0x1A99),   // Tai Tham Tham
        (0x1B50, 0x1B59),   // Balinese
        (0x1BB0, 0x1BB9),   // Sundanese
        (0x1C40, 0x1C49),   // Lepcha
        (0x1C50, 0x1C59),   // Ol Chiki
        (0xA620, 0xA629),   // Vai
        (0xA8D0, 0xA8D9),   // Saurashtra
        (0xA900, 0xA909),   // Kayah Li
        (0xA9D0, 0xA9D9),   // Javanese
        (0xA9F0, 0xA9F9),   // Myanmar Tai Laing
        (0xAA50, 0xAA59),   // Cham
        (0xABF0, 0xABF9),   // Meetei Mayek
        (0xFF10, 0xFF19),   // Fullwidth
        (0x104A0, 0x104A9), // Osmanya
        (0x11066, 0x1106F), // Brahmi
        (0x110F0, 0x110F9), // Sora Sompeng
        (0x11136, 0x1113F), // Chakma
        (0x111D0, 0x111D9), // Sharada
        (0x112F0, 0x112F9), // Khudawadi
        (0x11450, 0x11459), // Newa
        (0x114D0, 0x114D9), // Tirhuta
        (0x11650, 0x11659), // Modi
        (0x116C0, 0x116C9), // Takri
        (0x11730, 0x11739), // Ahom
        (0x118E0, 0x118E9), // Warang Citi
        (0x11C50, 0x11C59), // Bhaiksuki
        (0x11D50, 0x11D59), // Masaram Gondi
        (0x11DA0, 0x11DA9), // Gunjala Gondi
        (0x16A60, 0x16A69), // Mro
        (0x16B50, 0x16B59), // Pahawh Hmong
        (0x1D7CE, 0x1D7D7), // Mathematical Bold
        (0x1D7D8, 0x1D7E1), // Mathematical Double-Struck
        (0x1D7E2, 0x1D7EB), // Mathematical Sans-Serif
        (0x1D7EC, 0x1D7F5), // Mathematical Sans-Serif Bold
        (0x1D7F6, 0x1D7FF), // Mathematical Monospace
        (0x1E950, 0x1E959), // Adlam
    ];
    for &(lo, hi) in ND_RANGES {
        if cp >= lo && cp <= hi {
            return Some((cp - lo) as u8);
        }
    }
    None
}

/// Normalize a Python `int(s)` literal to canonical ASCII digits (with optional leading `-`),
/// stripping surrounding whitespace and accepting PEP-515 single underscores and Unicode `Nd` digits.
pub fn parse_py_int_str(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let (neg, body) = if let Some(rest) = s.strip_prefix('-') {
        (true, rest)
    } else if let Some(rest) = s.strip_prefix('+') {
        (false, rest)
    } else {
        (false, s)
    };
    if body.is_empty() || body.starts_with('_') || body.ends_with('_') {
        return None;
    }
    let mut cleaned = String::with_capacity(body.len() + 1);
    if neg {
        cleaned.push('-');
    }
    let mut prev_underscore = false;
    let mut saw_digit = false;
    for ch in body.chars() {
        if ch == '_' {
            if prev_underscore {
                return None;
            }
            prev_underscore = true;
        } else {
            let d = unicode_decimal_digit(ch)?;
            prev_underscore = false;
            saw_digit = true;
            cleaned.push((b'0' + d) as char);
        }
    }
    if !saw_digit {
        return None;
    }
    Some(cleaned)
}

/// Parse a base-10 integer matching Python `int(s)` (strips surrounding whitespace, accepts
/// PEP-515 underscores, Unicode `Nd` digits, and arbitrary-precision integers saturating to
/// `i64::MAX`/`i64::MIN` so validators like `core/max_log_days` match Python's unbounded `int`).
pub fn parse_py_int(raw: &str) -> Option<i64> {
    let cleaned = parse_py_int_str(raw)?;
    match cleaned.parse::<i64>() {
        Ok(n) => Some(n),
        Err(e) => match e.kind() {
            std::num::IntErrorKind::PosOverflow => Some(i64::MAX),
            std::num::IntErrorKind::NegOverflow => Some(i64::MIN),
            _ => None,
        },
    }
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
    // Matches upstream `_VALID_ENDPOINT_OVERRIDE_REGEX`: `(?:/|[/?]\S+/)`
    let valid_tail = tail == "/"
        || (tail.len() >= 3 && tail.ends_with('/') && !tail.chars().any(char::is_whitespace));
    if !valid_tail {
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
        if let Some(t) = tail {
            let valid_tail = t == "/"
                || (t.len() >= 3 && t.ends_with('/') && !t.chars().any(char::is_whitespace));
            if !valid_tail {
                return false;
            }
        }
        if let Some((host, _)) = split_host_and_optional_port(authority) {
            return is_valid_netloc_host(host);
        }
        return false;
    }
    // Pure gRPC: host:port (split on last `:` directly so unbracketed IPv6 + port like `::1:443`
    // backtracks properly per upstream `validators.py:77-84` `_PURE_GRPC`).
    if let Some((host, port)) = value.rsplit_once(':')
        && !port.is_empty()
        && port.chars().all(|c| c.is_ascii_digit())
        && is_valid_netloc_host(host)
    {
        return true;
    }
    false
}

/// Parse an upstream `times.ParseDuration` shorthand or ISO-8601 duration into signed seconds.
/// Supports optional leading `+`/`-`, ISO-8601 (`P[nY][nM][nW][nD][T[nH][nM][nS]]`),
/// and shorthand (`10`, `30s`, `2m`, `1h30m`, `500ms`, `1d`, etc.).
pub fn parse_duration_seconds(raw: &str, default_suffix: &str) -> std::result::Result<f64, String> {
    if raw.is_empty() {
        return Err("Duration cannot be empty.".into());
    }
    // Upstream `times.ParseDuration`: `int(string)` accepts surrounding whitespace for bare integers,
    // whereas `iso_duration.Duration.Parse` rejects leading/trailing whitespace on non-integer strings.
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Duration cannot be empty.".into());
    }
    if let Some(cleaned) = parse_py_int_str(trimmed) {
        let val: f64 = cleaned
            .parse()
            .map_err(|_| format!("Invalid duration [{raw}]."))?;
        let scaled = scale_duration_unit(val, default_suffix)
            .ok_or_else(|| format!("Invalid default suffix [{default_suffix}]."))?;
        return Ok(scaled);
    }
    if raw != trimmed {
        return Err(format!("Invalid duration [{raw}]."));
    }
    let (sign, body) = if let Some(rest) = raw.strip_prefix('-') {
        (-1.0f64, rest)
    } else if let Some(rest) = raw.strip_prefix('+') {
        (1.0f64, rest)
    } else {
        (1.0f64, raw)
    };
    if body.is_empty() {
        return Err(format!("Invalid duration [{raw}]."));
    }
    // Unified parser matching upstream `iso_duration.py:250-319` (`Duration.Parse`):
    // - Optional leading `P` puts `M` into calendar-month mode until `T` or a time unit or second `M`.
    // - Without leading `P`, `M` is minutes (time mode), yet an embedded `T` separator (`1dT2h`, `1mT30s`, `T10S`) is still valid.
    // - Empty body with `P`, `PT`, or `T` parses as 0.0 seconds.
    let (has_p, iso) = if let Some(rest) = body.strip_prefix('P').or_else(|| body.strip_prefix('p'))
    {
        (true, rest)
    } else {
        (false, body)
    };
    if has_p && iso == "0" {
        return Ok(0.0);
    }
    let mut total_years = 0.0f64;
    let mut total_months = 0.0f64;
    let mut total_days = 0.0f64;
    let mut total_hours = 0.0f64;
    let mut total_minutes = 0.0f64;
    let mut total_seconds_part = 0.0f64;
    let mut t_separator = false;
    let mut t_implied = !has_p;
    let mut chars = iso.chars().peekable();
    let mut any_unit = false;
    let mut saw_subsecond = false;
    while let Some(&c) = chars.peek() {
        if c.is_ascii_whitespace() {
            return Err(format!(
                "Duration unit '{}' must be preceded by a number.",
                chars.collect::<String>()
            ));
        }
        if c == 'T' || c == 't' {
            if t_separator {
                return Err(format!("Invalid ISO-8601 duration [{raw}]."));
            }
            t_separator = true;
            chars.next();
            continue;
        }
        if saw_subsecond {
            return Err(format!("Sub-second unit must be last in duration [{raw}]."));
        }
        let mut num_buf = String::new();
        while let Some(&ch) = chars.peek() {
            if let Some(d) = unicode_decimal_digit(ch) {
                num_buf.push((b'0' + d) as char);
                chars.next();
            } else if ch == '.' || ch == ',' {
                num_buf.push('.');
                chars.next();
            } else {
                break;
            }
        }
        if num_buf.is_empty() {
            let mut bad = String::new();
            while let Some(&ch) = chars.peek() {
                if unicode_decimal_digit(ch).is_some() || ch == '.' || ch == ',' {
                    break;
                }
                bad.push(ch);
                chars.next();
            }
            return Err(format!(
                "Duration unit '{bad}' must be preceded by a number."
            ));
        }
        let mut unit_buf = String::new();
        while let Some(&ch) = chars.peek() {
            if ch.is_ascii_alphabetic() {
                let cu = ch.to_ascii_uppercase();
                if cu == 'T' && unit_buf.is_empty() {
                    break;
                }
                unit_buf.push(cu);
                chars.next();
                if unit_buf.len() == 1 && !matches!(cu, 'M' | 'U' | 'N') {
                    break;
                }
                if unit_buf.len() == 1
                    && !matches!(chars.peek().map(|x| x.to_ascii_uppercase()), Some('S'))
                {
                    break;
                }
                if unit_buf.len() == 2 {
                    break;
                }
            } else {
                break;
            }
        }
        if unit_buf.is_empty() {
            return Err("Duration must end with time part character.".into());
        }
        let val: f64 = num_buf
            .parse()
            .map_err(|_| format!("Invalid number '{num_buf}' in duration [{raw}]."))?;
        let in_time = t_separator || t_implied;
        match (in_time, unit_buf.as_str()) {
            (_, "Y") => {
                total_years += val;
            }
            (false, "M") => {
                total_months += val;
                t_implied = true;
            }
            (_, "W") => {
                total_days += val * 7.0;
            }
            (_, "D") => {
                total_days += val;
            }
            (_, "H") => {
                t_implied = true;
                total_hours += val;
            }
            (true, "M") => {
                total_minutes += val;
            }
            (_, "S") => {
                t_implied = true;
                total_seconds_part += val;
            }
            (_, "MS") => {
                t_implied = true;
                saw_subsecond = true;
                total_seconds_part += val / 1_000.0;
            }
            (_, "US") => {
                t_implied = true;
                saw_subsecond = true;
                total_seconds_part += val / 1_000_000.0;
            }
            (_, "NS") => {
                t_implied = true;
                saw_subsecond = true;
                total_seconds_part += val / 1_000_000_000.0;
            }
            _ => {
                return Err(format!("Unknown duration unit '{unit_buf}' in [{raw}]."));
            }
        }
        any_unit = true;
    }
    if !any_unit && !has_p && !t_separator {
        return Err(format!("Invalid duration [{raw}]."));
    }
    // Upstream `iso_duration.py:200-205`: `calendar` starts False and only becomes True in
    // `_Normalize()` when `days`, `months`, or `years` is non-zero.
    Ok(sign
        * normalize_iso_duration_seconds(
            total_years,
            total_months,
            total_days,
            total_hours,
            total_minutes,
            total_seconds_part,
            false,
        ))
}

/// Exact port of upstream `googlecloudsdk/core/util/iso_duration.py:Duration._Normalize`.
fn normalize_iso_duration_seconds(
    mut years: f64,
    mut months: f64,
    mut days: f64,
    mut hours: f64,
    mut minutes: f64,
    mut seconds: f64,
    mut calendar: bool,
) -> f64 {
    const DAYS_PER_YEAR: f64 = 365.2422;
    const MONTHS_PER_YEAR: f64 = 12.0;
    const HOURS_PER_DAY: f64 = 24.0;
    const MINUTES_PER_HOUR: f64 = 60.0;
    const SECONDS_PER_MINUTE: f64 = 60.0;
    const SECONDS_PER_HOUR: f64 = 3600.0;
    const SECONDS_PER_DAY: f64 = 86400.0;
    const SECONDS_PER_YEAR: f64 = DAYS_PER_YEAR * SECONDS_PER_DAY;
    const SECONDS_PER_MONTH: f64 = SECONDS_PER_YEAR / MONTHS_PER_YEAR;
    const MICROSECONDS_PER_SECOND: f64 = 1_000_000.0;

    // Guard against integer overflow for astronomical durations (e.g. `99999999999999999999s`):
    // Python uses arbitrary-precision ints, so compute directly in f64 when outside safe i128 bounds.
    if [years, months, days, hours, minutes, seconds]
        .iter()
        .any(|v| !v.is_finite() || v.abs() > 1e25)
    {
        return years * SECONDS_PER_YEAR
            + months * SECONDS_PER_MONTH
            + days * SECONDS_PER_DAY
            + hours * SECONDS_PER_HOUR
            + minutes * SECONDS_PER_MINUTE
            + seconds;
    }

    fn percolate(f: f64) -> (i128, f64) {
        let int_value = f.trunc() as i128;
        let r4 = (f * 10_000.0).round() / 10_000.0;
        let frac = ((r4 - int_value as f64) * 10_000.0).round() / 10_000.0;
        (int_value, frac)
    }

    let (y_i, frac) = percolate(years);
    years = y_i as f64;
    if frac != 0.0 {
        days += DAYS_PER_YEAR * frac;
    }

    let (mo_i, frac) = percolate(months);
    months = mo_i as f64;
    if frac != 0.0 {
        days += ((DAYS_PER_YEAR * frac / MONTHS_PER_YEAR).trunc()) as i128 as f64;
    }

    let (d_i, frac) = percolate(days);
    days = d_i as f64;
    if frac != 0.0 {
        hours += HOURS_PER_DAY * frac;
    }

    let (h_i, frac) = percolate(hours);
    hours = h_i as f64;
    if frac != 0.0 {
        minutes += MINUTES_PER_HOUR * frac;
    }

    let (m_i, frac) = percolate(minutes);
    minutes = m_i as f64;
    if frac != 0.0 {
        seconds += SECONDS_PER_MINUTE * frac;
    }

    let (s_i, frac) = percolate(seconds);
    let mut s_int = s_i;
    let mut us_int = if frac != 0.0 {
        (MICROSECONDS_PER_SECOND * frac).trunc() as i128
    } else {
        0
    };

    let mut total_seconds = 0.0f64;

    let carry = us_int / 1_000_000;
    us_int -= carry * 1_000_000;
    total_seconds += us_int as f64 / MICROSECONDS_PER_SECOND;
    s_int += carry;

    let carry = s_int / 60;
    s_int -= carry * 60;
    total_seconds += s_int as f64;
    let mut m_int = m_i + carry;

    let carry = m_int / 60;
    m_int -= carry * 60;
    total_seconds += m_int as f64 * SECONDS_PER_MINUTE;
    let mut h_int = h_i + carry;

    let mut d_int = d_i;
    let mut mo_int = mo_i;
    let mut y_int = y_i;

    if !calendar {
        if d_int != 0 || mo_int != 0 || y_int != 0 {
            calendar = true;
        } else {
            total_seconds += h_int as f64 * SECONDS_PER_HOUR;
            return total_seconds;
        }
    }
    let _ = (years, months, days, hours, minutes, seconds, calendar);

    let carry = h_int / 24;
    h_int -= carry * 24;
    total_seconds += h_int as f64 * SECONDS_PER_HOUR;
    d_int += carry;

    let leap_days = (DAYS_PER_YEAR + 1.0).trunc() as i128;
    if d_int >= leap_days {
        d_int -= leap_days;
        y_int += 1;
    } else if d_int <= -leap_days {
        d_int += leap_days;
        y_int -= 1;
    }
    let carry = (d_int as f64 / DAYS_PER_YEAR).trunc() as i128;
    d_int -= (carry as f64 * DAYS_PER_YEAR).trunc() as i128;
    total_seconds += d_int as f64 * SECONDS_PER_DAY;
    y_int += carry;

    let carry = mo_int / 12;
    mo_int -= carry * 12;
    total_seconds += mo_int as f64 * SECONDS_PER_MONTH;
    y_int += carry;
    total_seconds += y_int as f64 * SECONDS_PER_YEAR;

    total_seconds.round() + us_int as f64 / MICROSECONDS_PER_SECOND
}

fn scale_duration_unit(val: f64, unit: &str) -> Option<f64> {
    const DAYS_PER_YEAR: f64 = 365.2422;
    match unit.to_ascii_lowercase().as_str() {
        "ns" => Some(val / 1_000_000_000.0),
        "us" => Some(val / 1_000_000.0),
        "ms" => Some(val / 1_000.0),
        "s" => Some(val),
        "m" => Some(val * 60.0),
        "h" => Some(val * 3600.0),
        "d" => Some(val * 86400.0),
        "w" => Some(val * 7.0 * 86400.0),
        "y" => Some(val * DAYS_PER_YEAR * 86400.0),
        _ => None,
    }
}

fn is_valid_human_readable_byte_amount(raw: &str) -> bool {
    if raw.is_empty() {
        return false;
    }
    let idx = raw
        .find(|c: char| unicode_decimal_digit(c).is_none())
        .unwrap_or(raw.len());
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
