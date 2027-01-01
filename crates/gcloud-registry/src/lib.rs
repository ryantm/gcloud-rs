use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum RegistryError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("codec error: {0}")]
    Codec(#[from] bincode::Error),
}

/// Complete compiled Google Cloud SDK surface and API registry.
/// Generated from upstream `google-cloud-sdk` by `gcloud-sdk-compiler` and
/// embedded or loaded in <1ms via zstd + bincode.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SdkRegistry {
    /// Upstream google-cloud-sdk VERSION string (e.g., "594.0.0")
    pub sdk_version: String,
    /// Map of `<api>/<version>` -> ApiSpec (e.g. "compute/v1", "cloudresourcemanager/v1")
    pub apis: BTreeMap<String, ApiSpec>,
    /// Default version per API name (e.g. "compute" -> "v1")
    pub default_api_versions: BTreeMap<String, String>,
    /// Map of resource spec ref (`module.path:key`) -> ResourceSpec
    pub resource_specs: BTreeMap<String, ResourceSpec>,
    /// Map of command path (e.g. "projects list", "alpha access-context-manager ...") -> CommandEntry
    pub commands: BTreeMap<String, CommandEntry>,
    /// Map of group path (e.g. "compute instances", "") -> GroupEntry
    pub groups: BTreeMap<String, GroupEntry>,
    /// Summary statistics for telemetry and parity reporting
    pub stats: RegistryStats,
    /// Installed upstream SDK component versions (e.g. "bq" -> "2.1.42", "core" -> "2026.11.13")
    #[serde(default)]
    pub component_versions: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RegistryStats {
    pub total_apis: usize,
    pub total_api_versions: usize,
    pub total_api_methods: usize,
    pub total_collections: usize,
    pub total_resource_specs: usize,
    pub total_declarative_commands: usize,
    pub total_synthesized_python_commands: usize,
    pub total_python_commands: usize,
    pub total_command_groups: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiSpec {
    pub name: String,
    pub version: String,
    pub base_url: String,
    pub mtls_base_url: String,
    pub collections: BTreeMap<String, CollectionSpec>,
    /// Map of `method_id` (e.g. "compute.instances.list") -> MethodSpec
    pub methods: BTreeMap<String, MethodSpec>,
    /// Map of region name -> REP endpoint base URL parsed from `apis_map.py` tuple element 6.
    #[serde(default)]
    pub regional_endpoints: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CollectionSpec {
    /// Collection name without API prefix (e.g. "projects.zones.instances")
    pub name: String,
    /// URI template path (e.g. "projects/{project}/zones/{zone}/instances/{instance}")
    pub path: String,
    pub flat_paths: BTreeMap<String, String>,
    pub params: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MethodSpec {
    pub method_id: String,
    pub http_method: String,
    pub relative_path: String,
    pub flat_path: Option<String>,
    pub ordered_params: Vec<String>,
    pub path_params: Vec<String>,
    pub query_params: Vec<String>,
    pub request_field: Option<String>,
    pub request_type_name: Option<String>,
    pub response_type_name: Option<String>,
    pub supports_download: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceSpec {
    pub name: String,
    pub collection: String,
    pub request_id_field: Option<String>,
    pub attributes: Vec<ResourceAttribute>,
    /// For multitype resource specs (`resources: [...]`), explicit name of the positional leaf attribute
    /// so unioned parent attributes (organization/folder/project) are never mistaken for the leaf.
    #[serde(default)]
    pub leaf_attribute: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceAttribute {
    pub parameter_name: String,
    pub attribute_name: String,
    pub property: Option<String>,
    pub help: Option<String>,
    #[serde(default)]
    pub default_value: Option<String>,
    #[serde(default)]
    pub fallthrough_properties: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArgumentGroupConstraint {
    pub required: bool,
    pub mutex: bool,
    pub branches: Vec<Vec<String>>,
    #[serde(default)]
    pub release_tracks: Vec<ReleaseTrack>,
    /// For non-mutex groups containing `required: true` child params/subgroups:
    /// whenever ANY branch in this group is active, every flag in `required_when_active` must be set.
    #[serde(default)]
    pub required_when_active: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum ReleaseTrack {
    Ga,
    Beta,
    Alpha,
    Preview,
}

impl ReleaseTrack {
    pub fn from_str_upper(s: &str) -> Option<Self> {
        match s.trim().to_ascii_uppercase().as_str() {
            "GA" => Some(Self::Ga),
            "BETA" => Some(Self::Beta),
            "ALPHA" => Some(Self::Alpha),
            "PREVIEW" => Some(Self::Preview),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroupEntry {
    pub path: String,
    pub brief: String,
    pub subcommands: Vec<String>,
    pub subgroups: Vec<String>,
    pub release_tracks: Vec<ReleaseTrack>,
    /// Exact non-hidden GA subgroups from `STATIC_COMPLETION_CLI_TREE`
    #[serde(default)]
    pub public_ga_subgroups: Vec<String>,
    /// Exact non-hidden GA subcommands from `STATIC_COMPLETION_CLI_TREE`
    #[serde(default)]
    pub public_ga_subcommands: Vec<String>,
    /// Exact non-hidden subgroups per release track from `STATIC_COMPLETION_CLI_TREE`
    #[serde(default)]
    pub public_track_subgroups: BTreeMap<ReleaseTrack, Vec<String>>,
    /// Exact non-hidden subcommands per release track from `STATIC_COMPLETION_CLI_TREE`
    #[serde(default)]
    pub public_track_subcommands: BTreeMap<ReleaseTrack, Vec<String>>,
    /// Release tracks where this group is non-hidden (present in `STATIC_COMPLETION_CLI_TREE`)
    #[serde(default)]
    pub public_tracks: Vec<ReleaseTrack>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommandEntry {
    /// Canonical space-separated command path without track prefix (e.g. "compute instances list")
    pub path: String,
    pub release_tracks: Vec<ReleaseTrack>,
    /// Release tracks where this command is non-hidden (present in `STATIC_COMPLETION_CLI_TREE`)
    #[serde(default)]
    pub public_tracks: Vec<ReleaseTrack>,
    pub kind: CommandKind,
    pub brief: String,
    pub description: String,
    pub examples: String,
    pub read_only: Option<bool>,
    pub declarative: Option<DeclarativeCommandSpec>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CommandKind {
    DeclarativeYaml,
    SynthesizedPython,
    PythonSurface,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeclarativeCommandSpec {
    pub api_version: Option<String>,
    #[serde(default)]
    pub track_api_versions: BTreeMap<ReleaseTrack, String>,
    pub collection: String,
    /// Additional collections for multitype YAML commands (`request.collection: [c1, c2, ...]`).
    #[serde(default)]
    pub alt_collections: Vec<String>,
    /// Per-track overrides preserved across multi-doc YAML / `_PARTIALS_` merging.
    #[serde(default)]
    pub track_collections: BTreeMap<ReleaseTrack, String>,
    #[serde(default)]
    pub track_resource_refs: BTreeMap<ReleaseTrack, String>,
    #[serde(default)]
    pub track_resource_inlines: BTreeMap<ReleaseTrack, ResourceSpec>,
    #[serde(default)]
    pub track_async_collections: BTreeMap<ReleaseTrack, String>,
    pub method: String,
    /// JSON-serialized static field values (stored as strings for fast zero-any bincode decoding)
    pub static_fields: BTreeMap<String, String>,
    #[serde(default)]
    pub track_static_fields: BTreeMap<ReleaseTrack, BTreeMap<String, String>>,
    /// Release tracks actually backed by non-`is_python_command` declarative YAML docs.
    /// Empty means all `CommandEntry::release_tracks` are declarative.
    #[serde(default)]
    pub declarative_tracks: Vec<ReleaseTrack>,
    pub resource_ref: Option<String>,
    pub resource_inline: Option<ResourceSpec>,
    pub resource_is_positional: bool,
    pub params: Vec<DeclarativeParam>,
    pub output_format: Option<String>,
    #[serde(default)]
    pub track_output_formats: BTreeMap<ReleaseTrack, String>,
    pub response_id_field: Option<String>,
    #[serde(default)]
    pub response_result_attribute: Option<String>,
    pub async_collection: Option<String>,
    #[serde(default = "default_true")]
    pub async_extract_resource_result: bool,
    #[serde(default)]
    pub iam_policy_version: Option<u8>,
    #[serde(default)]
    pub track_iam_policy_versions: BTreeMap<ReleaseTrack, u8>,
    #[serde(default)]
    pub iam_get_policy_version_path: Option<String>,
    #[serde(default)]
    pub iam_set_policy_request_path: Option<String>,
    #[serde(default)]
    pub update_read_modify_update: bool,
    #[serde(default)]
    pub update_disable_auto_field_mask: bool,
    #[serde(default)]
    pub has_additional_arguments_hook: bool,
    #[serde(default)]
    pub removed_flags: Vec<String>,
    #[serde(default)]
    pub is_list: bool,
    #[serde(default)]
    pub request_id_field: Option<String>,
    #[serde(default)]
    pub disable_paging_flags: bool,
    #[serde(default)]
    pub command_type: Option<String>,
    #[serde(default)]
    pub groups: Vec<ArgumentGroupConstraint>,
    /// `request.resource_method_params` mapping API field -> `{attribute}` template.
    #[serde(default)]
    pub resource_method_params: BTreeMap<String, String>,
    /// True when the `SET_IAM_POLICY` API request message has an `updateMask` field.
    #[serde(default)]
    pub set_iam_policy_has_update_mask: bool,
    /// Inject resource name into request body `name` field (`short` for Compute `insert`,
    /// `full` for `SetRunNameInBody` / AIP hooks).
    #[serde(default)]
    pub body_name_mode: Option<String>,
    /// Flags excluded via YAML `arguments.exclude` (e.g. `page-size`, `filter`, `sort-by`, `limit`, `uri`).
    #[serde(default)]
    pub excluded_flags: Vec<String>,
    /// Interactive confirmation prompt from `input.confirmation_prompt` (or default `DELETE` prompt).
    #[serde(default)]
    pub confirmation_prompt: Option<String>,
    /// `input.default_continue` (default `true` for standard prompts).
    #[serde(default = "default_true")]
    pub default_continue: bool,
    /// `output.flatten` default flatten keys for table/list output.
    #[serde(default)]
    pub output_flatten: Vec<String>,
    /// `async.result_attribute` dotted path extracted from completed LRO JSON.
    #[serde(default)]
    pub async_result_attribute: Option<String>,
    /// `async.method` polling method name (defaults to `"get"`; e.g. `"wait"` for Compute `POST .../wait`).
    #[serde(default)]
    pub async_method: Option<String>,
    /// `async.api_version` override for LRO polling.
    #[serde(default)]
    pub async_api_version: Option<String>,
    /// `async.request_issued_message` override for LRO status messages.
    #[serde(default)]
    pub async_request_issued_message: Option<String>,
    /// `request.disable_pagination` suppresses wire `pageSize`/`maxResults` and pagination loop.
    #[serde(default)]
    pub disable_pagination: bool,
    /// `request.disable_resource_check` suppresses post-LRO primary resource GET.
    #[serde(default)]
    pub disable_resource_check: bool,
    /// `request.display_resource_type` override for lifecycle stderr messages.
    #[serde(default)]
    pub display_resource_type: Option<String>,
    /// YAML `deprecate:` metadata (`is_removed`, `warning`, `error`).
    #[serde(default)]
    pub deprecate_is_removed: bool,
    #[serde(default)]
    pub deprecate_warning: Option<String>,
    #[serde(default)]
    pub deprecate_error: Option<String>,
    /// `response.error` embedded error inspection on HTTP 200 responses.
    #[serde(default)]
    pub response_error_field: Option<String>,
    #[serde(default)]
    pub response_error_code_field: Option<String>,
    #[serde(default)]
    pub response_error_message_field: Option<String>,
    /// `SUPPORTED`, `REQUIRED`, or `NOT_SUPPORTED` for regional endpoint routing.
    #[serde(default)]
    pub regional_endpoint_compatibility: Option<String>,
    /// Dotted prefixes of intermediate repeated `MessageField`s (e.g. `requests`, `requests.features`).
    #[serde(default)]
    pub repeated_message_paths: Vec<String>,
    /// Structured `type: { arg_dict: { spec: [...] } }` field specs keyed by `param.arg_name`.
    #[serde(default)]
    pub arg_dict_specs: BTreeMap<String, Vec<ArgDictSpecField>>,
    /// Recursive protobuf/YAML schemas for `arg_object` parameters keyed by `param.arg_name`.
    #[serde(default)]
    pub arg_object_schemas: BTreeMap<String, Vec<ArgObjectFieldSchema>>,
    /// True when a `SynthesizedPython` command's flags were backfilled from `STATIC_COMPLETION_CLI_TREE`.
    #[serde(default)]
    pub tree_flags_validated: bool,
    /// Resolved `updateMask`/`fieldMask` path (either top-level query param like `updateMask`
    /// or body-nested path like `patchServiceAccountRequest.updateMask`).
    #[serde(default)]
    pub update_mask_path: Option<String>,
    /// `import.abort_if_equivalent` from declarative `IMPORT` YAML commands.
    #[serde(default)]
    pub import_abort_if_equivalent: bool,
    /// `import.create_if_not_exists` from declarative `IMPORT` YAML commands.
    #[serde(default)]
    pub import_create_if_not_exists: bool,
    /// `import.create_request.method` (default `create`) for `IMPORT` fallback.
    #[serde(default)]
    pub import_create_method: Option<String>,
    /// `import.create_request.collection` for `IMPORT` fallback.
    #[serde(default)]
    pub import_create_collection: Option<String>,
    /// Required top-level properties from `$SDK_ROOT/lib/googlecloudsdk/schemas/.../*.yaml` for `IMPORT`.
    #[serde(default)]
    pub import_required_fields: Vec<String>,
    /// Allowed non-output-only top-level properties from the export schema for `EXPORT`.
    #[serde(default)]
    pub export_schema_fields: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArgDictSpecField {
    pub arg_name: String,
    pub api_field: String,
    pub param_type: String,
    pub required: bool,
    #[serde(default)]
    pub choices: BTreeMap<String, String>,
    #[serde(default)]
    pub repeated: bool,
    #[serde(default)]
    pub list_delim: Option<char>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArgObjectFieldSchema {
    pub name: String,
    pub api_field: String,
    pub kind: String,
    pub repeated: bool,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub default_value: Option<String>,
    #[serde(default)]
    pub is_map_values: bool,
    #[serde(default)]
    pub choices: BTreeMap<String, String>,
    #[serde(default)]
    pub subfields: Vec<ArgObjectFieldSchema>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeclarativeParam {
    pub arg_name: String,
    pub api_field: String,
    pub required: bool,
    pub repeated: bool,
    /// True only when the upstream parameter uses `action: append` (multiple occurrences accumulate).
    /// Standard `ArgList`/`ArgDict` flags use `action: store` (last-wins across repeated flags).
    #[serde(default)]
    pub append: bool,
    pub param_type: String,
    pub default_value: Option<String>,
    pub help_text: String,
    pub choices: BTreeMap<String, String>,
    #[serde(default)]
    pub is_positional: bool,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub secondary_collection: Option<String>,
    #[serde(default)]
    pub secondary_resource_method_param: Option<String>,
    #[serde(default)]
    pub processor: Option<String>,
    #[serde(default)]
    pub release_tracks: Vec<ReleaseTrack>,
    /// Flag-level `action: { deprecated: { removed, warn, error } }` metadata.
    #[serde(default)]
    pub deprecate_removed: bool,
    #[serde(default)]
    pub deprecate_warn: Option<String>,
    #[serde(default)]
    pub deprecate_error: Option<String>,
}

const MAX_REGISTRY_DECOMPRESSED_BYTES: u64 = 256 * 1024 * 1024;
const MAX_SHARD_DECOMPRESSED_BYTES: u64 = 64 * 1024 * 1024;

fn bincode_deserialize_bounded<T: serde::de::DeserializeOwned>(
    bytes: &[u8],
    limit: u64,
) -> Result<T, RegistryError> {
    use bincode::Options;
    Ok(bincode::DefaultOptions::new()
        .with_fixint_encoding()
        .allow_trailing_bytes()
        .with_limit(limit)
        .deserialize(bytes)?)
}

fn read_zstd_bounded(slice: &[u8], limit: u64) -> Result<Vec<u8>, RegistryError> {
    let mut decoder = zstd::Decoder::new(slice)?;
    let mut raw = Vec::new();
    decoder
        .by_ref()
        .take(limit.saturating_add(1))
        .read_to_end(&mut raw)?;
    if raw.len() as u64 > limit {
        return Err(RegistryError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("Decompressed registry payload exceeds {limit} byte limit"),
        )));
    }
    Ok(raw)
}

fn to_u32_checked(val: usize, label: &str) -> Result<u32, RegistryError> {
    u32::try_from(val).map_err(|_| {
        RegistryError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("{label} ({val}) exceeds u32::MAX"),
        ))
    })
}

impl SdkRegistry {
    pub fn to_compressed_bytes(&self) -> Result<Vec<u8>, RegistryError> {
        let raw = bincode::serialize(self)?;
        let compressed = zstd::encode_all(raw.as_slice(), 6)?;
        Ok(compressed)
    }

    pub fn from_compressed_bytes(bytes: &[u8]) -> Result<Self, RegistryError> {
        let raw = read_zstd_bounded(bytes, MAX_REGISTRY_DECOMPRESSED_BYTES)?;
        bincode_deserialize_bounded(&raw, MAX_REGISTRY_DECOMPRESSED_BYTES)
    }

    pub fn save_to_file(&self, path: &Path) -> Result<(), RegistryError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let bytes = self.to_compressed_bytes()?;
        std::fs::write(path, bytes)?;
        Ok(())
    }

    pub fn load_from_file(path: &Path) -> Result<Self, RegistryError> {
        let bytes = std::fs::read(path)?;
        Self::from_compressed_bytes(&bytes)
    }

    pub fn find_api(&self, api_name: &str, version: Option<&str>) -> Option<&ApiSpec> {
        let canonical = match api_name {
            "sql" => "sqladmin",
            "transfer" => "storagetransfer",
            other => other,
        };
        let ver = version.map(|v| v.to_string()).or_else(|| {
            self.default_api_versions
                .get(canonical)
                .or_else(|| self.default_api_versions.get(api_name))
                .cloned()
        })?;
        self.apis
            .get(&format!("{canonical}/{ver}"))
            .or_else(|| self.apis.get(&format!("{api_name}/{ver}")))
    }

    pub fn find_command(&self, path: &str, track: ReleaseTrack) -> Option<&CommandEntry> {
        let entry = self.commands.get(path)?;
        if entry.release_tracks.contains(&track) {
            Some(entry)
        } else {
            None
        }
    }

    /// Compute a structured diff between an older registry and a newer registry.
    pub fn diff(&self, newer: &SdkRegistry) -> RegistryDiff {
        let mut added_commands = Vec::new();
        let mut removed_commands = Vec::new();
        let mut modified_commands = Vec::new();

        for (k, v) in &newer.commands {
            match self.commands.get(k) {
                None => added_commands.push(k.clone()),
                Some(old) => {
                    if old.kind != v.kind
                        || old.release_tracks != v.release_tracks
                        || old.declarative != v.declarative
                    {
                        modified_commands.push(k.clone());
                    }
                }
            }
        }
        for k in self.commands.keys() {
            if !newer.commands.contains_key(k) {
                removed_commands.push(k.clone());
            }
        }

        let mut added_apis = Vec::new();
        let mut removed_apis = Vec::new();
        for k in newer.apis.keys() {
            if !self.apis.contains_key(k) {
                added_apis.push(k.clone());
            }
        }
        for k in self.apis.keys() {
            if !newer.apis.contains_key(k) {
                removed_apis.push(k.clone());
            }
        }

        RegistryDiff {
            old_version: self.sdk_version.clone(),
            new_version: newer.sdk_version.clone(),
            added_apis,
            removed_apis,
            added_commands,
            removed_commands,
            modified_commands,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegistryDiff {
    pub old_version: String,
    pub new_version: String,
    pub added_apis: Vec<String>,
    pub removed_apis: Vec<String>,
    pub added_commands: Vec<String>,
    pub removed_commands: Vec<String>,
    pub modified_commands: Vec<String>,
}

/// Fast O(1) sharded binary archive for sub-millisecond single-command lookups
/// without decompressing all 210 APIs and 7,919 commands on startup.
const SHARD_MAGIC: &[u8; 8] = b"GCRS0001";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShardIndex {
    pub sdk_version: String,
    pub stats: RegistryStats,
    #[serde(default)]
    pub component_versions: BTreeMap<String, String>,
    pub default_api_versions: BTreeMap<String, String>,
    /// top-level group name -> (offset, len) into payload
    pub cmd_shards: BTreeMap<String, (u32, u32)>,
    /// `<api>/<version>` -> (offset, len) into payload
    pub api_shards: BTreeMap<String, (u32, u32)>,
    /// resource module prefix -> (offset, len) into payload
    pub res_shards: BTreeMap<String, (u32, u32)>,
    /// top-level group name (or "__root__") -> (offset, len) into payload
    pub group_shards: BTreeMap<String, (u32, u32)>,
}

pub struct ShardedRegistryView<'a> {
    pub index: ShardIndex,
    payload: &'a [u8],
}

impl SdkRegistry {
    /// Serialize into a sharded archive where each top-level command group and each API version
    /// is independently zstd-compressed for ~0.1ms single-command lookup.
    pub fn to_sharded_bytes(&self) -> Result<Vec<u8>, RegistryError> {
        let mut payload: Vec<u8> = Vec::new();
        let mut append_shard = |data: &[u8]| -> Result<(u32, u32), RegistryError> {
            let compressed = zstd::encode_all(data, 6)?;
            let off = to_u32_checked(payload.len(), "shard offset")?;
            let len = to_u32_checked(compressed.len(), "shard length")?;
            payload.extend_from_slice(&compressed);
            Ok((off, len))
        };

        // Shard commands by top-level token (e.g. "workflows", "compute")
        let mut cmd_buckets: BTreeMap<String, BTreeMap<String, CommandEntry>> = BTreeMap::new();
        for (k, v) in &self.commands {
            let top = k.split(' ').next().unwrap_or("__root__").to_string();
            cmd_buckets
                .entry(top)
                .or_default()
                .insert(k.clone(), v.clone());
        }
        let mut cmd_shards = BTreeMap::new();
        for (top, map) in cmd_buckets {
            let raw = bincode::serialize(&map)?;
            cmd_shards.insert(top, append_shard(&raw)?);
        }

        // Shard APIs by `<api>/<version>`
        let mut api_shards = BTreeMap::new();
        for (k, v) in &self.apis {
            let raw = bincode::serialize(v)?;
            api_shards.insert(k.clone(), append_shard(&raw)?);
        }

        // Shard resource specs by module path (before ':')
        let mut res_buckets: BTreeMap<String, BTreeMap<String, ResourceSpec>> = BTreeMap::new();
        for (k, v) in &self.resource_specs {
            let mod_key = k.split(':').next().unwrap_or("__misc__").to_string();
            res_buckets
                .entry(mod_key)
                .or_default()
                .insert(k.clone(), v.clone());
        }
        let mut res_shards = BTreeMap::new();
        for (mk, map) in res_buckets {
            let raw = bincode::serialize(&map)?;
            res_shards.insert(mk, append_shard(&raw)?);
        }

        // Shard groups by top-level token
        let mut grp_buckets: BTreeMap<String, BTreeMap<String, GroupEntry>> = BTreeMap::new();
        for (k, v) in &self.groups {
            let top = if k.is_empty() {
                "__root__".to_string()
            } else {
                k.split(' ').next().unwrap_or("__root__").to_string()
            };
            grp_buckets
                .entry(top)
                .or_default()
                .insert(k.clone(), v.clone());
        }
        let mut group_shards = BTreeMap::new();
        for (top, map) in grp_buckets {
            let raw = bincode::serialize(&map)?;
            group_shards.insert(top, append_shard(&raw)?);
        }

        let index = ShardIndex {
            sdk_version: self.sdk_version.clone(),
            stats: self.stats.clone(),
            component_versions: self.component_versions.clone(),
            default_api_versions: self.default_api_versions.clone(),
            cmd_shards,
            api_shards,
            res_shards,
            group_shards,
        };
        let index_bytes = bincode::serialize(&index)?;
        let idx_len_u32 = to_u32_checked(index_bytes.len(), "index length")?;
        let mut out = Vec::with_capacity(12 + index_bytes.len() + payload.len());
        out.extend_from_slice(SHARD_MAGIC);
        out.extend_from_slice(&idx_len_u32.to_le_bytes());
        out.extend_from_slice(&index_bytes);
        out.extend_from_slice(&payload);
        Ok(out)
    }

    pub fn save_sharded_to_file(&self, path: &Path) -> Result<(), RegistryError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let bytes = self.to_sharded_bytes()?;
        std::fs::write(path, bytes)?;
        Ok(())
    }
}

impl<'a> ShardedRegistryView<'a> {
    pub fn open(bytes: &'a [u8]) -> Result<Self, RegistryError> {
        if bytes.len() < 12 || &bytes[0..8] != SHARD_MAGIC {
            return Err(RegistryError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "Invalid sharded registry magic",
            )));
        }
        let idx_len = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
        let idx_end = 12usize.checked_add(idx_len).ok_or_else(|| {
            RegistryError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "Sharded registry index length overflow",
            ))
        })?;
        let idx_slice = bytes.get(12..idx_end).ok_or_else(|| {
            RegistryError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "Truncated sharded registry index",
            ))
        })?;
        let index: ShardIndex =
            bincode_deserialize_bounded(idx_slice, MAX_SHARD_DECOMPRESSED_BYTES)?;
        let payload = &bytes[idx_end..];
        Ok(Self { index, payload })
    }

    fn load_shard<T: serde::de::DeserializeOwned>(
        &self,
        span: (u32, u32),
    ) -> Result<T, RegistryError> {
        let start = span.0 as usize;
        let end = start.checked_add(span.1 as usize).ok_or_else(|| {
            RegistryError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "Shard span overflow",
            ))
        })?;
        let slice = self.payload.get(start..end).ok_or_else(|| {
            RegistryError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "Shard span out of bounds",
            ))
        })?;
        let raw = read_zstd_bounded(slice, MAX_SHARD_DECOMPRESSED_BYTES)?;
        bincode_deserialize_bounded(&raw, MAX_SHARD_DECOMPRESSED_BYTES)
    }

    pub fn get_command(&self, path: &str) -> Option<CommandEntry> {
        let top = path.split(' ').next()?;
        let span = *self.index.cmd_shards.get(top)?;
        let map: BTreeMap<String, CommandEntry> = self.load_shard(span).ok()?;
        map.get(path).cloned()
    }

    pub fn get_api(&self, api_name: &str, version: Option<&str>) -> Option<ApiSpec> {
        // Upstream `api_lib/util/apis_util.py:59-62`: `_API_NAME_ALIASES`
        let resolved_api = match api_name {
            "sql" => "sqladmin",
            "transfer" => "storagetransfer",
            other => other,
        };
        let ver = if let Some(v) = version {
            v.to_string()
        } else {
            self.index.default_api_versions.get(resolved_api).cloned()?
        };
        let key = format!("{resolved_api}/{ver}");
        let span = *self.index.api_shards.get(&key)?;
        self.load_shard(span).ok()
    }

    pub fn get_resource_spec(&self, ref_key: &str) -> Option<ResourceSpec> {
        let mod_key = ref_key.split(':').next()?;
        let span = *self.index.res_shards.get(mod_key)?;
        let map: BTreeMap<String, ResourceSpec> = self.load_shard(span).ok()?;
        map.get(ref_key).cloned()
    }

    pub fn list_shard_commands(&self, top_group: &str) -> Vec<String> {
        let Some(&span) = self.index.cmd_shards.get(top_group) else {
            return Vec::new();
        };
        let Ok(map) = self.load_shard::<BTreeMap<String, CommandEntry>>(span) else {
            return Vec::new();
        };
        map.into_keys().collect()
    }

    pub fn get_group(&self, path: &str) -> Option<GroupEntry> {
        let top = if path.is_empty() {
            "__root__"
        } else {
            path.split(' ').next().unwrap_or("__root__")
        };
        let span = *self.index.group_shards.get(top)?;
        let map: BTreeMap<String, GroupEntry> = self.load_shard(span).ok()?;
        map.get(path).cloned()
    }
}

/// Sharded zstd-compressed help-page archive (`gcloud-help.sharded.bin`) for
/// sub-millisecond, 100% byte-for-byte upstream `--help` / `help` / bare-gcloud output.
const HELP_SHARD_MAGIC: &[u8; 8] = b"GCHLP001";

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct HelpShardIndex {
    pub sdk_version: String,
    pub total_pages: usize,
    /// top-level group name (or "__root__") -> (offset, len) into payload
    pub shards: BTreeMap<String, (u32, u32)>,
}

pub struct ShardedHelpView<'a> {
    pub index: HelpShardIndex,
    payload: &'a [u8],
}

pub fn build_sharded_help_bytes(
    sdk_version: &str,
    pages: &BTreeMap<String, String>,
) -> Result<Vec<u8>, RegistryError> {
    let mut buckets: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for (k, v) in pages {
        let top = if k.is_empty() || k.starts_with("__") {
            "__root__".to_string()
        } else {
            k.split(' ').next().unwrap_or("__root__").to_string()
        };
        buckets.entry(top).or_default().insert(k.clone(), v.clone());
    }

    let mut payload: Vec<u8> = Vec::new();
    let mut shards = BTreeMap::new();
    for (top, map) in buckets {
        let raw = bincode::serialize(&map)?;
        let compressed = zstd::encode_all(raw.as_slice(), 19)?;
        let off = to_u32_checked(payload.len(), "help shard offset")?;
        let len = to_u32_checked(compressed.len(), "help shard length")?;
        payload.extend_from_slice(&compressed);
        shards.insert(top, (off, len));
    }

    let index = HelpShardIndex {
        sdk_version: sdk_version.to_string(),
        total_pages: pages.len(),
        shards,
    };
    let index_bytes = bincode::serialize(&index)?;
    let idx_len_u32 = to_u32_checked(index_bytes.len(), "help index length")?;
    let mut out = Vec::with_capacity(12 + index_bytes.len() + payload.len());
    out.extend_from_slice(HELP_SHARD_MAGIC);
    out.extend_from_slice(&idx_len_u32.to_le_bytes());
    out.extend_from_slice(&index_bytes);
    out.extend_from_slice(&payload);
    Ok(out)
}

pub fn save_sharded_help_to_file(
    sdk_version: &str,
    pages: &BTreeMap<String, String>,
    path: &Path,
) -> Result<(), RegistryError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let bytes = build_sharded_help_bytes(sdk_version, pages)?;
    std::fs::write(path, bytes)?;
    Ok(())
}

impl<'a> ShardedHelpView<'a> {
    pub fn open(bytes: &'a [u8]) -> Result<Self, RegistryError> {
        if bytes.len() < 12 || &bytes[0..8] != HELP_SHARD_MAGIC {
            return Err(RegistryError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "Invalid sharded help archive magic",
            )));
        }
        let idx_len = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
        let idx_end = 12usize.checked_add(idx_len).ok_or_else(|| {
            RegistryError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "Sharded help index length overflow",
            ))
        })?;
        let idx_slice = bytes.get(12..idx_end).ok_or_else(|| {
            RegistryError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "Truncated sharded help index",
            ))
        })?;
        let index: HelpShardIndex =
            bincode_deserialize_bounded(idx_slice, MAX_SHARD_DECOMPRESSED_BYTES)?;
        let payload = &bytes[idx_end..];
        Ok(Self { index, payload })
    }

    pub fn get_page(&self, key: &str) -> Option<String> {
        let top = if key.is_empty() || key.starts_with("__") {
            "__root__"
        } else {
            key.split(' ').next().unwrap_or("__root__")
        };
        let span = *self.index.shards.get(top)?;
        let start = span.0 as usize;
        let end = start.checked_add(span.1 as usize)?;
        let slice = self.payload.get(start..end)?;
        let raw = read_zstd_bounded(slice, MAX_SHARD_DECOMPRESSED_BYTES).ok()?;
        let map: BTreeMap<String, String> =
            bincode_deserialize_bounded(&raw, MAX_SHARD_DECOMPRESSED_BYTES).ok()?;
        map.get(key).cloned()
    }
}
