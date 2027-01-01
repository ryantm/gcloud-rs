use gcloud_auth::AuthManager;
use gcloud_core::{GcloudError, Result, RuntimeContext};
use gcloud_format::{DisplayOptions, format_list, format_single};
use gcloud_http::{HttpClient, build_query_string, format_api_error};
use gcloud_registry::{DeclarativeCommandSpec, MethodSpec, ResourceSpec, ShardedRegistryView};
use indexmap::IndexMap;
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// Parsed command-specific arguments (positionals + flags).
#[derive(Debug, Clone, Default)]
pub struct ParsedCmdArgs {
    pub positionals: Vec<String>,
    pub flags: IndexMap<String, Vec<String>>,
}

impl ParsedCmdArgs {
    pub fn flag(&self, name: &str) -> Option<&str> {
        self.flags
            .get(name)
            .and_then(|v| v.last())
            .map(|s| s.as_str())
    }

    pub fn flag_values(&self, name: &str) -> Vec<String> {
        self.flags.get(name).cloned().unwrap_or_default()
    }

    pub fn has_flag(&self, name: &str) -> bool {
        self.flags.contains_key(name)
    }

    /// Insert/append a flag value while moving `name` to the back of `IndexMap`
    /// so `bool_flag` rightmost-wins checks (`--foo --no-foo --foo`) are always exact.
    pub fn push_flag(&mut self, name: String, val: String) {
        let mut vals = self.flags.shift_remove(&name).unwrap_or_default();
        vals.push(val);
        self.flags.insert(name, vals);
    }

    pub fn bool_flag(&self, name: &str) -> bool {
        let neg_name = format!("no-{name}");
        let pos_idx = self.flags.get_index_of(name);
        let neg_idx = self.flags.get_index_of(&neg_name);
        match (pos_idx, neg_idx) {
            (Some(p), Some(n)) if n > p => return false,
            (None, Some(_)) => return false,
            _ => {}
        }
        self.flag(name)
            .map(|v| matches!(v.to_ascii_lowercase().as_str(), "true" | "1" | "yes" | ""))
            .unwrap_or(false)
    }
}

/// Execute ANY declarative YAML command compiled into `ShardedRegistryView` against ANY of the 210+ GCP APIs.
pub fn execute_declarative(
    ctx: &RuntimeContext,
    registry: &ShardedRegistryView<'_>,
    spec: &DeclarativeCommandSpec,
    args: &ParsedCmdArgs,
) -> Result<String> {
    let active_track = if ctx.command_dot_path.starts_with("gcloud.alpha.") {
        gcloud_registry::ReleaseTrack::Alpha
    } else if ctx.command_dot_path.starts_with("gcloud.beta.") {
        gcloud_registry::ReleaseTrack::Beta
    } else if ctx.command_dot_path.starts_with("gcloud.preview.") {
        gcloud_registry::ReleaseTrack::Preview
    } else {
        gcloud_registry::ReleaseTrack::Ga
    };
    let mut effective_collection: &str = spec
        .track_collections
        .get(&active_track)
        .map(|s| s.as_str())
        .unwrap_or(&spec.collection);
    // For multitype YAML commands (`alt_collections`), pick the collection matching:
    // 1. A full resource path passed as positional[0] (e.g. `organizations/123/...`, `folders/456/...`)
    // 2. Explicitly provided CLI parent/scoping flags (scoring candidate collections and rejecting
    //    conflicting parent flags like `--organization` + `--folder`).
    if !spec.alt_collections.is_empty() {
        let all_colls: Vec<&str> = std::iter::once(effective_collection)
            .chain(spec.alt_collections.iter().map(|s| s.as_str()))
            .collect();
        let mut matched: Option<&str> = None;
        if let Some(pos0) = args.positionals.first() {
            for (prefix, seg) in [
                ("organizations/", ".organizations."),
                ("folders/", ".folders."),
                ("projects/", ".projects."),
                ("billingAccounts/", ".billingAccounts."),
            ] {
                if pos0.starts_with(prefix)
                    && let Some(&c) = all_colls.iter().find(|c| c.contains(seg))
                {
                    matched = Some(c);
                    break;
                }
            }
        }
        if matched.is_none() {
            let parent_flags: Vec<(&str, &str)> = [
                ("organization", ".organizations."),
                ("folder", ".folders."),
                ("project", ".projects."),
                ("billing-account", ".billingAccounts."),
            ]
            .into_iter()
            .filter(|(_, seg)| all_colls.iter().any(|c| c.contains(seg)))
            .collect();
            let explicit_parents: Vec<(&str, &str)> = parent_flags
                .iter()
                .copied()
                .filter(|(flag, _)| {
                    args.flag(flag).is_some() || (*flag == "project" && ctx.flags.project.is_some())
                })
                .collect();
            if explicit_parents.len() > 1 {
                let names: Vec<String> = explicit_parents
                    .iter()
                    .map(|(f, _)| format!("--{f}"))
                    .collect();
                return Err(GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: names[0].clone(),
                    message: format!("At most one of {} can be specified.", names.join(" | ")),
                });
            }
            if let Some((_, seg)) = explicit_parents.first() {
                matched = all_colls.iter().copied().find(|c| c.contains(seg));
            } else {
                // Dynamically score all candidate collections by how many of their dotted segments
                // match ANY explicitly supplied CLI flag (not just 7 hardcoded flags), giving
                // configured `core/project` a tie-breaker over `.folders.`/`.organizations.` when
                // only shared flags like `--location` are passed.
                let has_default_project = ctx.project().is_some();
                let mut best: Option<(usize, &str)> = None;
                let flag_matches_coll = |flag: &str, coll: &str| -> bool {
                    let camel = kebab_to_camel(flag);
                    let mut cands = vec![
                        format!(".{camel}s."),
                        format!(".{camel}es."),
                        format!(".{camel}."),
                        format!(".{camel}s"),
                        format!(".{camel}"),
                    ];
                    if let Some(stem) = camel.strip_suffix('y') {
                        cands.push(format!(".{stem}ies."));
                        cands.push(format!(".{stem}ies"));
                    }
                    cands.iter().any(|pat| {
                        if pat.ends_with('.') {
                            coll.contains(pat.as_str())
                        } else {
                            coll.ends_with(pat.as_str())
                        }
                    })
                };
                for &c in &all_colls {
                    let mut score = 0usize;
                    for flag in args.flags.keys() {
                        if flag_matches_coll(flag, c) {
                            let weight = match flag.as_str() {
                                "organization" | "folder" | "billing-account" => 10usize,
                                "zone" | "region" | "location" | "project" => 2usize,
                                _ => 6usize,
                            };
                            score += weight;
                        }
                    }
                    if has_default_project && c.contains(".projects.") {
                        score += 1;
                    }
                    if score > 0 && best.is_none_or(|(bs, _)| score > bs) {
                        best = Some((score, c));
                    }
                }
                if let Some((_, c)) = best {
                    matched = Some(c);
                } else if has_default_project {
                    matched = all_colls.iter().copied().find(|c| c.contains(".projects."));
                }
            }
        }
        if let Some(m) = matched {
            effective_collection = m;
        }
    }
    let (api_name, coll_rest) =
        effective_collection
            .split_once('.')
            .ok_or_else(|| GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: format!("Malformed collection '{effective_collection}'"),
            })?;
    let is_non_decl_track =
        !spec.declarative_tracks.is_empty() && !spec.declarative_tracks.contains(&active_track);
    let effective_api_version = spec
        .track_api_versions
        .get(&active_track)
        .map(|s| s.as_str())
        .or(if is_non_decl_track {
            None
        } else {
            spec.api_version.as_deref()
        });

    let mut api = registry
        .get_api(api_name, effective_api_version)
        .ok_or_else(|| GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: format!(
                "API '{}' (version {:?}) not found in compiled registry",
                api_name, effective_api_version
            ),
        })?;
    if is_non_decl_track
        && effective_api_version.is_none()
        && find_method(&api, effective_collection, coll_rest, &spec.method).is_none()
        && let Some(fallback_ver) = spec.api_version.as_deref()
        && let Some(fallback_api) = registry.get_api(api_name, Some(fallback_ver))
        && find_method(&fallback_api, effective_collection, coll_rest, &spec.method).is_some()
    {
        api = fallback_api;
    }

    let method =
        find_method(&api, effective_collection, coll_rest, &spec.method).ok_or_else(|| {
            GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: format!(
                    "Method '{}.{}' not found in API {}/{}",
                    effective_collection, spec.method, api.name, api.version
                ),
            }
        })?;

    // Resolve resource attributes (preferring per-track resource spec when present;
    // never inherit an ALPHA-only YAML resource spec onto a Python-backed BETA/GA track).
    let res_spec: Option<ResourceSpec> = spec
        .track_resource_inlines
        .get(&active_track)
        .cloned()
        .or_else(|| {
            spec.track_resource_refs
                .get(&active_track)
                .and_then(|r| registry.get_resource_spec(r))
        })
        .or_else(|| {
            if is_non_decl_track && (spec.is_list || spec.method == "list") {
                None
            } else {
                spec.resource_inline.clone().or_else(|| {
                    spec.resource_ref
                        .as_ref()
                        .and_then(|r| registry.get_resource_spec(r))
                })
            }
        });

    let mut path_vars: BTreeMap<String, String> = BTreeMap::new();
    let res_has_loc_or_region = res_spec.as_ref().is_some_and(|rs| {
        rs.attributes.iter().any(|a| {
            matches!(a.attribute_name.as_str(), "location" | "region" | "zone")
                || matches!(
                    a.parameter_name.as_str(),
                    "locationsId" | "location" | "regionsId" | "region" | "zonesId" | "zone"
                )
        })
    });
    // Default project fallbacks (match upstream `arg_utils.py:292-295`: `appsId` only for
    // App Engine, `namespacesId` only for Cloud Run — never hijack non-Run APIs like IAM /
    // Service Directory!).
    if let Some(proj) = ctx.project() {
        path_vars.insert("project".into(), proj.clone());
        path_vars.insert("projectId".into(), proj.clone());
        path_vars.insert("projectsId".into(), proj.clone());
        if api_name == "appengine" {
            path_vars.insert("appsId".into(), proj.clone());
        }
        if api_name == "run" {
            path_vars.insert("namespacesId".into(), proj);
        }
    }
    if let Some(zone) = args.flag("zone").map(|s| s.to_string()).or_else(|| {
        if matches!(api_name, "compute" | "container") && !res_has_loc_or_region {
            ctx.config.get_property("compute", "zone", &ctx.flags)
        } else {
            None
        }
    }) {
        path_vars.insert("zone".into(), zone.clone());
        path_vars.insert("zonesId".into(), zone.clone());
        path_vars
            .entry("location".into())
            .or_insert_with(|| zone.clone());
        path_vars.entry("locationsId".into()).or_insert(zone);
    }
    if let Some(region) = args.flag("region").map(|s| s.to_string()).or_else(|| {
        if matches!(api_name, "compute" | "container") && !res_has_loc_or_region {
            ctx.config.get_property("compute", "region", &ctx.flags)
        } else {
            None
        }
    }) {
        path_vars.insert("region".into(), region.clone());
        path_vars.insert("regionsId".into(), region.clone());
        path_vars.insert("location".into(), region.clone());
        path_vars.insert("locationsId".into(), region);
    }
    if let Some(loc) = args.flag("location") {
        path_vars.insert("location".into(), loc.to_string());
        path_vars.insert("locationsId".into(), loc.to_string());
    }
    if args.bool_flag("global") {
        path_vars.insert("location".into(), "global".to_string());
        path_vars.insert("locationsId".into(), "global".to_string());
    }
    // Map any --<flag> to both <flag> and pluralized <flag>sId / -iesId / -esId for synthesized Python commands
    for (k, vals) in &args.flags {
        if let Some(v) = vals.last() {
            let camel = kebab_to_camel(k);
            path_vars.insert(k.clone(), v.clone());
            path_vars.insert(camel.clone(), v.clone());
            path_vars.insert(format!("{camel}Id"), v.clone());
            path_vars.insert(format!("{camel}sId"), v.clone());
            if let Some(plural_id) = english_plural_id(&camel) {
                path_vars.insert(plural_id, v.clone());
            }
        }
    }
    // Only default location when the command explicitly removes `--location` (e.g. edge-cache)
    // or for Filestore (`-` wildcard), or on Python-backed list tracks of mixed multi-doc YAML.
    if spec.removed_flags.iter().any(|f| f == "location") {
        path_vars
            .entry("locationsId".into())
            .or_insert_with(|| "global".to_string());
        path_vars
            .entry("location".into())
            .or_insert_with(|| "global".to_string());
    } else if (!res_has_loc_or_region && api_name == "file")
        || (is_non_decl_track && (spec.is_list || spec.method == "list"))
    {
        path_vars
            .entry("locationsId".into())
            .or_insert_with(|| "-".to_string());
        path_vars
            .entry("location".into())
            .or_insert_with(|| "-".to_string());
    }

    // Upstream `compute.hosts.list` (`CreateAssociationHook`): `association` is empty when
    // `--reservation` is omitted, or `reservations/<res>` when provided.
    if spec.collection == "compute.hosts" {
        let assoc = args
            .flag("reservation")
            .map(|r| {
                if r.starts_with("reservations/") {
                    r.to_string()
                } else {
                    format!("reservations/{r}")
                }
            })
            .unwrap_or_default();
        path_vars.entry("association".into()).or_insert(assoc);
    }

    // Upstream `osconfig` inventories: `--instance` defaults to `-` (all instances) and
    // `--location` must be a Compute zone (e.g. `us-central1-a`), not a region (`us-central1`).
    if api_name == "osconfig"
        && (method.relative_path.contains("/inventories")
            || method
                .flat_path
                .as_deref()
                .is_some_and(|p| p.contains("/inventories")))
    {
        if let Some(loc) = path_vars
            .get("locationsId")
            .or_else(|| path_vars.get("location"))
        {
            let parts: Vec<&str> = loc.split('-').collect();
            let is_zone = parts.len() >= 3
                && parts
                    .last()
                    .is_some_and(|z| z.len() == 1 && z.chars().all(|c| c.is_ascii_lowercase()));
            if !is_zone {
                return Err(GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: format!(
                        "Invalid value `{loc}` for flag --location. For valid values, see https://cloud.google.com/compute/docs/regions-zones"
                    ),
                });
            }
        }
        path_vars
            .entry("instancesId".into())
            .or_insert_with(|| "-".to_string());
        path_vars
            .entry("instance".into())
            .or_insert_with(|| "-".to_string());
    }

    let _rep_guard = RepeatedMsgPathsGuard::enter(&spec.repeated_message_paths);
    if let Some(rs) = &res_spec {
        for (idx, attr) in rs.attributes.iter().enumerate() {
            let flag_name = attr.attribute_name.replace('_', "-");
            let is_leaf = rs
                .leaf_attribute
                .as_deref()
                .map(|l| l == attr.attribute_name)
                .unwrap_or(idx + 1 == rs.attributes.len());
            let coll_is_locations = rs
                .collection
                .rsplit('.')
                .next()
                .is_some_and(|leaf| leaf.eq_ignore_ascii_case("locations"));
            let can_bind_pos = is_leaf
                && spec.resource_is_positional
                && !args.positionals.is_empty()
                && (attr.parameter_name != "locationsId" || coll_is_locations);
            let explicit_val = if let Some(v) = args.flag(&flag_name) {
                Some(v.to_string())
            } else if can_bind_pos {
                Some(args.positionals[0].clone())
            } else if let Some(prop) = &attr.property {
                let (psec, pname) = gcloud_core::PropertyRegistry::parse_property_name(prop);
                ctx.config.get_property(psec, pname, &ctx.flags)
            } else {
                None
            }
            .or_else(|| {
                for fp in &attr.fallthrough_properties {
                    let (psec, pname) = gcloud_core::PropertyRegistry::parse_property_name(fp);
                    if let Some(v) = ctx.config.get_property(psec, pname, &ctx.flags) {
                        return Some(v);
                    }
                }
                None
            });
            let (val, is_default_fallback) = match explicit_val {
                Some(v) => (Some(v), false),
                None => (attr.default_value.clone(), true),
            };
            if let Some(v) = val {
                // R19-S2-10: Parse full self-link URIs or relative resource names on ALL resource
                // flags (both positional and non-positional like `--location=projects/p/locations/l`).
                let norm_v = strip_self_link_prefix(&v).unwrap_or_else(|| v.clone());
                if norm_v.contains('/')
                    && (norm_v.starts_with("projects/")
                        || norm_v.starts_with("organizations/")
                        || norm_v.starts_with("folders/")
                        || norm_v.starts_with("billingAccounts/"))
                {
                    extract_full_resource_segments(&norm_v, &mut path_vars);
                } else if is_default_fallback {
                    // R27-S2-8: Never let a default value (e.g. `locationsId = "global"`) overwrite
                    // an already-populated explicit `--region` / `--zone` / `--location`.
                    path_vars
                        .entry(attr.parameter_name.clone())
                        .or_insert_with(|| v.clone());
                    path_vars.entry(attr.attribute_name.clone()).or_insert(v);
                } else {
                    path_vars.insert(attr.parameter_name.clone(), v.clone());
                    path_vars.insert(attr.attribute_name.clone(), v);
                }
            }
        }
    }

    // Also inspect flags directly matching method path params
    for pp in &method.path_params {
        if let Some(v) = args.flag(&pp.replace('_', "-")) {
            path_vars.insert(pp.clone(), v.to_string());
        }
    }

    // Upstream `securitycenter` (`AppendParentArg`): missing parent returns exit code 1 (CommandError)
    if api_name == "securitycenter"
        && !path_vars.contains_key("organizationsId")
        && !path_vars.contains_key("parent")
        && args.positionals.is_empty()
    {
        let template_check = method.flat_path.as_deref().unwrap_or(&method.relative_path);
        if template_check.contains("{organizationsId}") || template_check.contains("{parent}") {
            return Err(GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: "Could not find Parent argument. Please provide the parent argument."
                    .into(),
            });
        }
    }

    let active_params: Vec<&gcloud_registry::DeclarativeParam> = spec
        .params
        .iter()
        .filter(|p| p.release_tracks.is_empty() || p.release_tracks.contains(&active_track))
        .collect();
    let positional_params: Vec<&gcloud_registry::DeclarativeParam> = active_params
        .iter()
        .copied()
        .filter(|p| p.is_positional)
        .collect();

    // Validate exact positional argument arity BEFORE auth / network I/O
    let has_only_policy_file_pos = !positional_params.is_empty()
        && positional_params
            .iter()
            .all(|p| p.api_field == "__policy_file__");
    if !args.positionals.is_empty() {
        let template_check = method.flat_path.as_deref().unwrap_or(&method.relative_path);
        let res_pos_slot = if res_spec.is_some() {
            spec.resource_is_positional
        } else if !positional_params.is_empty() && !has_only_policy_file_pos {
            false
        } else {
            spec.resource_is_positional
                || matches!(
                    spec.method.as_str(),
                    "create" | "insert" | "get" | "delete" | "patch" | "update"
                )
                || (!template_check.is_empty()
                    && (template_check.contains("{name}")
                        || template_check.contains("{+name}")
                        || template_check.contains("{resource}")
                        || template_check.contains("{+resource}")))
        };
        let unbounded_pos = positional_params.last().is_some_and(|p| p.repeated);
        if !unbounded_pos {
            let max_pos = usize::from(res_pos_slot) + positional_params.len();
            if args.positionals.len() > max_pos {
                return Err(GcloudError::UnrecognizedArguments {
                    command: ctx.command_dot_path.clone(),
                    args: args.positionals[max_pos..].join(" "),
                });
            }
        }
    }
    // R16-S2-2: Validate missing required positional primary resource BEFORE auth/network I/O
    // (must run outside `if !args.positionals.is_empty()` so empty positionals are actually checked!).
    if let Some(rs) = &res_spec
        && spec.resource_is_positional
        && args.positionals.is_empty()
        && !spec.is_list
    {
        let leaf_attr = rs
            .leaf_attribute
            .as_deref()
            .and_then(|la| rs.attributes.iter().find(|a| a.attribute_name == la))
            .or_else(|| rs.attributes.last());
        if let Some(leaf) = leaf_attr
            && leaf.attribute_name != "project"
            && leaf.attribute_name != "projects"
            && !path_vars.contains_key(&leaf.parameter_name)
            && !path_vars.contains_key(&leaf.attribute_name)
            && !args.has_flag(&leaf.attribute_name)
            && !args.has_flag(&leaf.attribute_name.replace('_', "-"))
        {
            let label = leaf.attribute_name.to_ascii_uppercase().replace('-', "_");
            return Err(GcloudError::InvalidArgument {
                command: ctx.command_dot_path.clone(),
                flag: label,
                message: "Must be specified.".into(),
            });
        }
    }

    // Bind positional `arguments.params` (e.g. `filestore backups describe <BACKUP>`, `dataplex entries search <QUERY>`)
    // sequentially from `args.positionals` (offset by 1 if a separate positional `res_spec` consumes index 0).
    let mut pos_param_values: std::collections::HashMap<String, Vec<String>> =
        std::collections::HashMap::new();
    {
        let mut next_pos = if (res_spec.is_some() && spec.resource_is_positional)
            || (res_spec.is_none() && has_only_policy_file_pos && spec.resource_is_positional)
        {
            1usize
        } else {
            0usize
        };
        for (idx, p) in positional_params.iter().enumerate() {
            if next_pos >= args.positionals.len() {
                break;
            }
            if p.repeated && idx + 1 == positional_params.len() {
                pos_param_values.insert(p.arg_name.clone(), args.positionals[next_pos..].to_vec());
                next_pos = args.positionals.len();
            } else {
                let val = args.positionals[next_pos].clone();
                path_vars
                    .entry(p.arg_name.clone())
                    .or_insert_with(|| val.clone());
                path_vars
                    .entry(format!("{}sId", p.arg_name))
                    .or_insert_with(|| val.clone());
                if let Some(plural_id) = english_plural_id(&kebab_to_camel(&p.arg_name)) {
                    path_vars.entry(plural_id).or_insert_with(|| val.clone());
                }
                if !p.api_field.is_empty() {
                    path_vars
                        .entry(p.api_field.clone())
                        .or_insert_with(|| val.clone());
                }
                pos_param_values.insert(p.arg_name.clone(), vec![val]);
                next_pos += 1;
            }
        }
    }

    let resolve_param_vals = |param: &gcloud_registry::DeclarativeParam| -> Vec<String> {
        if !param.is_positional {
            let flag_vals = args.flag_values(&param.arg_name);
            if !flag_vals.is_empty() {
                return flag_vals.into_iter().map(|s| s.to_string()).collect();
            }
        }
        if let Some(pvals) = pos_param_values.get(&param.arg_name) {
            return pvals.clone();
        }
        // Mirror GlobalFlags intercepted by `parse_argv` into declarative params with matching names
        // (explicit CLI `--project` only, never falling back to `core/project` for command-level
        // required `--project` args like `dataplex entries search`).
        match param.arg_name.as_str() {
            "project" => ctx.flags.project.iter().cloned().collect(),
            "filter" => ctx.flags.filter.iter().cloned().collect(),
            "limit" => ctx.flags.limit.map(|n| n.to_string()).into_iter().collect(),
            "page-size" => ctx
                .flags
                .page_size
                .map(|n| n.to_string())
                .into_iter()
                .collect(),
            _ => Vec::new(),
        }
    };

    // Enforce compiled YAML argument-group constraints (`required` / `mutex`) BEFORE auth/network I/O
    for grp in &spec.groups {
        if !grp.release_tracks.is_empty() && !grp.release_tracks.contains(&active_track) {
            continue;
        }
        let flag_present = |f: &str| -> bool {
            args.has_flag(f)
                || args.has_flag(&format!("no-{f}"))
                || pos_param_values.contains_key(f)
                || (f == "project" && ctx.flags.project.is_some())
                || (f == "filter" && ctx.flags.filter.is_some())
        };
        let active_branches: Vec<&Vec<String>> = grp
            .branches
            .iter()
            .filter(|b| b.iter().any(|f| flag_present(f)))
            .collect();
        if grp.mutex && active_branches.len() > 1 {
            let flags_desc: Vec<String> = active_branches
                .iter()
                .filter_map(|b| b.iter().find(|f| flag_present(f)))
                .map(|f| format!("--{f}"))
                .collect();
            return Err(GcloudError::InvalidArgument {
                command: ctx.command_dot_path.clone(),
                flag: flags_desc.first().cloned().unwrap_or_default(),
                message: format!(
                    "At most one of {} can be specified.",
                    flags_desc.join(" | ")
                ),
            });
        }
        if !grp.required_when_active.is_empty() && !active_branches.is_empty() {
            let trigger = active_branches
                .first()
                .and_then(|b| b.iter().find(|f| flag_present(f)))
                .map(|f| format!("--{f}"))
                .unwrap_or_default();
            for req_flag in &grp.required_when_active {
                if !flag_present(req_flag) {
                    return Err(GcloudError::InvalidArgument {
                        command: ctx.command_dot_path.clone(),
                        flag: trigger,
                        message: format!("--{req_flag} must be specified."),
                    });
                }
            }
        }
        if grp.required && active_branches.is_empty() {
            let mut all_flags: Vec<String> = grp
                .branches
                .iter()
                .flat_map(|b| b.iter().map(|f| format!("--{f}")))
                .collect();
            if grp.mutex {
                return Err(GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: all_flags.join(" | "),
                    message: "Exactly one of these must be specified.".into(),
                });
            }
            all_flags.sort();
            all_flags.dedup();
            return Err(GcloudError::InvalidArgument {
                command: ctx.command_dot_path.clone(),
                flag: format!("({})", all_flags.join(" ")),
                message: "Must be specified.".into(),
            });
        }
    }

    let eff_verbosity = ctx
        .config
        .get_property("core", "verbosity", &ctx.flags)
        .unwrap_or_else(|| "warning".to_string())
        .to_ascii_lowercase();
    let emit_warnings = !matches!(eff_verbosity.as_str(), "error" | "critical" | "none");

    for param in &active_params {
        let neg_arg = format!("no-{}", param.arg_name);
        let pos_vals = resolve_param_vals(param);
        let has_neg = args.has_flag(&neg_arg);
        // R29-S2-11: Enforce flag-level `action: { deprecated: { removed, warn, error } }`.
        if !pos_vals.is_empty() || has_neg {
            let flag_display = format!("--{}", param.arg_name);
            if param.deprecate_removed {
                let raw_err = param
                    .deprecate_error
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Flag {flag_name} has been removed.");
                let msg = raw_err.replace("{flag_name}", &flag_display);
                return Err(GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: msg,
                });
            }
            if let Some(ref raw_warn) = param.deprecate_warn
                && !raw_warn.is_empty()
                && emit_warnings
            {
                let msg = raw_warn.replace("{flag_name}", &flag_display);
                eprintln!("WARNING: {msg}");
            }
        }
        if param.required && pos_vals.is_empty() && !has_neg && param.default_value.is_none() {
            let label = if param.is_positional {
                param.arg_name.to_ascii_uppercase().replace('-', "_")
            } else {
                format!("--{}", param.arg_name)
            };
            return Err(GcloudError::InvalidArgument {
                command: ctx.command_dot_path.clone(),
                flag: label,
                message: "Must be specified.".into(),
            });
        }
        if !param.choices.is_empty() && !pos_vals.is_empty() {
            let vals_to_check: Vec<String> = if param.repeated {
                pos_vals
                    .iter()
                    .flat_map(|v| split_gcloud_list_value(v))
                    .filter(|s| !s.is_empty())
                    .collect()
            } else {
                pos_vals.clone()
            };
            for raw in vals_to_check {
                let norm_raw = raw.to_ascii_lowercase().replace('_', "-");
                let valid = param.choices.contains_key(&raw)
                    || param.choices.keys().any(|k| {
                        k.eq_ignore_ascii_case(&raw)
                            || k.to_ascii_lowercase().replace('_', "-") == norm_raw
                    });
                if !valid {
                    let allowed: Vec<&str> = param.choices.keys().map(|s| s.as_str()).collect();
                    return Err(GcloudError::InvalidArgument {
                        command: ctx.command_dot_path.clone(),
                        flag: format!("--{}", param.arg_name),
                        message: format!(
                            "Invalid choice: '{norm_raw}'. Valid choices are [{}].",
                            allowed.join(", ")
                        ),
                    });
                }
            }
        }
        // Validate structured `arg_dict.spec` keys, required keys, and field types BEFORE auth
        if let Some(spec_fields) = spec.arg_dict_specs.get(&param.arg_name)
            && !pos_vals.is_empty()
        {
            let valid_keys: Vec<&str> = spec_fields.iter().map(|f| f.arg_name.as_str()).collect();
            for raw in &pos_vals {
                validate_dict_arg_value(&ctx.command_dot_path, &param.arg_name, raw)?;
                let mut seen_keys: std::collections::HashSet<String> =
                    std::collections::HashSet::new();
                for entry in split_gcloud_list_value(raw) {
                    if let Some((k, v)) = entry.split_once('=') {
                        let key_t = k.trim();
                        let val_t = v.trim();
                        let Some(sf) = spec_fields.iter().find(|f| f.arg_name == key_t) else {
                            return Err(GcloudError::InvalidArgument {
                                command: ctx.command_dot_path.clone(),
                                flag: format!("--{}", param.arg_name),
                                message: format!(
                                    "valid keys are [{}]; received: {key_t}",
                                    valid_keys.join(", ")
                                ),
                            });
                        };
                        seen_keys.insert(sf.arg_name.clone());
                        if sf.param_type.contains("PemCertificatesFilesList") {
                            let delim = if sf.param_type.contains("Semicolon") {
                                ';'
                            } else {
                                ','
                            };
                            let _ = expand_pem_cert_files_list(
                                &ctx.command_dot_path,
                                &format!("--{}", param.arg_name),
                                &[val_t],
                                delim,
                            )?;
                            continue;
                        }
                        let elems_to_check: Vec<&str> = if sf.repeated {
                            let d = sf.list_delim.unwrap_or(',');
                            val_t.split(d).map(|x| x.trim()).collect()
                        } else {
                            vec![val_t]
                        };
                        for item_val in elems_to_check {
                            if !sf.choices.is_empty() {
                                let low = item_val.to_ascii_lowercase();
                                let up = item_val.to_ascii_uppercase().replace('-', "_");
                                let valid_enum = sf.choices.contains_key(item_val)
                                    || sf.choices.contains_key(&low)
                                    || sf.choices.values().any(|ev| ev == item_val || ev == &up);
                                if !valid_enum {
                                    let allowed: Vec<&str> =
                                        sf.choices.keys().map(|k| k.as_str()).collect();
                                    return Err(GcloudError::InvalidArgument {
                                        command: ctx.command_dot_path.clone(),
                                        flag: format!("--{}", param.arg_name),
                                        message: format!(
                                            "Invalid value for key [{}]: [{item_val}] must be one of [{}].",
                                            sf.arg_name,
                                            allowed.join(", ")
                                        ),
                                    });
                                }
                            }
                            let type_ok = match sf.param_type.as_str() {
                                "int" | "long" | "int32" | "int64" => {
                                    gcloud_core::parse_py_int_str(item_val).is_some()
                                }
                                "uint32" | "uint64" => gcloud_core::parse_py_int_str(item_val)
                                    .is_some_and(|s| !s.starts_with('-')),
                                "float" | "double" => {
                                    item_val.parse::<f64>().is_ok_and(|f| f.is_finite())
                                }
                                "bool" => matches!(
                                    item_val.to_ascii_lowercase().as_str(),
                                    "true" | "false" | "yes" | "no"
                                ),
                                _ => true,
                            };
                            if !type_ok {
                                return Err(GcloudError::InvalidArgument {
                                    command: ctx.command_dot_path.clone(),
                                    flag: format!("--{}", param.arg_name),
                                    message: format!(
                                        "Invalid value for key [{}]: invalid {} value: '{item_val}'",
                                        sf.arg_name, sf.param_type
                                    ),
                                });
                            }
                        }
                    }
                }
                if !param.api_field.starts_with("__remove_list__") {
                    for sf in spec_fields {
                        if sf.required && !seen_keys.contains(&sf.arg_name) {
                            return Err(GcloudError::InvalidArgument {
                                command: ctx.command_dot_path.clone(),
                                flag: format!("--{}", param.arg_name),
                                message: format!(
                                    "Key [{}] required in dict arg but not provided",
                                    sf.arg_name
                                ),
                            });
                        }
                    }
                }
            }
        }
        // Validate dict / `arg_object_map` / `__update_map__` syntax (and GCP label key/value
        // constraints on map-typed `labels`/`update-labels`) BEFORE auth / network I/O.
        // R29-S2-9: Never force dict validation on non-dict string/list `--labels` flags
        // (e.g. `gcloud identity groups search --labels=...`).
        let is_arg_object_map = param.param_type == "arg_object_map";
        let is_dict_allow_key_only = param.param_type == "dict_allow_key_only";
        let is_explicit_dict = is_arg_object_map
            || is_dict_allow_key_only
            || param.param_type == "dict"
            || param.api_field.starts_with("__update_map__")
            || param.api_field.ends_with(".additionalProperties");
        let is_label_map_flag =
            is_explicit_dict && matches!(param.arg_name.as_str(), "labels" | "update-labels");
        if is_explicit_dict && !pos_vals.is_empty() {
            for raw in &pos_vals {
                if param.arg_name == "condition" && raw == "None" {
                    continue;
                }
                let parsed_entries = if is_arg_object_map {
                    parse_arg_object_map_entries(&ctx.command_dot_path, &param.arg_name, raw)?
                } else {
                    validate_dict_arg_value_opts(
                        &ctx.command_dot_path,
                        &param.arg_name,
                        raw,
                        is_dict_allow_key_only,
                    )?;
                    parse_dict_entries_raw(raw)
                };
                if is_label_map_flag {
                    for (k, v) in &parsed_entries {
                        validate_gcp_label_kv(&ctx.command_dot_path, &param.arg_name, k, v)?;
                    }
                }
            }
        }
        // Validate numeric (`int`/`long`/`uint`/`float`/`double`) params BEFORE auth / network I/O
        if !pos_vals.is_empty()
            && matches!(
                param.param_type.as_str(),
                "int" | "long" | "int32" | "int64" | "uint32" | "uint64" | "float" | "double"
            )
        {
            let flag_label = if param.is_positional {
                param.arg_name.to_ascii_uppercase().replace('-', "_")
            } else {
                format!("--{}", param.arg_name)
            };
            let vals_to_check: Vec<String> = if param.repeated {
                pos_vals
                    .iter()
                    .flat_map(|v| split_gcloud_list_value(v))
                    .filter(|s| !s.is_empty())
                    .collect()
            } else {
                pos_vals
            };
            for raw in vals_to_check {
                let ok = match param.param_type.as_str() {
                    "int" | "long" | "int32" | "int64" => {
                        gcloud_core::parse_py_int_str(&raw).is_some()
                    }
                    "uint32" | "uint64" => {
                        gcloud_core::parse_py_int_str(&raw).is_some_and(|s| !s.starts_with('-'))
                    }
                    "float" | "double" => raw.parse::<f64>().is_ok_and(|f| f.is_finite()),
                    _ => true,
                };
                if !ok {
                    return Err(GcloudError::InvalidArgument {
                        command: ctx.command_dot_path.clone(),
                        flag: flag_label,
                        message: format!("invalid {} value: '{raw}'", param.param_type),
                    });
                }
            }
        }
    }

    // Pre-auth validation & parsing for structured/file/duration declarative param types:
    // - `arg_json` (`R15-S2-14`)
    // - `arg_object` (`R15-S2-14`)
    // - `FileContents` / `YAMLFileContents` (`R15-S2-15`)
    // - `Duration` / `ParseDuration` (`R15-S2-16`)
    let mut precomputed_param_values: std::collections::HashMap<String, Value> =
        std::collections::HashMap::new();
    for param in &active_params {
        let pos_vals = resolve_param_vals(param);
        if pos_vals.is_empty() {
            continue;
        }
        let flag_label = if param.is_positional {
            param.arg_name.to_ascii_uppercase().replace('-', "_")
        } else {
            format!("--{}", param.arg_name)
        };
        let all_vals: Vec<&str> = pos_vals.iter().map(|s| s.as_str()).collect();
        // R26-S2-10 + R27-S2-5: Enforce `arg_parsers:RegexpValidator:pattern=...,description=...`
        // pre-auth (handling multiline YAML specs, already-anchored patterns, and repeated params).
        if let Some(rv_rest) = param
            .param_type
            .split_once("RegexpValidator:")
            .map(|(_, r)| r)
            && let Some((pat, desc)) = parse_regexp_validator_spec(rv_rest)
        {
            let inner_pat = pat
                .strip_prefix('^')
                .unwrap_or(&pat)
                .strip_suffix('$')
                .unwrap_or_else(|| pat.strip_prefix('^').unwrap_or(&pat));
            let anchored = format!("^(?:{inner_pat})$");
            if let Ok(re) = regex::Regex::new(&anchored) {
                let to_check: Vec<String> = if param.repeated {
                    all_vals
                        .iter()
                        .flat_map(|v| split_gcloud_list_value(v))
                        .collect()
                } else {
                    all_vals.iter().map(|s| s.to_string()).collect()
                };
                for raw in &to_check {
                    if !re.is_match(raw) {
                        return Err(GcloudError::InvalidArgument {
                            command: ctx.command_dot_path.clone(),
                            flag: flag_label.clone(),
                            message: format!("Bad value [{raw}]: {desc}"),
                        });
                    }
                }
            }
        }
        if param.param_type.contains("PemCertificatesFilesList") {
            let delim = if param.param_type.contains("Semicolon") {
                ';'
            } else {
                ','
            };
            let certs =
                expand_pem_cert_files_list(&ctx.command_dot_path, &flag_label, &all_vals, delim)?;
            precomputed_param_values.insert(param.arg_name.clone(), Value::Array(certs));
        } else if is_file_contents_param(&param.param_type) {
            let is_binary = param.param_type.contains("binary=True")
                || param.param_type.contains("binary=true");
            let is_yaml = param.param_type.contains("YAML") || param.param_type.contains("yaml");
            let mut vals = Vec::new();
            for raw_path in &all_vals {
                let bytes =
                    read_file_or_stdin(raw_path).map_err(|e| GcloudError::InvalidArgument {
                        command: ctx.command_dot_path.clone(),
                        flag: flag_label.clone(),
                        message: format!("Unable to read file [{raw_path}]: {e}"),
                    })?;
                let v = if is_binary {
                    use base64::Engine;
                    Value::String(base64::engine::general_purpose::STANDARD.encode(&bytes))
                } else if is_yaml {
                    let s = String::from_utf8_lossy(&bytes);
                    serde_json::from_str::<Value>(&s)
                        .or_else(|_| serde_yaml_ng::from_str::<Value>(&s))
                        .map_err(|e| GcloudError::InvalidArgument {
                            command: ctx.command_dot_path.clone(),
                            flag: flag_label.clone(),
                            message: format!("Failed to parse YAML/JSON file [{raw_path}]: {e}"),
                        })?
                } else {
                    Value::String(String::from_utf8_lossy(&bytes).into_owned())
                };
                if !param.append && !param.repeated {
                    vals.clear();
                }
                vals.push(v);
            }
            let out_v = if param.repeated {
                Value::Array(vals)
            } else {
                vals.into_iter().last().unwrap_or(Value::Null)
            };
            precomputed_param_values.insert(param.arg_name.clone(), out_v);
        } else if is_arg_json_param(&param.param_type) {
            let mut vals = Vec::new();
            for raw in &all_vals {
                let parsed: Value =
                    serde_json::from_str(raw).map_err(|e| GcloudError::InvalidArgument {
                        command: ctx.command_dot_path.clone(),
                        flag: flag_label.clone(),
                        message: format!("Invalid JSON value: {e}"),
                    })?;
                if !matches!(parsed, Value::Object(_) | Value::Array(_)) {
                    return Err(GcloudError::InvalidArgument {
                        command: ctx.command_dot_path.clone(),
                        flag: flag_label,
                        message: format!("Invalid JSON object/array value: '{raw}'"),
                    });
                }
                if !param.append && !param.repeated {
                    vals.clear();
                }
                vals.push(parsed);
            }
            let out_v = if param.repeated {
                Value::Array(vals)
            } else {
                vals.into_iter().last().unwrap_or(Value::Null)
            };
            precomputed_param_values.insert(param.arg_name.clone(), out_v);
        } else if is_arg_object_param(&param.param_type) {
            let obj_schema = spec.arg_object_schemas.get(&param.arg_name);
            let is_map_obj = obj_schema.is_some_and(|s| s.len() == 1 && s[0].is_map_values);
            let mut vals = Vec::new();
            for raw in &all_vals {
                let parsed =
                    parse_gcloud_arg_object(raw, param.repeated && !is_map_obj).map_err(|msg| {
                        GcloudError::InvalidArgument {
                            command: ctx.command_dot_path.clone(),
                            flag: flag_label.clone(),
                            message: msg,
                        }
                    })?;
                if (!param.append && !param.repeated) || (is_map_obj && !param.append) {
                    vals.clear();
                }
                if is_map_obj {
                    let schema = obj_schema.unwrap();
                    let coerced = coerce_arg_object_with_schema(parsed, schema).map_err(|msg| {
                        GcloudError::InvalidArgument {
                            command: ctx.command_dot_path.clone(),
                            flag: flag_label.clone(),
                            message: msg,
                        }
                    })?;
                    vals.push(coerced);
                } else if param.repeated {
                    match parsed {
                        Value::Array(arr) => {
                            for item in arr {
                                let coerced = if let Some(schema) = obj_schema {
                                    coerce_arg_object_with_schema(item, schema).map_err(|msg| {
                                        GcloudError::InvalidArgument {
                                            command: ctx.command_dot_path.clone(),
                                            flag: flag_label.clone(),
                                            message: msg,
                                        }
                                    })?
                                } else {
                                    item
                                };
                                vals.push(coerced);
                            }
                        }
                        other => {
                            let coerced = if let Some(schema) = obj_schema {
                                coerce_arg_object_with_schema(other, schema).map_err(|msg| {
                                    GcloudError::InvalidArgument {
                                        command: ctx.command_dot_path.clone(),
                                        flag: flag_label.clone(),
                                        message: msg,
                                    }
                                })?
                            } else {
                                other
                            };
                            vals.push(coerced);
                        }
                    }
                } else {
                    let coerced = if let Some(schema) = obj_schema {
                        coerce_arg_object_with_schema(parsed, schema).map_err(|msg| {
                            GcloudError::InvalidArgument {
                                command: ctx.command_dot_path.clone(),
                                flag: flag_label.clone(),
                                message: msg,
                            }
                        })?
                    } else {
                        parsed
                    };
                    vals.push(coerced);
                }
            }
            let out_v = if is_map_obj {
                let mut merged = Map::new();
                for v in vals {
                    if let Value::Object(m) = v {
                        for (k, mv) in m {
                            merged.insert(k, mv);
                        }
                    }
                }
                Value::Object(merged)
            } else if param.repeated {
                Value::Array(vals)
            } else {
                vals.into_iter().last().unwrap_or(Value::Null)
            };
            precomputed_param_values.insert(param.arg_name.clone(), out_v);
        } else if is_duration_param(&param.param_type) {
            let is_arg_parser_dur = param
                .param_type
                .to_ascii_lowercase()
                .contains("arg_parsers");
            let mut vals = Vec::new();
            for raw in &all_vals {
                let secs = gcloud_core::parse_duration_seconds(raw, "s").map_err(|msg| {
                    if is_arg_parser_dur {
                        GcloudError::InvalidArgument {
                            command: ctx.command_dot_path.clone(),
                            flag: format!("--{}", param.arg_name),
                            message: format!("Failed to parse duration: {msg}"),
                        }
                    } else {
                        GcloudError::CommandError {
                            command: ctx.command_dot_path.clone(),
                            message: msg,
                        }
                    }
                })?;
                if !param.append && !param.repeated {
                    vals.clear();
                }
                vals.push(Value::String(format_protobuf_duration(secs)));
            }
            let out_v = if param.repeated {
                Value::Array(vals)
            } else {
                vals.into_iter().last().unwrap_or(Value::Null)
            };
            precomputed_param_values.insert(param.arg_name.clone(), out_v);
        } else if is_datetime_param(&param.param_type) {
            let is_arg_parser_dt = param
                .param_type
                .to_ascii_lowercase()
                .contains("arg_parsers");
            let mut vals = Vec::new();
            for raw in &all_vals {
                let rfc = parse_declarative_datetime(raw).map_err(|msg| {
                    if is_arg_parser_dt {
                        GcloudError::InvalidArgument {
                            command: ctx.command_dot_path.clone(),
                            flag: format!("--{}", param.arg_name),
                            message: format!("Failed to parse date/time: {msg}"),
                        }
                    } else {
                        GcloudError::CommandError {
                            command: ctx.command_dot_path.clone(),
                            message: msg,
                        }
                    }
                })?;
                if !param.append && !param.repeated {
                    vals.clear();
                }
                vals.push(Value::String(rfc));
            }
            let out_v = if param.repeated {
                Value::Array(vals)
            } else {
                vals.into_iter().last().unwrap_or(Value::Null)
            };
            precomputed_param_values.insert(param.arg_name.clone(), out_v);
        } else if is_binary_size_param(&param.param_type) {
            let convert_gb = param
                .processor
                .as_deref()
                .is_some_and(|p| p.contains("convert_to_gb"));
            let mut vals = Vec::new();
            for raw in &all_vals {
                let bytes =
                    parse_binary_size_bytes(raw).map_err(|msg| GcloudError::InvalidArgument {
                        command: ctx.command_dot_path.clone(),
                        flag: flag_label.clone(),
                        message: msg,
                    })?;
                let num = if convert_gb {
                    bytes / (1024 * 1024 * 1024)
                } else {
                    bytes
                };
                if !param.append && !param.repeated {
                    vals.clear();
                }
                vals.push(Value::String(num.to_string()));
            }
            let out_v = if param.repeated {
                Value::Array(vals)
            } else {
                vals.into_iter().last().unwrap_or(Value::Null)
            };
            precomputed_param_values.insert(param.arg_name.clone(), out_v);
        }
    }

    // Also validate well-known dict flags (`--labels`, `--update-labels`, etc.) on synthesized
    // Python commands where they appear in `extra_allowed_flags` rather than `active_params`.
    // Note: `--tags` is list-valued on Compute Engine commands (e.g. `compute instances create`),
    // so it is ONLY validated as a dict when its param schema marks it `dict`.
    for dict_flag in [
        "labels",
        "update-labels",
        "set-env-vars",
        "update-env-vars",
        "set-user-env-vars",
        "update-user-env-vars",
        "update-annotations",
    ] {
        // R29-S2-9: Skip flags explicitly declared in `active_params` (already validated by schema type).
        if active_params.iter().any(|p| p.arg_name == dict_flag) {
            continue;
        }
        let vals = args.flag_values(dict_flag);
        for raw in vals {
            validate_dict_arg_value(&ctx.command_dot_path, dict_flag, &raw)?;
        }
    }

    // R29-S2-11: Emit command-level `deprecate:` error/warning AFTER argument validation,
    // gating warnings on `--verbosity` rather than `--no-user-output-enabled`.
    if spec.deprecate_is_removed {
        let msg = spec
            .deprecate_error
            .clone()
            .unwrap_or_else(|| "This command has been removed.".to_string());
        return Err(GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: msg,
        });
    }
    if let Some(ref warn) = spec.deprecate_warning
        && !warn.is_empty()
        && emit_warnings
    {
        eprintln!("WARNING: {warn}");
    }

    // If the user passed a full resource name (`projects/p/locations/l/...`) as the positional
    // resource argument, extract its path segments into `path_vars` BEFORE regional endpoint
    // selection (so `ai models describe projects/p/locations/us-central1/models/m1` routes to
    // `https://us-central1-aiplatform.googleapis.com/`). Only parse index 0 as a resource when
    // index 0 is actually a positional resource (never for non-resource positionals like search query).
    let first_pos_is_resource_slot = (res_spec.is_some() && spec.resource_is_positional)
        || (res_spec.is_none() && !active_params.iter().any(|p| p.is_positional));
    let expected_first_coll = method.flat_path.as_deref().and_then(|fp| {
        fp.split('/')
            .find(|s| !s.is_empty() && !s.starts_with('{') && !s.starts_with('v'))
    });
    // R16-S2-6: Strip full `https://<host>/<api>/<ver>/...` self-link URI prefixes into relative resource paths
    let normalized_first_pos: Option<String> = args
        .positionals
        .first()
        .map(|p| strip_self_link_prefix(p).unwrap_or_else(|| p.clone()));
    let first_pos_is_full_resource = first_pos_is_resource_slot
        && normalized_first_pos.as_deref().is_some_and(|p| {
            p.starts_with("projects/")
                || p.starts_with("organizations/")
                || p.starts_with("folders/")
                || p.starts_with("billingAccounts/")
                || expected_first_coll
                    .is_some_and(|c| p.starts_with(&format!("{c}/")) && p.matches('/').count() >= 2)
        });
    if first_pos_is_full_resource && let Some(ref full_name) = normalized_first_pos {
        extract_full_resource_segments(full_name, &mut path_vars);
    }

    // R19-S2-14: Enforce `regional/endpoint_mode` & `--endpoint-mode` against
    // `spec.regional_endpoint_compatibility` BEFORE auth/network I/O.
    let cli_ep_mode = args.flag("endpoint-mode").map(|s| s.to_string());
    let prop_ep_mode = ctx
        .config
        .get_property("regional", "endpoint_mode", &ctx.flags)
        .filter(|s| !s.is_empty());
    let eff_ep_mode = cli_ep_mode.as_deref().or(prop_ep_mode.as_deref());
    let rep_compat = spec.regional_endpoint_compatibility.as_deref();
    if let Some(mode) = eff_ep_mode {
        if mode == "regional" && !matches!(rep_compat, Some("SUPPORTED" | "REQUIRED")) {
            let src_desc = if cli_ep_mode.is_some() {
                "The --endpoint-mode flag"
            } else {
                "The regional/endpoint_mode property"
            };
            return Err(GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: format!(
                    "{src_desc} is currently set to [regional], but this command does not support regional endpoints."
                ),
            });
        }
        if mode == "global" && rep_compat == Some("REQUIRED") {
            return Err(GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: "This command requires regional endpoints and does not support [global] endpoint mode.".into(),
            });
        }
    }

    // Validate regional labels BEFORE auth / network I/O
    let mut default_base = if api_name == "aiplatform" {
        if let Some(loc) = path_vars
            .get("locationsId")
            .or_else(|| path_vars.get("location"))
            .or_else(|| path_vars.get("region"))
            .filter(|l| !l.is_empty() && *l != "global")
        {
            validate_region_label(&ctx.command_dot_path, "--region", loc)?;
            format!("https://{loc}-aiplatform.googleapis.com/")
        } else {
            api.base_url.clone()
        }
    } else if api_name == "pubsublite" {
        if let Some(loc) = path_vars
            .get("locationsId")
            .or_else(|| path_vars.get("location"))
            .or_else(|| path_vars.get("region"))
            .filter(|l| !l.is_empty() && *l != "global")
        {
            validate_region_label(&ctx.command_dot_path, "--location", loc)?;
            // Strip zone suffix if a zone like `us-central1-a` was provided
            let parts: Vec<&str> = loc.split('-').collect();
            let region = if parts.len() >= 3
                && parts
                    .last()
                    .is_some_and(|z| z.len() == 1 && z.chars().all(|c| c.is_ascii_lowercase()))
            {
                parts[..parts.len() - 1].join("-")
            } else {
                loc.clone()
            };
            format!("https://{region}-pubsublite.googleapis.com/")
        } else {
            api.base_url.clone()
        }
    } else {
        api.base_url.clone()
    };
    if ((eff_ep_mode.is_none() && rep_compat == Some("REQUIRED"))
        || (matches!(eff_ep_mode, Some("regional" | "regional-preferred"))
            && matches!(rep_compat, Some("SUPPORTED" | "REQUIRED"))))
        && let Some(loc) = path_vars
            .get("locationsId")
            .or_else(|| path_vars.get("location"))
            .or_else(|| path_vars.get("regionsId"))
            .or_else(|| path_vars.get("region"))
            .filter(|l| !l.is_empty() && *l != "global" && *l != "-")
    {
        validate_region_label(&ctx.command_dot_path, "--location", loc)?;
        if let Some(mapped_rep) = api.regional_endpoints.get(loc) {
            default_base = mapped_rep.clone();
        } else if (eff_ep_mode == Some("regional") || rep_compat == Some("REQUIRED"))
            && let Some(rest) = default_base.strip_prefix("https://")
            && let Some((host, tail)) = rest.split_once('/')
            && let Some(svc) = host.strip_suffix(".googleapis.com")
            && !svc.contains('.')
        {
            default_base = format!("https://{svc}.{loc}.rep.googleapis.com/{tail}");
        }
    }

    // R25-S2-16: Support YAML `processor` hooks on `api_field: name`/`parent` with
    // `disable_resource_check: true` (e.g. `dataplex.processors:ProjectToSearchEntriesName`).
    for param in &active_params {
        if matches!(param.api_field.as_str(), "name" | "parent")
            && let Some(ref proc) = param.processor
            && (proc.ends_with(":ProjectToSearchEntriesName") || proc.contains("Global"))
        {
            path_vars
                .entry("locationsId".to_string())
                .or_insert_with(|| "global".to_string());
        }
    }

    let resolve_path = |pvars: &BTreeMap<String, String>| -> Result<String> {
        if first_pos_is_full_resource
            && let Some(ref full_name) = normalized_first_pos
            && let Some(ph) = ["{+name}", "{+parent}", "{+resource}"]
                .into_iter()
                .find(|ph| method.relative_path.contains(ph))
        {
            let mut target_val =
                if ph == "{+parent}" && matches!(spec.method.as_str(), "create" | "insert") {
                    // Strip child collection + resource id (`projects/p/schemas/s` -> `projects/p`)
                    let segs: Vec<&str> = full_name.split('/').collect();
                    if segs.len() >= 4 {
                        segs[..segs.len() - 2].join("/")
                    } else {
                        full_name.clone()
                    }
                } else {
                    full_name.clone()
                };
            // If `pvars["projectsId"]` was updated after initial parsing (e.g. `pubsublite`
            // translating project ID -> project number), rewrite the `projects/<id>` segment.
            if let Some(resolved_proj) = pvars.get("projectsId").filter(|s| !s.is_empty()) {
                let mut segs: Vec<&str> = target_val.split('/').collect();
                if segs.len() >= 2 && segs[0] == "projects" && segs[1] != resolved_proj.as_str() {
                    segs[1] = resolved_proj.as_str();
                    target_val = segs.join("/");
                }
            }
            // Validate target_val against method.flat_path literal collection segments to prevent
            // cross-resource DELETE/PATCH/GET redirection (e.g. `workflows delete projects/p/locations/l/operations/op`).
            if let Some(fp) = method.flat_path.as_deref().filter(|s| !s.is_empty()) {
                let fp_no_action = fp.split(':').next().unwrap_or(fp);
                let rel_no_action = method
                    .relative_path
                    .split(':')
                    .next()
                    .unwrap_or(&method.relative_path);
                let rel_prefix = rel_no_action.split(ph).next().unwrap_or("");
                let rel_suffix = rel_no_action.split(ph).nth(1).unwrap_or("");
                if let Some(mid) = fp_no_action
                    .strip_prefix(rel_prefix)
                    .and_then(|s| s.strip_suffix(rel_suffix))
                {
                    let expected_segs: Vec<&str> =
                        mid.split('/').filter(|s| !s.is_empty()).collect();
                    let actual_segs: Vec<&str> = target_val.split('/').collect();
                    let shape_ok = actual_segs.len() == expected_segs.len()
                        && expected_segs
                            .iter()
                            .zip(actual_segs.iter())
                            .all(|(exp, act)| {
                                if exp.starts_with('{') && exp.ends_with('}') {
                                    !act.is_empty()
                                } else {
                                    exp == act
                                }
                            });
                    if !expected_segs.is_empty() && !shape_ok {
                        return Err(GcloudError::InvalidArgument {
                            command: ctx.command_dot_path.clone(),
                            flag: "RESOURCE".into(),
                            message: format!(
                                "Resource path [{full_name}] does not match expected collection template [{mid}]."
                            ),
                        });
                    }
                }
            }
            let encoded = encode_reserved_path(&target_val)?;
            let partially_resolved = method.relative_path.replace(ph, &encoded);
            if partially_resolved.contains('{') {
                substitute_path_template(ctx, &partially_resolved, pvars, args, res_spec.as_ref())
            } else {
                Ok(partially_resolved)
            }
        } else {
            let template = method
                .flat_path
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(&method.relative_path);
            substitute_path_template(ctx, template, pvars, args, res_spec.as_ref())
        }
    };

    // Validate IAM binding flags & mutexes BEFORE acquiring auth tokens so invalid/missing
    // arguments fail closed with exit 2 even when unauthenticated.
    let mut preloaded_cond_obj: Option<Value> = None;
    if matches!(
        spec.command_type.as_deref(),
        Some("ADD_IAM_POLICY_BINDING" | "REMOVE_IAM_POLICY_BINDING")
    ) {
        let is_add = spec.command_type.as_deref() == Some("ADD_IAM_POLICY_BINDING");
        if args.flag("member").is_none() {
            return Err(GcloudError::InvalidArgument {
                command: ctx.command_dot_path.clone(),
                flag: "--member".into(),
                message: "Must be specified.".into(),
            });
        }
        let role_val = args
            .flag("role")
            .ok_or_else(|| GcloudError::InvalidArgument {
                command: ctx.command_dot_path.clone(),
                flag: "--role".into(),
                message: "Must be specified.".into(),
            })?;
        let cond_raw = args.flag("condition");
        let cond_file = args.flag("condition-from-file");
        let remove_all = !is_add && args.bool_flag("all");
        if cond_raw.is_some() && cond_file.is_some() {
            return Err(GcloudError::InvalidArgument {
                command: ctx.command_dot_path.clone(),
                flag: "--condition".into(),
                message: "At most one of --condition | --condition-from-file can be specified."
                    .into(),
            });
        }
        if remove_all && (cond_raw.is_some() || cond_file.is_some()) {
            return Err(GcloudError::InvalidArgument {
                command: ctx.command_dot_path.clone(),
                flag: "--all".into(),
                message:
                    "At most one of --all | --condition | --condition-from-file can be specified."
                        .into(),
            });
        }
        if let Some(raw) = cond_raw
            && raw != "None"
        {
            let mut cmap = Map::new();
            for pair in split_gcloud_list_value(raw) {
                if let Some((k, v)) = pair.split_once('=') {
                    let kt = k.trim();
                    match kt {
                        "expression" | "title" | "description" => {
                            cmap.insert(kt.to_string(), Value::String(v.trim().to_string()));
                        }
                        _ => {
                            return Err(GcloudError::InvalidArgument {
                                command: ctx.command_dot_path.clone(),
                                flag: "--condition".into(),
                                message: format!(
                                    "valid keys are [None, description, expression, title]; received: {kt}"
                                ),
                            });
                        }
                    }
                }
            }
            if !cmap.contains_key("expression") || !cmap.contains_key("title") {
                return Err(GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: "--condition".into(),
                    message: "Must specify both 'expression' and 'title'.".into(),
                });
            }
            preloaded_cond_obj = Some(Value::Object(cmap));
        }
        if let Some(path) = cond_file {
            let bytes = read_file_or_stdin(path).map_err(|e| GcloudError::InvalidArgument {
                command: ctx.command_dot_path.clone(),
                flag: "--condition-from-file".into(),
                message: format!("Unable to read file [{path}]: {e}"),
            })?;
            let txt = String::from_utf8_lossy(&bytes);
            let val: Value = serde_json::from_str(&txt)
                .or_else(|_| serde_yaml_ng::from_str(&txt))
                .map_err(|e| GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: "--condition-from-file".into(),
                    message: format!("Failed to parse condition file [{path}]: {e}"),
                })?;
            let Some(obj) = val.as_object() else {
                return Err(GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: "--condition-from-file".into(),
                    message: "Condition file must contain a JSON/YAML object.".into(),
                });
            };
            if !obj.contains_key("expression") || !obj.contains_key("title") {
                return Err(GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: "--condition-from-file".into(),
                    message: "Must specify both 'expression' and 'title'.".into(),
                });
            }
            preloaded_cond_obj = Some(val);
        }
        // Upstream `iam_util.py:246`: basic roles cannot be combined with a condition.
        if is_add
            && preloaded_cond_obj.is_some()
            && matches!(role_val, "roles/owner" | "roles/editor" | "roles/viewer")
        {
            return Err(GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: "Binding with a condition and a basic role is not allowed. Basic roles are `roles/editor`, `roles/owner`, and `roles/viewer`.".into(),
            });
        }
    }

    // Validate path resolution BEFORE acquiring auth tokens so missing required flags exit 2 cleanly
    let mut resolved_path = resolve_path(&path_vars)?;

    // R21-S2-9 + R25-S2-12: Read & validate `SET_IAM_POLICY` `POLICY_FILE` (including `-` stdin
    // and strict base64 `etag` validation) BEFORE auth/network I/O.
    let preloaded_policy_obj: Option<Value> = if let Some(policy_param) = active_params
        .iter()
        .find(|p| p.api_field == "__policy_file__")
    {
        let pvals = resolve_param_vals(policy_param);
        if let Some(policy_path) = pvals.last() {
            let bytes = read_file_or_stdin(policy_path).map_err(|e| GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: format!("Unable to read policy file [{policy_path}]: {e}"),
            })?;
            let raw = String::from_utf8_lossy(&bytes);
            let parsed: Value = serde_json::from_str(&raw)
                .or_else(|_| serde_yaml_ng::from_str(&raw))
                .map_err(|e| GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: format!("Failed to parse policy file [{policy_path}]: {e}"),
                })?;
            let Some(obj) = parsed.as_object() else {
                return Err(GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: format!(
                        "Failed to parse policy file [{policy_path}]: Policy file must contain a YAML or JSON object."
                    ),
                });
            };
            if let Some(etag_val) = obj.get("etag").filter(|v| !v.is_null()) {
                let valid_b64 = etag_val.as_str().is_some_and(|s| {
                    use base64::Engine;
                    s.is_empty()
                        || base64::engine::general_purpose::STANDARD.decode(s).is_ok()
                        || base64::engine::general_purpose::URL_SAFE.decode(s).is_ok()
                });
                if !valid_b64 {
                    return Err(GcloudError::CommandError {
                        command: ctx.command_dot_path.clone(),
                        message: format!(
                            "The etag of policy file [{policy_path}] is not properly formatted. Incorrect padding"
                        ),
                    });
                }
            }
            Some(parsed)
        } else {
            None
        }
    } else {
        None
    };

    // R20-S2-4 + R25-S2-13: Read, parse & schema-validate declarative `IMPORT` `--source` BEFORE
    // auth/network I/O so missing/malformed/incomplete source files fail closed locally.
    let preloaded_import_obj: Option<Map<String, Value>> = if spec.command_type.as_deref()
        == Some("IMPORT")
    {
        let raw_import = if let Some(src_path) = args.flag("source").filter(|s| *s != "-") {
            std::fs::read_to_string(src_path).map_err(|e| GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: format!("Unable to read file [{src_path}]: {e}"),
            })?
        } else {
            use std::io::Read;
            let mut buf = String::new();
            std::io::stdin()
                .read_to_string(&mut buf)
                .map_err(|e| GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: format!("Unable to read source from stdin: {e}"),
                })?;
            buf
        };
        let parsed_import: Value = serde_json::from_str(&raw_import)
            .or_else(|_| serde_yaml_ng::from_str(&raw_import))
            .map_err(|e| GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: format!("Failed to parse import source: {e}"),
            })?;
        match parsed_import {
            Value::Object(mut map) => {
                for req_field in &spec.import_required_fields {
                    if !map.contains_key(req_field) {
                        return Err(GcloudError::CommandError {
                            command: ctx.command_dot_path.clone(),
                            message: format!("'{req_field}' is a required property"),
                        });
                    }
                }
                // R27-S2-13: Upstream `yaml_validator.Validator(schema_path)` enforces JSON
                // schema `additionalProperties: false` (permitting/stripping `COMMENT`/`UNKNOWN`).
                if !spec.export_schema_fields.is_empty() {
                    for key in map.keys() {
                        if key != "COMMENT"
                            && key != "UNKNOWN"
                            && !spec.export_schema_fields.iter().any(|f| f == key)
                        {
                            return Err(GcloudError::CommandError {
                                command: ctx.command_dot_path.clone(),
                                message: format!(
                                    "Additional properties are not allowed ('{key}' was unexpected)"
                                ),
                            });
                        }
                    }
                    map.remove("COMMENT");
                    map.remove("UNKNOWN");
                }
                Some(map)
            }
            _ => {
                return Err(GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: "Import source must be a YAML or JSON object.".into(),
                });
            }
        }
    } else {
        None
    };

    // R20-S2-1: Interactive confirmation prompt (`input.confirmation_prompt` & `DELETE` default)
    // MUST run BEFORE auth/network I/O, reject unattended non-TTY stdin (`UnattendedPromptError`),
    // require explicit `y|yes` (or empty on TTY when `default_continue`), and use `res_spec.name`.
    if let Some(ref prompt_tpl) = spec.confirmation_prompt
        && !ctx.flags.quiet
        && !ctx.config.get_bool("core", "disable_prompts", &ctx.flags)
    {
        use std::io::{IsTerminal, Write};
        let mut rendered = prompt_tpl.clone();
        let res_name = args
            .positionals
            .first()
            .cloned()
            .or_else(|| path_vars.values().last().cloned())
            .unwrap_or_default();
        let res_type = res_spec
            .as_ref()
            .map(|r| r.name.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("resource");
        rendered = rendered.replace("{__name__}", &res_name);
        rendered = rendered.replace("{resource}", res_type);
        for (k, v) in &path_vars {
            rendered = rendered.replace(&format!("{{{k}}}"), v);
        }
        let _ = writeln!(std::io::stderr(), "{rendered}");
        let suffix = if spec.default_continue {
            "(Y/n)"
        } else {
            "(y/N)"
        };
        let _ = write!(std::io::stderr(), "\nDo you want to continue {suffix}?  ");
        let _ = std::io::stderr().flush();
        // Upstream `console_io.PromptContinue`: read from stdin BEFORE checking TTY so piped
        // `printf 'y\n' | gcloud ...` works, and loop on invalid answers.
        loop {
            let mut answer = String::new();
            let n = std::io::stdin().read_line(&mut answer).unwrap_or(0);
            if n == 0 {
                if !std::io::stdin().is_terminal() {
                    return Err(GcloudError::CommandError {
                        command: ctx.command_dot_path.clone(),
                        message: "This prompt could not be answered because you are not in an interactive session. You can re-run the command with the --quiet flag to accept default answers for all prompts.".into(),
                    });
                }
                return Err(GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: "Aborted by user.".into(),
                });
            }
            let low = answer.trim().to_ascii_lowercase();
            if low.is_empty() {
                if spec.default_continue {
                    break;
                }
                return Err(GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: "Aborted by user.".into(),
                });
            }
            match low.as_str() {
                "y" | "yes" => break,
                "n" | "no" => {
                    return Err(GcloudError::CommandError {
                        command: ctx.command_dot_path.clone(),
                        message: "Aborted by user.".into(),
                    });
                }
                _ => {
                    let _ = write!(std::io::stderr(), "Please enter 'y' or 'n':  ");
                    let _ = std::io::stderr().flush();
                }
            }
        }
    }

    let http = HttpClient::from_context(ctx)?;
    let token = AuthManager::get_access_token(ctx, &http)?;

    // Upstream `pubsublite` resolves project ID -> project number via Cloud Resource Manager v1
    // and routes admin requests to the regional endpoint `https://<region>-pubsublite.googleapis.com/`.
    if api_name == "pubsublite"
        && let Some(proj) = path_vars.get("projectsId").cloned()
        && !proj.is_empty()
        && !proj.chars().all(|c| c.is_ascii_digit())
    {
        let crm_base = ctx.try_resolve_api_base_url(
            "cloudresourcemanager",
            "https://cloudresourcemanager.googleapis.com/",
        )?;
        let enc_proj = encode_path_segment_checked(&proj)?;
        let crm_url = format!(
            "{}?alt=json",
            join_declarative_url(&crm_base, &format!("v1/projects/{enc_proj}"))
        );
        let crm_resp = http.api_request(ctx, "GET", &crm_url, Some(&token), None, None)?;
        if !crm_resp.is_success() {
            return Err(format_api_error(&ctx.command_dot_path, &crm_resp));
        }
        let crm_json = crm_resp.json()?;
        if let Some(pnum) = crm_json.get("projectNumber").and_then(|v| v.as_str()) {
            path_vars.insert("projectsId".into(), pnum.to_string());
            path_vars.insert("project".into(), pnum.to_string());
            path_vars.insert("projectId".into(), pnum.to_string());
            resolved_path = resolve_path(&path_vars)?;
        }
    }

    // Build query parameters & JSON body
    let mut query_pairs: Vec<(String, String)> = vec![("alt".into(), "json".into())];
    let is_list_cmd = spec.is_list || spec.method == "list" || spec.method == "aggregatedList";
    if api_name == "compute" && is_list_cmd && method.query_params.iter().any(|q| q == "maxResults")
    {
        let max_res = ctx.flags.page_size.unwrap_or(500);
        query_pairs.push(("maxResults".into(), max_res.to_string()));
    }
    let mut body_root = Value::Object(Map::new());

    // Bind primary resource ID (positional OR non-positional `--<leaf>` flag) to `request_id_field`
    // on AIP-133 create/insert mutations (R25-S2-4).
    let effective_req_id_field = spec.request_id_field.as_deref().or_else(|| {
        res_spec
            .as_ref()
            .and_then(|rs| rs.request_id_field.as_deref())
    });
    if matches!(spec.method.as_str(), "create" | "insert")
        && let Some(req_id_field) = effective_req_id_field
        && !req_id_field.is_empty()
    {
        let resolved_res_id: Option<String> = args.positionals.first().cloned().or_else(|| {
            res_spec.as_ref().and_then(|rs| {
                let leaf_attr = rs
                    .leaf_attribute
                    .as_deref()
                    .and_then(|la| rs.attributes.iter().find(|a| a.attribute_name == la))
                    .or_else(|| rs.attributes.last());
                leaf_attr.and_then(|a| {
                    let fname = a.attribute_name.replace('_', "-");
                    args.flag(&fname).map(|s| s.to_string()).or_else(|| {
                        lookup_path_var(&path_vars, &a.parameter_name)
                            .or_else(|| lookup_path_var(&path_vars, &a.attribute_name))
                            .map(|s| s.to_string())
                    })
                })
            })
        });
        if let Some(ref res_id) = resolved_res_id {
            let short_id = res_id.rsplit('/').next().unwrap_or(res_id);
            apply_param(
                req_id_field,
                short_id,
                "string",
                method,
                &mut query_pairs,
                &mut body_root,
            );
        }
    }

    // Apply YAML `request.resource_method_params` (e.g. `foo.bar: '{__relative_name__}'` or `{attr}`).
    if !spec.resource_method_params.is_empty() {
        let rel_no_ver = {
            let trimmed = resolved_path.trim_start_matches('/');
            let stripped = if let Some((first, rest)) = trimmed.split_once('/')
                && first.starts_with('v')
                && first.len() >= 2
                && first.as_bytes()[1].is_ascii_digit()
            {
                rest
            } else {
                trimmed
            };
            percent_decode_path(stripped)
        };
        let leaf_short = args
            .positionals
            .first()
            .map(|p| p.rsplit('/').next().unwrap_or(p).to_string())
            .or_else(|| {
                res_spec.as_ref().and_then(|rs| {
                    rs.attributes
                        .last()
                        .and_then(|a| {
                            lookup_path_var(&path_vars, &a.parameter_name)
                                .or_else(|| lookup_path_var(&path_vars, &a.attribute_name))
                        })
                        .map(|s| s.rsplit('/').next().unwrap_or(s).to_string())
                })
            });
        for (api_field, tpl) in &spec.resource_method_params {
            let mut rendered = String::new();
            let mut rest = tpl.as_str();
            let mut all_ok = true;
            while let Some(open) = rest.find('{') {
                rendered.push_str(&rest[..open]);
                let after = &rest[open + 1..];
                let Some(close) = after.find('}') else {
                    all_ok = false;
                    break;
                };
                let key = &after[..close];
                let resolved_var = match key {
                    "__relative_name__" => Some(rel_no_ver.clone()),
                    "__name__" => leaf_short.clone(),
                    other => lookup_path_var(&path_vars, other).map(|s| s.to_string()),
                };
                if let Some(v) = resolved_var {
                    rendered.push_str(&v);
                } else {
                    all_ok = false;
                    break;
                }
                rest = &after[close + 1..];
            }
            if all_ok {
                rendered.push_str(rest);
                if !rendered.is_empty() {
                    apply_param(
                        api_field,
                        &rendered,
                        "string",
                        method,
                        &mut query_pairs,
                        &mut body_root,
                    );
                }
            }
        }
    }

    // Route active-track static_fields to query_pairs when listed in method.query_params (so GET/LIST/DELETE don't drop them!)
    let active_static_fields = spec
        .track_static_fields
        .get(&active_track)
        .unwrap_or(&spec.static_fields);
    for (k, v) in active_static_fields {
        let parsed: Value = serde_json::from_str(v).unwrap_or_else(|_| Value::String(v.clone()));
        if method.query_params.iter().any(|q| q == k) {
            let s = match &parsed {
                Value::String(st) => st.clone(),
                Value::Bool(b) => {
                    if *b {
                        "True".to_string()
                    } else {
                        "False".to_string()
                    }
                }
                other => other.to_string(),
            };
            query_pairs.push((k.clone(), s));
        } else {
            insert_dotted_json(&mut body_root, k, parsed);
        }
    }

    fn map_choice_value(param: &gcloud_registry::DeclarativeParam, raw: &str) -> String {
        if let Some(mapped) = param.choices.get(raw) {
            return mapped.clone();
        }
        // Case- and separator-normalized choice lookup (matches Python ChoiceEnumMapper)
        let norm_raw = raw.to_ascii_lowercase().replace('_', "-");
        if let Some((_, mapped)) = param.choices.iter().find(|(k, _)| {
            k.eq_ignore_ascii_case(raw) || k.to_ascii_lowercase().replace('_', "-") == norm_raw
        }) {
            return mapped.clone();
        }
        // Upstream enum query params like `view=basic` / `accessLevelFormat=as-defined` map to UPPER_SNAKE_CASE
        if matches!(param.api_field.as_str(), "view" | "accessLevelFormat")
            && raw
                .chars()
                .all(|c| c.is_ascii_lowercase() || c == '-' || c == '_')
        {
            return raw.replace('-', "_").to_ascii_uppercase();
        }
        raw.to_string()
    }

    for param in &active_params {
        let neg_arg = format!("no-{}", param.arg_name);
        let pos_vals = resolve_param_vals(param);
        let has_neg = args.has_flag(&neg_arg);
        if pos_vals.is_empty() && !has_neg {
            if let Some(def) = &param.default_value
                && (!spec.update_read_modify_update
                    || lookup_dotted_json(&body_root, &param.api_field).is_none())
            {
                let mapped = map_choice_value(param, def);
                apply_param(
                    &param.api_field,
                    &mapped,
                    &param.param_type,
                    method,
                    &mut query_pairs,
                    &mut body_root,
                );
            }
            continue;
        }
        // Handle implicit `SET_IAM_POLICY` positional `POLICY_FILE` (JSON or YAML, preloaded before auth)
        if param.api_field == "__policy_file__" {
            if let Some(mut parsed) = preloaded_policy_obj.clone() {
                let mut mask_fields: Vec<String> = parsed
                    .as_object()
                    .map(|m| m.keys().cloned().collect())
                    .unwrap_or_default();
                mask_fields.sort();
                let eff_policy_ver = spec
                    .track_iam_policy_versions
                    .get(&active_track)
                    .copied()
                    .or(spec.iam_policy_version);
                if let Some(ver) = eff_policy_ver
                    && let Some(obj) = parsed.as_object_mut()
                {
                    obj.insert("version".into(), Value::Number(ver.into()));
                }
                let req_prefix = if let Some(ref p) = spec.iam_set_policy_request_path {
                    p.strip_suffix(".policy").unwrap_or(p).to_string()
                } else if let Some(rf) = &method.request_field {
                    rf.clone()
                } else {
                    String::new()
                };
                let policy_path_str = if req_prefix.is_empty() {
                    "policy".to_string()
                } else {
                    format!("{req_prefix}.policy")
                };
                insert_dotted_json(&mut body_root, &policy_path_str, parsed);
                // R20-S2-3: Emit `updateMask` strictly when `SetIamPolicyRequest` declares `updateMask`
                if spec.set_iam_policy_has_update_mask && !mask_fields.is_empty() {
                    let mask_path_str = if req_prefix.is_empty() {
                        "updateMask".to_string()
                    } else {
                        format!("{req_prefix}.updateMask")
                    };
                    insert_dotted_json(
                        &mut body_root,
                        &mask_path_str,
                        Value::String(mask_fields.join(",")),
                    );
                }
            }
            continue;
        }
        // Skip clearable/patch pseudo-fields here; they are applied per-api_field in the
        // unified read-modify-write block below (so `--no-clear-*` is always a safe no-op).
        if param.api_field.is_empty()
            || param.api_field.starts_with("__clear_")
            || param.api_field.starts_with("__remove_")
            || param.api_field.starts_with("__update_map__")
            || param.api_field.starts_with("__add_list__")
        {
            continue;
        }
        if has_neg {
            let neg_wins = match (
                args.flags.get_index_of(&param.arg_name),
                args.flags.get_index_of(&neg_arg),
            ) {
                (Some(p), Some(n)) => n > p,
                (None, Some(_)) => true,
                _ => false,
            };
            if neg_wins {
                let mapped = map_choice_value(param, "false");
                let eff_ty = effective_param_type(param, &mapped);
                apply_param(
                    &param.api_field,
                    &mapped,
                    eff_ty,
                    method,
                    &mut query_pairs,
                    &mut body_root,
                );
                continue;
            }
        }
        if let Some(pre) = precomputed_param_values.get(&param.arg_name) {
            if method.query_params.iter().any(|q| q == &param.api_field) {
                match pre {
                    Value::Array(arr) => {
                        for item in arr {
                            let s = match item {
                                Value::String(st) => st.clone(),
                                other => other.to_string(),
                            };
                            query_pairs.push((param.api_field.clone(), s));
                        }
                    }
                    Value::String(st) => {
                        query_pairs.push((param.api_field.clone(), st.clone()));
                    }
                    other => {
                        query_pairs.push((param.api_field.clone(), other.to_string()));
                    }
                }
            } else if !method.path_params.iter().any(|p| p == &param.api_field) {
                insert_dotted_json(&mut body_root, &param.api_field, pre.clone());
            }
            continue;
        }
        if let Some(spec_fields) = spec.arg_dict_specs.get(&param.arg_name) {
            let target_field = param
                .api_field
                .strip_suffix(".additionalProperties")
                .unwrap_or(&param.api_field);
            let src_vals: Vec<&String> = if param.repeated || param.append {
                pos_vals.iter().collect()
            } else {
                pos_vals.last().into_iter().collect()
            };
            let built_objs: Vec<Value> = src_vals
                .into_iter()
                .map(|raw| build_arg_dict_object(raw, spec_fields))
                .collect();
            if !target_field.is_empty() {
                let out_val = if param.repeated || param.append {
                    Value::Array(built_objs)
                } else {
                    built_objs
                        .into_iter()
                        .last()
                        .unwrap_or_else(|| Value::Object(Map::new()))
                };
                insert_dotted_json(&mut body_root, target_field, out_val);
            }
            continue;
        }
        let is_dict_field = param.param_type == "dict"
            || param.param_type == "dict_allow_key_only"
            || param.param_type == "arg_object_map"
            || param.api_field.ends_with(".additionalProperties");
        if is_dict_field {
            let target_field = param
                .api_field
                .strip_suffix(".additionalProperties")
                .unwrap_or(&param.api_field);
            let mut map_obj = Map::new();
            let src_vals: Vec<&String> = if param.append {
                pos_vals.iter().collect()
            } else {
                pos_vals.last().into_iter().collect()
            };
            for raw in src_vals {
                if param.param_type == "arg_object_map" {
                    if let Ok(entries) =
                        parse_arg_object_map_entries(&ctx.command_dot_path, &param.arg_name, raw)
                    {
                        for (k, v) in entries {
                            map_obj.insert(k, Value::String(v));
                        }
                    }
                } else {
                    for entry in split_gcloud_list_value(raw) {
                        if let Some((k, v)) = entry.split_once('=') {
                            map_obj.insert(k.trim().to_string(), Value::String(v.to_string()));
                        } else if param.param_type == "dict_allow_key_only"
                            && !entry.trim().is_empty()
                        {
                            map_obj.insert(entry.trim().to_string(), Value::String(String::new()));
                        }
                    }
                }
            }
            if !target_field.is_empty() {
                insert_dotted_json(&mut body_root, target_field, Value::Object(map_obj));
            }
            continue;
        }
        if param.repeated {
            let src_vals: Vec<&String> = if param.append {
                pos_vals.iter().collect()
            } else {
                pos_vals.last().into_iter().collect()
            };
            let expanded: Vec<String> = src_vals
                .into_iter()
                .flat_map(|v| split_gcloud_list_value(v))
                .filter(|s| !s.is_empty())
                .collect();
            if method.query_params.iter().any(|q| q == &param.api_field) {
                for v in &expanded {
                    let mapped = map_choice_value(param, v);
                    query_pairs.push((param.api_field.clone(), mapped));
                }
            } else if !method.path_params.iter().any(|p| p == &param.api_field) {
                let arr: Vec<Value> = expanded
                    .iter()
                    .map(|v| {
                        let mapped = map_choice_value(param, v);
                        let final_val = expand_secondary_resource_param(
                            registry, param, &mapped, &path_vars, args,
                        );
                        let eff_type = effective_param_type(param, &final_val);
                        parse_typed_value(&final_val, eff_type)
                    })
                    .collect();
                insert_dotted_json(&mut body_root, &param.api_field, Value::Array(arr));
            }
        } else if let Some(v) = pos_vals.last() {
            let mapped = map_choice_value(param, v);
            let final_val =
                expand_secondary_resource_param(registry, param, &mapped, &path_vars, args);
            let eff_type = effective_param_type(param, &final_val);
            apply_param(
                &param.api_field,
                &final_val,
                eff_type,
                method,
                &mut query_pairs,
                &mut body_root,
            );
        }
    }

    // Unified per-`api_field` clearable / read-modify-write PATCH handling for maps, repeated lists,
    // and scalars (prevents cross-field state mixing, handles arbitrary `--update-<map>`, `--add-<list>`,
    // `--remove-<list>`, `--clear-<list>`, and `--clear-<scalar>` cleanly).
    #[derive(Default)]
    struct MapPatch {
        clear: bool,
        remove_keys: Vec<String>,
        update_pairs: Vec<(String, Value)>,
    }
    #[derive(Default)]
    struct ListPatch {
        clear: bool,
        remove_vals: Vec<Value>,
        add_vals: Vec<Value>,
    }
    let mut map_patches: BTreeMap<String, MapPatch> = BTreeMap::new();
    let mut list_patches: BTreeMap<String, ListPatch> = BTreeMap::new();
    let mut scalar_clears: Vec<String> = Vec::new();
    let is_bool_active = |arg_name: &str| -> bool {
        let neg_arg = format!("no-{arg_name}");
        let neg_wins = args.has_flag(&neg_arg)
            && match (
                args.flags.get_index_of(arg_name),
                args.flags.get_index_of(&neg_arg),
            ) {
                (Some(p), Some(n)) => n > p,
                (None, Some(_)) => true,
                _ => false,
            };
        !neg_wins && args.bool_flag(arg_name)
    };
    let strip_pseudo = |api_field: &str, prefix: &str, default_f: &str| -> Option<String> {
        api_field.strip_prefix(prefix).map(|r| {
            let trimmed = r.strip_prefix(':').unwrap_or(r);
            if trimmed.is_empty() {
                default_f.to_string()
            } else {
                trimmed.to_string()
            }
        })
    };
    for param in &active_params {
        if let Some(target) = strip_pseudo(&param.api_field, "__clear_map__", "labels")
            .or_else(|| strip_pseudo(&param.api_field, "__clear_labels__", "labels"))
        {
            if is_bool_active(&param.arg_name) {
                map_patches.entry(target).or_default().clear = true;
            } else if spec.update_read_modify_update
                && args.has_flag(&format!("no-{}", param.arg_name))
            {
                // R27-S2-14: `--no-clear-<map>` on `read_modify_update` marks the field dirty in
                // `updateMask` while preserving existing map entries.
                map_patches.entry(target).or_default();
            }
        } else if let Some(target) = strip_pseudo(&param.api_field, "__remove_map__", "labels")
            .or_else(|| strip_pseudo(&param.api_field, "__remove_labels__", "labels"))
        {
            let vals = args.flag_values(&param.arg_name);
            if !vals.is_empty() {
                let entry = map_patches.entry(target).or_default();
                for raw in &vals {
                    for k in split_gcloud_list_value(raw) {
                        let kt = k.trim();
                        if !kt.is_empty() {
                            entry.remove_keys.push(kt.to_string());
                        }
                    }
                }
            }
        } else if let Some(target) = strip_pseudo(&param.api_field, "__update_map__", "labels") {
            if let Some(Value::Object(pre_map)) = precomputed_param_values.get(&param.arg_name) {
                if !pre_map.is_empty() {
                    let entry = map_patches.entry(target).or_default();
                    for (k, v) in pre_map {
                        entry.update_pairs.push((k.clone(), v.clone()));
                    }
                }
            } else {
                let vals = args.flag_values(&param.arg_name);
                if !vals.is_empty() {
                    let mut parsed_pairs: Vec<(String, Value)> = Vec::new();
                    for raw in &vals {
                        if param.param_type == "arg_object_map" {
                            if let Ok(entries) = parse_arg_object_map_entries(
                                &ctx.command_dot_path,
                                &param.arg_name,
                                raw,
                            ) {
                                for (k, v) in entries {
                                    parsed_pairs.push((k, Value::String(v)));
                                }
                            }
                        } else {
                            for pair in split_gcloud_list_value(raw) {
                                if let Some((k, v)) = pair.split_once('=') {
                                    parsed_pairs
                                        .push((k.trim().to_string(), Value::String(v.to_string())));
                                }
                            }
                        }
                    }
                    if !parsed_pairs.is_empty() {
                        let entry = map_patches.entry(target).or_default();
                        entry.update_pairs.extend(parsed_pairs);
                    }
                }
            }
        } else if let Some(target) = strip_pseudo(&param.api_field, "__clear_list__", "") {
            if !target.is_empty() {
                if is_bool_active(&param.arg_name) {
                    list_patches.entry(target).or_default().clear = true;
                } else if args.has_flag(&format!("no-{}", param.arg_name)) {
                    // `--no-clear-<list>` marks the field dirty in `updateMask` without clearing it.
                    list_patches.entry(target).or_default();
                }
            }
        } else if let Some(target) = strip_pseudo(&param.api_field, "__remove_list__", "") {
            let vals = args.flag_values(&param.arg_name);
            if !target.is_empty() && !vals.is_empty() {
                let entry = list_patches.entry(target).or_default();
                let src: Vec<&String> = if param.append || param.repeated {
                    vals.iter().collect()
                } else {
                    vals.last().into_iter().collect()
                };
                if let Some(pre) = precomputed_param_values.get(&param.arg_name) {
                    match pre {
                        Value::Array(arr) => entry.remove_vals.extend(arr.iter().cloned()),
                        other => entry.remove_vals.push(other.clone()),
                    }
                } else if let Some(spec_fields) = spec.arg_dict_specs.get(&param.arg_name) {
                    for raw in src {
                        entry
                            .remove_vals
                            .push(build_arg_dict_object(raw, spec_fields));
                    }
                } else {
                    for raw in src {
                        for v in split_gcloud_list_value(raw) {
                            let vt = v.trim();
                            if !vt.is_empty() {
                                entry.remove_vals.push(parse_typed_value(
                                    &map_choice_value(param, vt),
                                    &param.param_type,
                                ));
                            }
                        }
                    }
                }
            }
        } else if let Some(target) = strip_pseudo(&param.api_field, "__add_list__", "") {
            let vals = args.flag_values(&param.arg_name);
            if !target.is_empty() && !vals.is_empty() {
                let entry = list_patches.entry(target).or_default();
                let src: Vec<&String> = if param.append || param.repeated {
                    vals.iter().collect()
                } else {
                    vals.last().into_iter().collect()
                };
                if let Some(pre) = precomputed_param_values.get(&param.arg_name) {
                    match pre {
                        Value::Array(arr) => entry.add_vals.extend(arr.iter().cloned()),
                        other => entry.add_vals.push(other.clone()),
                    }
                } else if let Some(spec_fields) = spec.arg_dict_specs.get(&param.arg_name) {
                    for raw in src {
                        entry.add_vals.push(build_arg_dict_object(raw, spec_fields));
                    }
                } else {
                    for raw in src {
                        for v in split_gcloud_list_value(raw) {
                            let vt = v.trim();
                            if !vt.is_empty() {
                                entry.add_vals.push(parse_typed_value(
                                    &map_choice_value(param, vt),
                                    &param.param_type,
                                ));
                            }
                        }
                    }
                }
            }
        } else if let Some(target) = strip_pseudo(&param.api_field, "__clear_scalar__", "")
            && !target.is_empty()
            && is_bool_active(&param.arg_name)
        {
            scalar_clears.push(target);
        }
    }
    // If a direct map param (e.g. `--labels=a=1` or `--attributes=k={...}`) was provided
    // alongside `--clear-<map>`, preserve its entries as updates on top of the clear.
    for param in &active_params {
        let is_direct_dict = (param.param_type == "dict" || is_arg_object_param(&param.param_type))
            && !param.api_field.starts_with("__")
            && !param.api_field.is_empty();
        if is_direct_dict {
            let target = param
                .api_field
                .strip_suffix(".additionalProperties")
                .unwrap_or(&param.api_field);
            if let Some(mp) = map_patches.get_mut(target) {
                if let Some(Value::Object(pre_map)) = precomputed_param_values.get(&param.arg_name)
                {
                    for (k, v) in pre_map {
                        mp.update_pairs.push((k.clone(), v.clone()));
                    }
                } else {
                    let vals = args.flag_values(&param.arg_name);
                    let src: Vec<&String> = if param.append {
                        vals.iter().collect()
                    } else {
                        vals.last().into_iter().collect()
                    };
                    for raw in src {
                        for pair in split_gcloud_list_value(raw) {
                            if let Some((k, v)) = pair.split_once('=') {
                                mp.update_pairs.push((
                                    k.trim().to_string(),
                                    Value::String(v.trim().to_string()),
                                ));
                            }
                        }
                    }
                }
            }
        }
    }

    // R16-S2-5 + R17-S2-12 + R23-S2-2: Inject `iam.policy_version` on GET_IAM_POLICY commands
    if spec.command_type.as_deref() == Some("GET_IAM_POLICY")
        && let Some(ver) = spec
            .track_iam_policy_versions
            .get(&active_track)
            .copied()
            .or(spec.iam_policy_version)
    {
        let raw_ver_path = spec
            .iam_get_policy_version_path
            .as_deref()
            .unwrap_or("options.requestedPolicyVersion");
        if method.http_method == "GET" {
            let wire_qname = resolve_iam_version_query_param(raw_ver_path, &method.query_params);
            if !query_pairs.iter().any(|(k, _)| k == &wire_qname) {
                query_pairs.push((wire_qname, ver.to_string()));
            }
        } else {
            let body_path = method
                .request_field
                .as_deref()
                .and_then(|rf| raw_ver_path.strip_prefix(&format!("{rf}.")))
                .unwrap_or(raw_ver_path);
            insert_dotted_json(&mut body_root, body_path, Value::Number(ver.into()));
        }
    }

    let needs_get =
        (matches!(method.http_method.as_str(), "PATCH" | "PUT") && spec.update_read_modify_update)
            || (method.http_method == "PATCH"
                && (map_patches.values().any(|p| {
                    !p.clear && (!p.remove_keys.is_empty() || !p.update_pairs.is_empty())
                }) || list_patches
                    .values()
                    .any(|p| !p.clear && (!p.remove_vals.is_empty() || !p.add_vals.is_empty()))));
    let cur_resource: Option<Value> = if needs_get {
        let get_base = resolve_api_base_preserving_path(ctx, api_name, &default_base)?;
        let get_url = format!(
            "{}?alt=json",
            join_declarative_url(&get_base, &resolved_path)
        );
        let get_resp = http.api_request(ctx, "GET", &get_url, Some(&token), None, None)?;
        if !get_resp.is_success() {
            return Err(format_api_error(&ctx.command_dot_path, &get_resp));
        }
        Some(get_resp.json()?)
    } else {
        None
    };

    // R16-S2-11 + R17-S2-15: For `update.read_modify_update: true`, seed `body_root` with the fetched
    // resource and merge user-provided fields on top, replacing (not deep-merging) explicit dict/map
    // replacement fields so deleted map entries are not resurrected.
    if spec.update_read_modify_update
        && let Some(ref cur) = cur_resource
    {
        let replace_paths: std::collections::BTreeSet<String> = active_params
            .iter()
            .filter(|p| {
                !p.api_field.is_empty()
                    && (p.param_type == "dict"
                        || p.param_type.contains("ArgDict")
                        || p.api_field.ends_with(".additionalProperties"))
            })
            .map(|p| {
                p.api_field
                    .strip_suffix(".additionalProperties")
                    .unwrap_or(&p.api_field)
                    .to_string()
            })
            .collect();
        let mut base_doc = if let Some(rf) = &method.request_field {
            let mut wrap = Map::new();
            wrap.insert(rf.clone(), cur.clone());
            Value::Object(wrap)
        } else {
            cur.clone()
        };
        deep_merge_json_with_replace(&mut base_doc, &body_root, "", &replace_paths);
        body_root = base_doc;
    }

    fn lookup_cur_field<'a>(cur: &'a Value, req_field: Option<&str>, api_f: &str) -> &'a Value {
        let rel = if let Some(rf) = req_field {
            api_f.strip_prefix(&format!("{rf}.")).unwrap_or(api_f)
        } else {
            api_f
        };
        let mut ptr = cur;
        for seg in rel.split('.') {
            ptr = ptr.get(seg).unwrap_or(&Value::Null);
        }
        ptr
    }

    for (field, patch) in &map_patches {
        let mut merged = Map::new();
        if !patch.clear
            && let Some(ref cur) = cur_resource
            && let Some(existing) =
                lookup_cur_field(cur, method.request_field.as_deref(), field).as_object()
        {
            for (k, v) in existing {
                merged.insert(k.clone(), v.clone());
            }
        }
        // Upstream `labels_util.py:436-462`: apply clear -> update -> remove so `--remove-*` wins.
        for (uk, uv) in &patch.update_pairs {
            merged.insert(uk.clone(), uv.clone());
        }
        for rk in &patch.remove_keys {
            merged.remove(rk);
        }
        let write_field = if let Some(rf) = method.request_field.as_deref()
            && !rf.is_empty()
            && !field.starts_with(&format!("{rf}."))
        {
            format!("{rf}.{field}")
        } else {
            field.clone()
        };
        insert_dotted_json(&mut body_root, &write_field, Value::Object(merged));
    }

    for (field, patch) in &list_patches {
        let mut merged: Vec<Value> = Vec::new();
        if !patch.clear
            && let Some(ref cur) = cur_resource
            && let Some(existing) =
                lookup_cur_field(cur, method.request_field.as_deref(), field).as_array()
        {
            merged.extend(existing.iter().cloned());
        }
        if !patch.remove_vals.is_empty() {
            merged.retain(|item| {
                !patch.remove_vals.iter().any(|r| {
                    if item == r {
                        return true;
                    }
                    // Also support string comparison when removing scalar entries
                    if let (Some(is), Some(rs)) = (item.as_str(), r.as_str()) {
                        return is == rs;
                    }
                    false
                })
            });
        }
        for parsed in &patch.add_vals {
            if !merged.contains(parsed) {
                merged.push(parsed.clone());
            }
        }
        if merged.is_empty() {
            // Upstream apitools `protojson.py:310` (`if value == []: continue`) omits ALL empty
            // repeated fields (both scalar and message, whether from `--clear-*` or `--remove-*`),
            // while retaining any enclosing empty parent message `{}` for nested message fields.
            if let Some((parent_path, leaf_key)) = field.rsplit_once('.') {
                if patch.remove_vals.iter().any(|v| v.is_object())
                    && lookup_dotted_json(&body_root, parent_path).is_none()
                {
                    insert_dotted_json(&mut body_root, parent_path, Value::Object(Map::new()));
                }
                if let Some(obj) = parent_path
                    .split('.')
                    .try_fold(&mut body_root, |node, seg| {
                        node.as_object_mut().and_then(|m| m.get_mut(seg))
                    })
                    .and_then(|n| n.as_object_mut())
                {
                    obj.remove(leaf_key);
                }
            } else if let Some(obj) = body_root.as_object_mut() {
                obj.remove(field.as_str());
            }
        } else {
            insert_dotted_json(&mut body_root, field, Value::Array(merged));
        }
    }

    // Collect explicitly provided body fields so `--clear-<group>` never wipes a child flag
    // explicitly provided in the same invocation (R25-S2-5).
    let explicit_body_fields: Vec<String> = active_params
        .iter()
        .filter(|p| {
            let neg_arg = format!("no-{}", p.arg_name);
            (!resolve_param_vals(p).is_empty() || args.has_flag(&neg_arg))
                && !p.api_field.is_empty()
                && !p.api_field.starts_with("__")
        })
        .map(|p| p.api_field.clone())
        .collect();
    for field in &scalar_clears {
        let prefix = format!("{field}.");
        let child_overrides: Vec<(String, Value)> = explicit_body_fields
            .iter()
            .filter(|ef| ef.as_str() == field.as_str() || ef.starts_with(&prefix))
            .filter_map(|ef| {
                lookup_dotted_json(&body_root, ef)
                    .cloned()
                    .map(|v| (ef.clone(), v))
            })
            .collect();
        // Upstream apitools `protojson.py:266` (`if value is None: continue`) omits cleared scalar/
        // message fields from the PATCH JSON body, while preserving explicitly-set child flags.
        remove_dotted_json(&mut body_root, field);
        for (ef, val) in child_overrides {
            insert_dotted_json(&mut body_root, &ef, val);
        }
    }

    // R20-S2-2: Auto-compute `updateMask` / `fieldMask` (both top-level query param AND
    // body-nested `<request_field>.updateMask` / `<request_field>.fieldMask`) on PATCH mutations.
    let resolved_mask_path: Option<String> = spec.update_mask_path.clone().or_else(|| {
        if method.query_params.iter().any(|q| q == "updateMask") {
            Some("updateMask".to_string())
        } else if method.query_params.iter().any(|q| q == "fieldMask") {
            Some("fieldMask".to_string())
        } else {
            None
        }
    });
    if method.http_method == "PATCH"
        && !spec.update_disable_auto_field_mask
        && spec.command_type.as_deref() != Some("IMPORT")
        && let Some(ref mask_path) = resolved_mask_path
    {
        let is_query_mask =
            !mask_path.contains('.') && method.query_params.iter().any(|q| q == mask_path);
        let already_set = if is_query_mask {
            query_pairs.iter().any(|(k, _)| k == mask_path)
        } else {
            lookup_dotted_json(&body_root, mask_path).is_some()
        };
        if !already_set {
            let strip_depth = if is_query_mask {
                if method.request_field.is_some() { 1 } else { 0 }
            } else {
                mask_path.split('.').count()
            };
            let mut mask_fields: Vec<String> = Vec::new();
            let mut push_mask = |raw_field: &str| {
                let cleaned = raw_field
                    .strip_suffix(".additionalProperties")
                    .unwrap_or(raw_field);
                let field = if strip_depth > 0 {
                    let segs: Vec<&str> = cleaned.split('.').collect();
                    if segs.len() > strip_depth {
                        segs[strip_depth..].join(".")
                    } else if let Some(rf) = &method.request_field {
                        cleaned
                            .strip_prefix(&format!("{rf}."))
                            .unwrap_or(cleaned)
                            .to_string()
                    } else {
                        cleaned.to_string()
                    }
                } else {
                    cleaned.to_string()
                };
                if !field.is_empty() && !mask_fields.contains(&field) {
                    mask_fields.push(field);
                }
            };
            for field in map_patches.keys() {
                push_mask(field);
            }
            for field in list_patches.keys() {
                push_mask(field);
            }
            for field in &scalar_clears {
                push_mask(field);
            }
            for param in &active_params {
                let neg_arg = format!("no-{}", param.arg_name);
                let provided = !resolve_param_vals(param).is_empty() || args.has_flag(&neg_arg);
                if provided
                    && !param.api_field.is_empty()
                    && !param.api_field.starts_with("__")
                    && !method.query_params.iter().any(|q| q == &param.api_field)
                    && !method.path_params.iter().any(|p| p == &param.api_field)
                {
                    push_mask(&param.api_field);
                }
            }
            mask_fields.sort();
            // Collapse redundant child paths whenever an ancestor group path is also in the mask
            // (e.g. `documentation` + `documentation.externalUri` -> `documentation`, R25-S2-5).
            let collapsed: Vec<String> = mask_fields
                .iter()
                .filter(|f| {
                    !mask_fields.iter().any(|other| {
                        other.len() < f.len()
                            && f.starts_with(other.as_str())
                            && f.as_bytes()[other.len()] == b'.'
                    })
                })
                .cloned()
                .collect();
            let mask_str = collapsed.join(",");
            // Upstream `yaml_command_translator.py:1165-1174`: always send `updateMask` on PATCH
            // (even empty `updateMask=`) unless `update_disable_auto_field_mask` or already set.
            if is_query_mask {
                query_pairs.push((mask_path.clone(), mask_str));
            } else if !mask_str.is_empty() {
                insert_dotted_json(&mut body_root, mask_path, Value::String(mask_str));
            }
        }
    }

    // R29-S2-12: Honor `request.disable_pagination: true` (suppress wire `pageSize`/`maxResults`)
    // and cap `pageSize` to `min(limit, page_size)` when both `--page-size` and `--limit` are set.
    if !spec.disable_pagination {
        if let Some(ps) = ctx.flags.page_size {
            let effective_ps = match ctx.flags.limit {
                Some(lim)
                    if ctx.flags.filter.is_none()
                        && ctx.flags.sort_by.is_empty()
                        && ctx.flags.flatten.is_empty() =>
                {
                    ps.min(lim)
                }
                _ => ps,
            };
            if method.query_params.iter().any(|q| q == "pageSize")
                && !query_pairs.iter().any(|(k, _)| k == "pageSize")
            {
                query_pairs.push(("pageSize".into(), effective_ps.to_string()));
            } else if api_name != "compute"
                && method.query_params.iter().any(|q| q == "maxResults")
                && !query_pairs.iter().any(|(k, _)| k == "maxResults")
            {
                query_pairs.push(("maxResults".into(), effective_ps.to_string()));
            }
        }
        if let Some(lim) = ctx.flags.limit
            && ctx.flags.filter.is_none()
            && ctx.flags.sort_by.is_empty()
            && ctx.flags.flatten.is_empty()
        {
            for (k, v) in &mut query_pairs {
                if (k == "pageSize" || k == "maxResults")
                    && let Ok(ps) = v.parse::<usize>()
                    && ps > lim
                {
                    *v = lim.to_string();
                }
            }
        }
    }

    let base = resolve_api_base_preserving_path(ctx, api_name, &default_base)?;
    let qrefs: Vec<(&str, &str)> = query_pairs
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let qs = build_query_string(&qrefs);
    let url = format!("{}?{}", join_declarative_url(&base, &resolved_path), qs);

    // Inject resource `name` into mutation body when requested by hook (`SetRunNameInBody`,
    // `add_name_to_payload`, or Compute `insert`), unless already explicitly set.
    if let Some(ref mode) = spec.body_name_mode
        && matches!(method.http_method.as_str(), "POST" | "PUT" | "PATCH")
    {
        let name_val = match mode.as_str() {
            "short" => args
                .positionals
                .first()
                .map(|p| p.rsplit('/').next().unwrap_or(p).to_string())
                .or_else(|| {
                    res_spec.as_ref().and_then(|rs| {
                        rs.attributes
                            .last()
                            .and_then(|a| {
                                lookup_path_var(&path_vars, &a.parameter_name)
                                    .or_else(|| lookup_path_var(&path_vars, &a.attribute_name))
                            })
                            .map(|s| s.rsplit('/').next().unwrap_or(s).to_string())
                    })
                }),
            "full" => {
                let trimmed = resolved_path.trim_start_matches('/');
                let rel_raw = if let Some((first, rest)) = trimmed.split_once('/')
                    && first.starts_with('v')
                    && first.len() >= 2
                    && first.as_bytes()[1].is_ascii_digit()
                {
                    rest
                } else {
                    trimmed
                };
                let rel = percent_decode_path(rel_raw);
                if !rel.is_empty() {
                    // On `create` methods, `resolved_path` is the parent collection endpoint
                    // (e.g. `.../processes/p1/runs`); append `/{leaf_id}` from the resource spec
                    // or positional ID to construct the full resource name.
                    let leaf_id: Option<String> = args
                        .positionals
                        .first()
                        .map(|s| s.rsplit('/').next().unwrap_or(s).to_string())
                        .or_else(|| {
                            res_spec.as_ref().and_then(|rs| {
                                rs.attributes
                                    .last()
                                    .and_then(|a| {
                                        lookup_path_var(&path_vars, &a.parameter_name).or_else(
                                            || lookup_path_var(&path_vars, &a.attribute_name),
                                        )
                                    })
                                    .map(|s| s.rsplit('/').next().unwrap_or(s).to_string())
                            })
                        });
                    if method.http_method == "POST"
                        && let Some(lid) = leaf_id
                        && !lid.is_empty()
                    {
                        Some(format!("{rel}/{lid}"))
                    } else {
                        Some(rel)
                    }
                } else {
                    None
                }
            }
            _ => None,
        };
        if let Some(nv) = name_val
            && !nv.is_empty()
        {
            let target_field = if let Some(rf) = &method.request_field {
                format!("{rf}.name")
            } else {
                "name".to_string()
            };
            if lookup_dotted_json(&body_root, &target_field).is_none()
                && lookup_dotted_json(&body_root, "name").is_none()
            {
                insert_dotted_json(&mut body_root, &target_field, Value::String(nv));
            }
        }
    }

    // R20-S2-4 + R21-S2-10: Declarative `IMPORT` uses preloaded `--source`, honors
    // `abort_if_equivalent` (two-way mutable equivalence, exit 0) and `create_if_not_exists`
    // (GET first -> 404 fallback to create_request, flowing into the shared LRO polling path).
    let mut import_fallback_resp: Option<gcloud_http::HttpResponse> = None;
    if let Some(import_map) = preloaded_import_obj {
        let import_val = Value::Object(import_map.clone());
        if spec.import_create_if_not_exists || spec.import_abort_if_equivalent {
            let get_url = format!("{}?alt=json", join_declarative_url(&base, &resolved_path));
            let get_resp = http.api_request(ctx, "GET", &get_url, Some(&token), None, None)?;
            if get_resp.status == 404 && spec.import_create_if_not_exists {
                let create_coll = spec
                    .import_create_collection
                    .as_deref()
                    .unwrap_or(effective_collection);
                let create_coll_rest = create_coll
                    .split_once('.')
                    .map(|(_, r)| r)
                    .unwrap_or(create_coll);
                let create_m_name = spec.import_create_method.as_deref().unwrap_or("create");
                if let Some(cm) = find_method(&api, create_coll, create_coll_rest, create_m_name) {
                    let c_tpl = cm.flat_path.as_deref().unwrap_or(&cm.relative_path);
                    let c_rel =
                        substitute_path_template(ctx, c_tpl, &path_vars, args, res_spec.as_ref())?;
                    let mut c_q: Vec<(String, String)> = vec![("alt".into(), "json".into())];
                    if let Some(id_f) = spec.request_id_field.as_deref().or_else(|| {
                        res_spec
                            .as_ref()
                            .and_then(|r| r.request_id_field.as_deref())
                    }) && let Some(leaf_id) = res_spec
                        .as_ref()
                        .and_then(|r| r.attributes.last())
                        .and_then(|a| {
                            lookup_path_var(&path_vars, &a.parameter_name)
                                .or_else(|| lookup_path_var(&path_vars, &a.attribute_name))
                        })
                        .or_else(|| args.positionals.first().map(|s| s.as_str()))
                    {
                        c_q.push((
                            id_f.to_string(),
                            leaf_id.rsplit('/').next().unwrap_or(leaf_id).to_string(),
                        ));
                    }
                    let c_qrefs: Vec<(&str, &str)> =
                        c_q.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
                    let c_url = format!(
                        "{}?{}",
                        join_declarative_url(&base, &c_rel),
                        build_query_string(&c_qrefs)
                    );
                    let c_resp = http.api_request(
                        ctx,
                        &cm.http_method,
                        &c_url,
                        Some(&token),
                        Some(&import_val),
                        None,
                    )?;
                    import_fallback_resp = Some(c_resp);
                }
            } else if get_resp.is_success()
                && spec.import_abort_if_equivalent
                && let Ok(existing) = get_resp.json()
                && existing.as_object() == Some(&import_map)
            {
                let trimmed_rel = resolved_path.trim_start_matches('/');
                let rel_no_ver = if let Some((first, rest)) = trimmed_rel.split_once('/')
                    && first.starts_with('v')
                    && first.len() >= 2
                    && first.as_bytes()[1].is_ascii_digit()
                {
                    percent_decode_path(rest)
                } else {
                    percent_decode_path(trimmed_rel)
                };
                let res_label = if !rel_no_ver.is_empty() {
                    rel_no_ver
                } else {
                    args.positionals
                        .first()
                        .cloned()
                        .unwrap_or_else(|| "resource".to_string())
                };
                if ctx.user_output_enabled() {
                    eprintln!("Request not sent for [{res_label}]: No changes detected.");
                }
                return Ok(String::new());
            } else if !get_resp.is_success() {
                // Upstream `yaml_command_translator.py:1685-1691`: propagate non-404 GET errors
                // (and 404 when `!import_create_if_not_exists`) instead of sending PATCH/PUT.
                return Err(format_api_error(&ctx.command_dot_path, &get_resp));
            }
        }
        if let Some(rf) = method.request_field.as_deref().filter(|f| !f.is_empty()) {
            body_root = Value::Object(Map::new());
            insert_dotted_json(&mut body_root, rf, import_val);
        } else {
            body_root = import_val;
        }
    }

    let body_to_send = if matches!(method.http_method.as_str(), "POST" | "PUT" | "PATCH") {
        // Unwrap request_field if body_root contains it, preserving any sibling top-level keys
        if let Some(rf) = &method.request_field {
            if let Some(obj) = body_root.as_object() {
                if let Some(inner) = obj.get(rf) {
                    if obj.len() == 1 {
                        Some(inner.clone())
                    } else if let Some(inner_map) = inner.as_object() {
                        let mut merged = inner_map.clone();
                        for (k, v) in obj {
                            if k != rf {
                                merged.entry(k.clone()).or_insert_with(|| v.clone());
                            }
                        }
                        Some(Value::Object(merged))
                    } else {
                        Some(inner.clone())
                    }
                } else if !obj.is_empty() {
                    Some(body_root)
                } else {
                    Some(Value::Object(Map::new()))
                }
            } else {
                Some(Value::Object(Map::new()))
            }
        } else if body_root.as_object().is_some_and(|m| m.is_empty()) {
            None
        } else {
            Some(body_root)
        }
    } else {
        None
    };

    let has_server_filter_param = active_params.iter().any(|p| p.arg_name == "filter");
    let default_fmt = spec
        .track_output_formats
        .get(&active_track)
        .cloned()
        .or_else(|| spec.output_format.clone())
        .unwrap_or_else(|| {
            if matches!(spec.command_type.as_deref(), Some("CREATE" | "DELETE")) {
                "none".to_string()
            } else {
                "yaml".to_string()
            }
        });
    let disp = DisplayOptions {
        format: ctx.flags.format.clone(),
        default_format: default_fmt,
        filter: if has_server_filter_param {
            None
        } else {
            ctx.flags.filter.clone()
        },
        flatten: if !ctx.flags.flatten.is_empty() {
            ctx.flags.flatten.clone()
        } else {
            spec.output_flatten.clone()
        },
        sort_by: ctx.flags.sort_by.clone(),
        limit: ctx.flags.limit,
        page_size: ctx.flags.page_size,
        uri: ctx.flags.uri,
    };

    let extra_headers = if api_name == "compute" && api.version == "v1" {
        let mut h = indexmap::IndexMap::new();
        h.insert("X-Goog-Api-Version".to_string(), "2026-11-01".to_string());
        Some(h)
    } else {
        None
    };

    // Declarative `ADD_IAM_POLICY_BINDING` / `REMOVE_IAM_POLICY_BINDING`:
    // read-modify-write via `getIamPolicy` -> mutate bindings -> `setIamPolicy` (with 409 retry).
    if matches!(
        spec.command_type.as_deref(),
        Some("ADD_IAM_POLICY_BINDING" | "REMOVE_IAM_POLICY_BINDING")
    ) {
        let is_add = spec.command_type.as_deref() == Some("ADD_IAM_POLICY_BINDING");
        let member = args
            .flag("member")
            .ok_or_else(|| GcloudError::InvalidArgument {
                command: ctx.command_dot_path.clone(),
                flag: "--member".into(),
                message: "Must be specified.".into(),
            })?;
        let role = args
            .flag("role")
            .ok_or_else(|| GcloudError::InvalidArgument {
                command: ctx.command_dot_path.clone(),
                flag: "--role".into(),
                message: "Must be specified.".into(),
            })?;
        let cond_raw = args.flag("condition");
        let cond_file = args.flag("condition-from-file");
        let remove_all = !is_add && args.bool_flag("all");
        if cond_raw.is_some() && cond_file.is_some() {
            return Err(GcloudError::InvalidArgument {
                command: ctx.command_dot_path.clone(),
                flag: "--condition".into(),
                message: "At most one of --condition | --condition-from-file can be specified."
                    .into(),
            });
        }
        if remove_all && (cond_raw.is_some() || cond_file.is_some()) {
            return Err(GcloudError::InvalidArgument {
                command: ctx.command_dot_path.clone(),
                flag: "--all".into(),
                message:
                    "At most one of --all | --condition | --condition-from-file can be specified."
                        .into(),
            });
        }
        let cond_explicitly_specified = cond_raw.is_some() || cond_file.is_some();
        let condition: Option<Value> = preloaded_cond_obj.clone();
        let get_m =
            find_method(&api, effective_collection, coll_rest, "getIamPolicy").unwrap_or(method);
        let set_m = find_method(&api, effective_collection, coll_rest, "setIamPolicy").ok_or_else(
            || GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: format!(
                    "Method '{effective_collection}.setIamPolicy' not found in API {}/{}",
                    api.name, api.version
                ),
            },
        )?;
        let get_tpl = get_m.flat_path.as_deref().unwrap_or(&get_m.relative_path);
        let get_rel = substitute_path_template(ctx, get_tpl, &path_vars, args, res_spec.as_ref())?;
        let set_tpl = set_m.flat_path.as_deref().unwrap_or(&set_m.relative_path);
        let set_rel = substitute_path_template(ctx, set_tpl, &path_vars, args, res_spec.as_ref())?;
        // R19-S2-18 + R23-S2-2: Only pass `options.requestedPolicyVersion` when YAML specifies `iam.policy_version`.
        let eff_policy_ver = spec
            .track_iam_policy_versions
            .get(&active_track)
            .copied()
            .or(spec.iam_policy_version);
        let raw_ver_path = spec
            .iam_get_policy_version_path
            .as_deref()
            .unwrap_or("options.requestedPolicyVersion");
        let get_url = if get_m.http_method == "GET"
            && let Some(v) = eff_policy_ver
        {
            let wire_qname = resolve_iam_version_query_param(raw_ver_path, &get_m.query_params);
            format!(
                "{}?alt=json&{}={}",
                join_declarative_url(&base, &get_rel),
                wire_qname,
                v
            )
        } else {
            format!("{}?alt=json", join_declarative_url(&base, &get_rel))
        };
        let get_body = if get_m.http_method == "POST" {
            let mut gb = Value::Object(Map::new());
            if let Some(v) = eff_policy_ver {
                let body_path = get_m
                    .request_field
                    .as_deref()
                    .and_then(|rf| raw_ver_path.strip_prefix(&format!("{rf}.")))
                    .unwrap_or(raw_ver_path);
                insert_dotted_json(&mut gb, body_path, Value::Number(v.into()));
            }
            Some(gb)
        } else {
            None
        };
        let set_url = format!("{}?alt=json", join_declarative_url(&base, &set_rel));
        let cond_matches = |binding: &Value, target: Option<&Value>| -> bool {
            let bcond = binding.get("condition").filter(|c| !c.is_null());
            match (bcond, target) {
                (None, None) => true,
                (Some(a), Some(b)) => {
                    a.get("expression") == b.get("expression")
                        && a.get("title") == b.get("title")
                        && a.get("description")
                            .unwrap_or(&Value::String(String::new()))
                            == b.get("description")
                                .unwrap_or(&Value::String(String::new()))
                }
                _ => false,
            }
        };
        for attempt in 0..3 {
            let gresp = http.api_request(
                ctx,
                &get_m.http_method,
                &get_url,
                Some(&token),
                get_body.as_ref(),
                extra_headers.as_ref(),
            )?;
            if !gresp.is_success() {
                return Err(format_api_error(&ctx.command_dot_path, &gresp));
            }
            let mut policy = gresp.json()?;
            let obj = policy
                .as_object_mut()
                .ok_or_else(|| GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: "Unexpected non-object IAM policy response".into(),
                })?;
            let had_existing_conds =
                obj.get("bindings")
                    .and_then(|b| b.as_array())
                    .is_some_and(|arr| {
                        arr.iter()
                            .any(|b| b.get("condition").is_some_and(|c| !c.is_null()))
                    });
            // Upstream `iam_util.py:423-429, 639-648`: reject non-interactive mutations on
            // policies containing conditions unless `--condition` (incl. `None`),
            // `--condition-from-file`, or `--all` was explicitly specified.
            if had_existing_conds && !cond_explicitly_specified && !remove_all {
                let msg = if is_add {
                    "Adding a binding without specifying a condition to a policy containing conditions is prohibited in non-interactive mode. Run the command again with `--condition=None`"
                } else {
                    "Removing a binding without specifying a condition from a policy containing conditions is prohibited in non-interactive mode. Run the command again with `--condition=None` to remove a binding without condition or run command with `--all` to remove all bindings of the specified principal and role."
                };
                return Err(GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: msg.to_string(),
                });
            }
            if let Some(v) = eff_policy_ver {
                obj.insert("version".into(), Value::Number(v.into()));
            } else if condition.is_some() {
                obj.insert("version".into(), Value::Number(3.into()));
            }
            let bindings = obj
                .entry("bindings")
                .or_insert_with(|| Value::Array(Vec::new()))
                .as_array_mut()
                .ok_or_else(|| GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: "Unexpected non-array bindings in IAM policy".into(),
                })?;
            if is_add {
                let mut added = false;
                for b in bindings.iter_mut() {
                    if b.get("role").and_then(|r| r.as_str()) == Some(role)
                        && cond_matches(b, condition.as_ref())
                    {
                        if let Some(members) = b.as_object_mut().and_then(|bm| {
                            bm.entry("members")
                                .or_insert_with(|| Value::Array(Vec::new()))
                                .as_array_mut()
                        }) && !members.iter().any(|m| m.as_str() == Some(member))
                        {
                            members.push(Value::String(member.to_string()));
                        }
                        added = true;
                        break;
                    }
                }
                if !added {
                    let mut nb = Map::new();
                    nb.insert("role".into(), Value::String(role.to_string()));
                    nb.insert(
                        "members".into(),
                        Value::Array(vec![Value::String(member.to_string())]),
                    );
                    if let Some(ref c) = condition {
                        nb.insert("condition".into(), c.clone());
                    }
                    bindings.push(Value::Object(nb));
                }
            } else {
                let mut found = false;
                for b in bindings.iter_mut() {
                    if b.get("role").and_then(|r| r.as_str()) == Some(role)
                        && (remove_all || cond_matches(b, condition.as_ref()))
                        && let Some(members) = b.get_mut("members").and_then(|m| m.as_array_mut())
                    {
                        let before = members.len();
                        members.retain(|m| m.as_str() != Some(member));
                        if members.len() < before {
                            found = true;
                        }
                    }
                }
                bindings.retain(|b| {
                    b.get("members")
                        .and_then(|m| m.as_array())
                        .is_none_or(|a| !a.is_empty())
                });
                let bindings_empty = bindings.is_empty();
                if !found {
                    return Err(GcloudError::CommandError {
                        command: ctx.command_dot_path.clone(),
                        message: "Policy binding with the specified role, member, and/or condition not found!".into(),
                    });
                }
                if bindings_empty {
                    obj.remove("bindings");
                }
            }
            let set_body = if let Some(ref p) = spec.iam_set_policy_request_path {
                let trimmed = set_m
                    .request_field
                    .as_deref()
                    .and_then(|rf| {
                        if p == rf {
                            Some("")
                        } else {
                            p.strip_prefix(&format!("{rf}."))
                        }
                    })
                    .unwrap_or(p.as_str());
                let field_path = if trimmed.is_empty() {
                    "policy".to_string()
                } else if trimmed.ends_with(".policy") || trimmed == "policy" {
                    trimmed.to_string()
                } else {
                    format!("{trimmed}.policy")
                };
                let mut root = Value::Object(Map::new());
                insert_dotted_json(&mut root, &field_path, policy);
                root
            } else {
                serde_json::json!({ "policy": policy })
            };
            let sresp = http.api_request(
                ctx,
                &set_m.http_method,
                &set_url,
                Some(&token),
                Some(&set_body),
                extra_headers.as_ref(),
            )?;
            if sresp.status == 409 && attempt < 2 {
                continue;
            }
            if !sresp.is_success() {
                return Err(format_api_error(&ctx.command_dot_path, &sresp));
            }
            let out_json = sresp.json()?;
            if ctx.user_output_enabled() {
                let kind = declarative_display_kind(res_spec.as_ref(), effective_collection);
                let rname =
                    declarative_display_name(args, &path_vars, res_spec.as_ref(), &out_json);
                if !rname.is_empty() {
                    if kind.is_empty() {
                        eprintln!("Updated IAM policy for [{rname}].");
                    } else {
                        eprintln!("Updated IAM policy for {kind} [{rname}].");
                    }
                }
            }
            return Ok(format_single(&out_json, &disp));
        }
    }

    if is_list_cmd {
        // Full `nextPageToken` pagination loop for declarative list commands (with cycle/page guard)
        const MAX_LIST_PAGES: usize = 10_000;
        let mut all_items = Vec::new();
        let mut page_token: Option<String> = None;
        let mut seen_tokens: std::collections::HashSet<String> = std::collections::HashSet::new();
        let post_body_page_token =
            method.http_method == "POST" && !method.query_params.iter().any(|q| q == "pageToken");
        for _page in 0..MAX_LIST_PAGES {
            let mut page_q = query_pairs.clone();
            let mut page_body = body_to_send.clone();
            // Upstream `list_pager.py:YieldFromList`: clamp wire `pageSize`/`maxResults` to
            // `min(page_size, limit - fetched)` when no client-side filter/sort/flatten is active.
            if let Some(lim) = ctx.flags.limit
                && disp.filter.is_none()
                && disp.sort_by.is_empty()
                && disp.flatten.is_empty()
            {
                let remaining = lim.saturating_sub(all_items.len());
                if remaining == 0 {
                    break;
                }
                for (k, v) in &mut page_q {
                    if (k == "pageSize" || k == "maxResults")
                        && let Ok(ps) = v.parse::<usize>()
                        && ps > remaining
                    {
                        *v = remaining.to_string();
                    }
                }
            }
            if let Some(ref pt) = page_token {
                if post_body_page_token {
                    let obj = page_body
                        .get_or_insert_with(|| Value::Object(Map::new()))
                        .as_object_mut();
                    if let Some(map) = obj {
                        map.insert("pageToken".into(), Value::String(pt.clone()));
                    }
                } else {
                    page_q.push(("pageToken".into(), pt.clone()));
                }
            }
            let qrefs: Vec<(&str, &str)> = page_q
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect();
            let qs = build_query_string(&qrefs);
            let page_url = format!("{}?{}", join_declarative_url(&base, &resolved_path), qs);
            let resp = http.api_request(
                ctx,
                &method.http_method,
                &page_url,
                Some(&token),
                page_body.as_ref(),
                extra_headers.as_ref(),
            )?;
            if !resp.is_success() {
                let user_out_enabled = ctx
                    .config
                    .get_property("core", "user_output_enabled", &ctx.flags)
                    .map(|v| {
                        !matches!(
                            v.trim().to_ascii_lowercase().as_str(),
                            "false" | "0" | "no" | "n" | "off"
                        )
                    })
                    .unwrap_or(true);
                if user_out_enabled
                    && ctx.flags.format.as_deref() == Some("json")
                    && all_items.is_empty()
                {
                    use std::io::Write;
                    let _ = std::io::stdout().write_all(b"[]\n");
                }
                return Err(format_api_error(&ctx.command_dot_path, &resp));
            }
            let json = resp.json()?;
            let extracted = if let Some(ref attr) = spec.response_result_attribute {
                lookup_dotted_json(&json, attr)
                    .cloned()
                    .map(|v| extract_list_items(&v))
                    .unwrap_or_default()
            } else {
                extract_list_items(&json)
            };
            all_items.extend(extracted);
            if let Some(lim) = ctx.flags.limit
                && ctx.flags.filter.is_none()
                && ctx.flags.flatten.is_empty()
                && ctx.flags.sort_by.is_empty()
                && all_items.len() >= lim
            {
                break;
            }
            if spec.disable_pagination {
                break;
            }
            if let Some(next) = json
                .get("nextPageToken")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
            {
                if !seen_tokens.insert(next.to_string()) {
                    break;
                }
                page_token = Some(next.to_string());
            } else {
                break;
            }
        }
        if ctx.flags.uri {
            let id_field = spec.response_id_field.as_deref().unwrap_or("name");
            let list_url_clean = join_declarative_url(&base, &resolved_path);
            let list_url_clean = list_url_clean.trim_end_matches('/');
            for item in &mut all_items {
                if let Some(obj) = item.as_object_mut()
                    && !obj.contains_key("selfLink")
                    && !obj.contains_key("uri")
                    && let Some(id_val) = obj
                        .get(id_field)
                        .or_else(|| obj.get("name"))
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                {
                    let uri = if id_val.starts_with("http://") || id_val.starts_with("https://") {
                        id_val.to_string()
                    } else if id_val.contains('/') {
                        let rel = id_val.trim_start_matches('/');
                        if rel.starts_with(&format!("{}/", api.version)) {
                            join_declarative_url(&base, rel)
                        } else {
                            join_declarative_url(&base, &format!("{}/{rel}", api.version))
                        }
                    } else {
                        format!("{list_url_clean}/{id_val}")
                    };
                    obj.insert("selfLink".to_string(), Value::String(uri));
                }
            }
        }
        Ok(format_list(all_items, &disp))
    } else {
        let resp = if let Some(fb) = import_fallback_resp {
            fb
        } else {
            http.api_request(
                ctx,
                &method.http_method,
                &url,
                Some(&token),
                body_to_send.as_ref(),
                extra_headers.as_ref(),
            )?
        };
        if !resp.is_success() {
            return Err(format_api_error(&ctx.command_dot_path, &resp));
        }
        let mut json = resp.json()?;
        // R19-S2-17: Inspect `response.error` embedded error payload on HTTP 200 responses.
        if let Some(ref err_field) = spec.response_error_field
            && let Some(err_val) = lookup_dotted_json(&json, err_field)
            && !err_val.is_null()
            && !err_val.as_object().is_some_and(|m| m.is_empty())
        {
            let code_key = spec.response_error_code_field.as_deref().unwrap_or("code");
            let msg_key = spec
                .response_error_message_field
                .as_deref()
                .unwrap_or("message");
            let code = lookup_dotted_json(err_val, code_key)
                .map(|v| match v {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                })
                .unwrap_or_default();
            let msg = lookup_dotted_json(err_val, msg_key)
                .and_then(|v| v.as_str())
                .unwrap_or("Unknown error");
            return Err(GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: format!("Code: [{code}] Message: [{msg}]"),
            });
        }
        // Poll Long-Running Operation (`async_collection` or `WAIT`) until `done: true` or
        // `status: "DONE"` (Compute/SQL operations) unless `--async` was set.
        let effective_async_coll = spec
            .track_async_collections
            .get(&active_track)
            .or(spec.async_collection.as_ref());
        let is_wait_cmd = spec.command_type.as_deref() == Some("WAIT");
        let sync_lro_polled =
            (effective_async_coll.is_some() || is_wait_cmd) && !args.bool_flag("async");
        if sync_lro_polled {
            let is_lro_done = |v: &Value| -> bool {
                v.get("done").and_then(|d| d.as_bool()) == Some(true)
                    || v.get("status")
                        .and_then(|s| s.as_str())
                        .is_some_and(|s| s.eq_ignore_ascii_case("DONE"))
            };
            let extract_lro_err = |v: &Value| -> Option<String> {
                if let Some(err_obj) = v.get("error").filter(|e| !e.is_null()) {
                    let msg = err_obj
                        .get("message")
                        .and_then(|m| m.as_str())
                        .or_else(|| {
                            err_obj
                                .get("errors")
                                .and_then(|e| e.as_array())
                                .and_then(|a| a.first())
                                .and_then(|f| f.get("message"))
                                .and_then(|m| m.as_str())
                        })
                        .unwrap_or("Operation failed");
                    return Some(msg.to_string());
                }
                None
            };
            let raw_op_target = json
                .get("selfLink")
                .and_then(|v| v.as_str())
                .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
                .or_else(|| {
                    json.get("name")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                })
                .map(|s| s.to_string());
            if !is_wait_cmd && ctx.user_output_enabled() {
                let rname = if spec.disable_resource_check {
                    String::new()
                } else {
                    declarative_display_name(args, &path_vars, res_spec.as_ref(), &json)
                };
                let action_verb = spec
                    .async_request_issued_message
                    .as_deref()
                    .map(|m| {
                        m.trim_end_matches(" for: [{__name__}]")
                            .trim_end_matches(" for: [{name}]")
                    })
                    .unwrap_or(match spec.command_type.as_deref() {
                        Some("CREATE") => "Create request issued",
                        Some("DELETE") => "Delete request issued",
                        Some("UPDATE") => "Request issued",
                        _ => "Request issued",
                    });
                if let Some(ref custom_msg) = spec.async_request_issued_message {
                    let rendered = custom_msg
                        .replace("{__name__}", &rname)
                        .replace("{name}", &rname);
                    eprintln!("{rendered}");
                } else if !rname.is_empty() {
                    eprintln!("{action_verb} for: [{rname}]");
                } else {
                    eprintln!("{action_verb}");
                }
            }
            if is_lro_done(&json) {
                if let Some(msg) = extract_lro_err(&json) {
                    return Err(GcloudError::CommandError {
                        command: ctx.command_dot_path.clone(),
                        message: msg,
                    });
                }
                if spec.async_extract_resource_result && !spec.disable_resource_check {
                    if let Some(fetched) = fetch_primary_resource_after_lro(
                        ctx,
                        &http,
                        &api,
                        effective_collection,
                        coll_rest,
                        &base,
                        &path_vars,
                        args,
                        res_spec.as_ref(),
                        &token,
                        extra_headers.as_ref(),
                    ) {
                        json = fetched;
                    } else if let Some(res_obj) = json.get("response").cloned() {
                        json = res_obj;
                    }
                } else if spec.async_extract_resource_result
                    && let Some(res_obj) = json.get("response").cloned()
                {
                    json = res_obj;
                }
                if let Some(ref attr) = spec.async_result_attribute
                    && let Some(sub) = lookup_dotted_json(&json, attr).cloned()
                {
                    json = sub;
                }
            } else if let Some(op_name) = raw_op_target {
                // R28-S2-8 + R29-S2-5: Resolve LRO poll URL via `async.collection` +
                // `async.api_version` + `async.method` + `api_endpoint_overrides`, parsing
                // `selfLink` into a relative operation path instead of rejecting `www.googleapis.com`
                // or ignoring `async.api_version`, and NEVER corrupting `zone`/`region` via
                // alphabetically-sorted `m.path_params.last()`.
                let poll_method_name = spec.async_method.as_deref().unwrap_or("get");
                let mut poll_http_method: String = if poll_method_name.eq_ignore_ascii_case("wait")
                {
                    "POST".to_string()
                } else {
                    "GET".to_string()
                };
                let op_display_name = json
                    .get("name")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&op_name)
                    .to_string();
                let parsed_rel_op: Option<String> =
                    if op_name.starts_with("http://") || op_name.starts_with("https://") {
                        strip_self_link_prefix(&op_name)
                    } else {
                        Some(op_name.trim_start_matches('/').to_string())
                    };
                let poll_url = if let Some(ref trimmed_op) = parsed_rel_op {
                    let coll_poll = if let Some(ac) = effective_async_coll
                        && let Some((ac_api_name, ac_rest)) = ac.split_once('.')
                    {
                        let ac_api = if ac_api_name == api.name && spec.async_api_version.is_none()
                        {
                            Some(api.clone())
                        } else {
                            registry.get_api(ac_api_name, spec.async_api_version.as_deref())
                        };
                        ac_api.and_then(|target_api| {
                            let m = find_method(&target_api, ac, ac_rest, poll_method_name)
                                .or_else(|| find_method(&target_api, ac, ac_rest, "get"))?;
                            let tpl = m.flat_path.as_deref().unwrap_or(&m.relative_path);
                            let ac_base = resolve_api_base_preserving_path(
                                ctx,
                                &target_api.name,
                                &target_api.base_url,
                            )
                            .ok()?;
                            let mut vars = path_vars.clone();
                            if trimmed_op.contains('/') {
                                let mut op_segs = BTreeMap::new();
                                extract_full_resource_segments(trimmed_op, &mut op_segs);
                                for (k, v) in op_segs {
                                    vars.insert(k, v);
                                }
                                let leaf_op = trimmed_op.rsplit('/').next().unwrap_or(trimmed_op);
                                for k in ["operation", "operationsId", "operationId"] {
                                    vars.insert(k.to_string(), leaf_op.to_string());
                                }
                                vars.insert("name".to_string(), trimmed_op.clone());
                            } else {
                                for k in ["operation", "operationsId", "operationId"] {
                                    vars.insert(k.to_string(), trimmed_op.clone());
                                }
                                // Find the last `{...}` placeholder in template order (never
                                // alphabetically-sorted `m.path_params.last()` which could be `zone`!).
                                if let Some(last_tpl_var) = last_template_placeholder(tpl)
                                    && !matches!(
                                        last_tpl_var,
                                        "project"
                                            | "projectsId"
                                            | "zone"
                                            | "zonesId"
                                            | "region"
                                            | "regionsId"
                                            | "location"
                                            | "locationsId"
                                    )
                                {
                                    vars.insert(last_tpl_var.to_string(), trimmed_op.clone());
                                }
                            }
                            let rendered_path =
                                substitute_path_template(ctx, tpl, &vars, args, None).ok()?;
                            Some((
                                m.http_method.clone(),
                                format!(
                                    "{}?alt=json",
                                    join_declarative_url(&ac_base, &rendered_path)
                                ),
                            ))
                        })
                    } else {
                        None
                    };
                    if let Some((hm, u)) = coll_poll {
                        poll_http_method = hm;
                        u
                    } else {
                        let safe_op = gcloud_http::encode_resource_path(trimmed_op)?;
                        let target_ver = spec.async_api_version.as_deref().unwrap_or(&api.version);
                        let ver_prefix = format!("{target_ver}/");
                        let mut poll_path = if safe_op.starts_with(&ver_prefix) {
                            safe_op
                        } else {
                            format!("{ver_prefix}{safe_op}")
                        };
                        if poll_method_name.eq_ignore_ascii_case("wait")
                            && !poll_path.ends_with("/wait")
                        {
                            poll_path.push_str("/wait");
                        }
                        format!("{}?alt=json", join_declarative_url(&base, &poll_path))
                    }
                } else {
                    let mut parsed =
                        validate_lro_poll_origin(&ctx.command_dot_path, &base, &op_name)?;
                    parsed.set_fragment(None);
                    if poll_method_name.eq_ignore_ascii_case("wait")
                        && !parsed.path().ends_with("/wait")
                    {
                        let new_path = format!("{}/wait", parsed.path().trim_end_matches('/'));
                        parsed.set_path(&new_path);
                    }
                    let has_alt = parsed.query_pairs().any(|(k, _)| k == "alt");
                    if !has_alt {
                        parsed.query_pairs_mut().append_pair("alt", "json");
                    }
                    parsed.to_string()
                };
                if ctx.user_output_enabled() {
                    eprint!("Waiting for operation [{op_display_name}] to complete...");
                }
                let mut completed = false;
                for attempt in 0..120u32 {
                    let wait_ms = if attempt < 5 { 500 } else { 2000 };
                    std::thread::sleep(std::time::Duration::from_millis(wait_ms));
                    let presp = http.api_request(
                        ctx,
                        &poll_http_method,
                        &poll_url,
                        Some(&token),
                        None,
                        extra_headers.as_ref(),
                    )?;
                    if !presp.is_success() {
                        if ctx.user_output_enabled() {
                            eprintln!("failed.");
                        }
                        return Err(format_api_error(&ctx.command_dot_path, &presp));
                    }
                    let pjson = presp.json()?;
                    if is_lro_done(&pjson) {
                        if let Some(msg) = extract_lro_err(&pjson) {
                            if ctx.user_output_enabled() {
                                eprintln!("failed.");
                            }
                            return Err(GcloudError::CommandError {
                                command: ctx.command_dot_path.clone(),
                                message: msg,
                            });
                        }
                        if ctx.user_output_enabled() {
                            eprintln!("done.");
                        }
                        if spec.async_extract_resource_result && !spec.disable_resource_check {
                            if let Some(fetched) = fetch_primary_resource_after_lro(
                                ctx,
                                &http,
                                &api,
                                effective_collection,
                                coll_rest,
                                &base,
                                &path_vars,
                                args,
                                res_spec.as_ref(),
                                &token,
                                extra_headers.as_ref(),
                            ) {
                                json = fetched;
                            } else if let Some(res_obj) = pjson.get("response").cloned() {
                                json = res_obj;
                            } else {
                                json = pjson;
                            }
                        } else if spec.async_extract_resource_result {
                            if let Some(res_obj) = pjson.get("response").cloned() {
                                json = res_obj;
                            } else {
                                json = pjson;
                            }
                        } else {
                            json = pjson;
                        }
                        if let Some(ref attr) = spec.async_result_attribute
                            && let Some(sub) = lookup_dotted_json(&json, attr).cloned()
                        {
                            json = sub;
                        }
                        completed = true;
                        break;
                    }
                }
                if !completed {
                    if ctx.user_output_enabled() {
                        eprintln!("failed.");
                    }
                    return Err(GcloudError::CommandError {
                        command: ctx.command_dot_path.clone(),
                        message: format!(
                            "Timed out waiting for operation [{op_display_name}] to complete."
                        ),
                    });
                }
            }
        }
        if let Some(ref attr) = spec.response_result_attribute
            && let Some(sub) = lookup_dotted_json(&json, attr).cloned()
        {
            json = sub;
        }
        // R25-S2-13: Declarative `EXPORT` strips output-only fields not listed in the schema.
        if spec.command_type.as_deref() == Some("EXPORT")
            && !spec.export_schema_fields.is_empty()
            && let Some(obj) = json.as_object_mut()
        {
            obj.retain(|k, _| spec.export_schema_fields.iter().any(|allowed| allowed == k));
        }
        // R19-S2-8 + R25-S2-15 + R26-S2-4: Emit LRO status to stderr on `--async`, then let
        // `format_single(&json, &disp)` render stdout (`none` -> empty for CREATE/DELETE,
        // Operation YAML for UPDATE/IMPORT/GENERIC).
        if effective_async_coll.is_some() && args.bool_flag("async") && ctx.user_output_enabled() {
            let res_name = if spec.disable_resource_check {
                String::new()
            } else {
                declarative_display_name(args, &path_vars, res_spec.as_ref(), &json)
            };
            if let Some(ref custom_msg) = spec.async_request_issued_message {
                let rendered = custom_msg
                    .replace("{__name__}", &res_name)
                    .replace("{name}", &res_name);
                eprintln!("{rendered}");
            } else {
                let action_verb = match spec.command_type.as_deref() {
                    Some("CREATE") => "Create request issued",
                    Some("DELETE") => "Delete request issued",
                    Some("UPDATE") => "Request issued",
                    _ => "Request issued",
                };
                if !res_name.is_empty() {
                    eprintln!("{action_verb} for: [{res_name}]");
                } else {
                    eprintln!("{action_verb}");
                }
            }
            if let Some(op_name) = json.get("name").and_then(|v| v.as_str()) {
                eprintln!("Check operation [{op_name}] for status.");
            }
            // Upstream `UpdateCommandGenerator` (`yaml_command_translator.py:1183-1191`) still
            // emits `Updated <kind> [<name>].` even when `--async` is set.
            if spec.command_type.as_deref() == Some("UPDATE") && !res_name.is_empty() {
                let kind = spec.display_resource_type.clone().unwrap_or_else(|| {
                    declarative_display_kind(res_spec.as_ref(), effective_collection)
                });
                if kind.is_empty() {
                    eprintln!("Updated [{res_name}].");
                } else {
                    eprintln!("Updated {kind} [{res_name}].");
                }
            }
        } else if ctx.user_output_enabled() {
            // R28-S2-14 + R29-S2-14: Emit standard Calliope lifecycle notices on stderr.
            let kind = spec.display_resource_type.clone().unwrap_or_else(|| {
                declarative_display_kind(res_spec.as_ref(), effective_collection)
            });
            let rname = declarative_display_name(args, &path_vars, res_spec.as_ref(), &json);
            if !rname.is_empty() {
                match spec.command_type.as_deref() {
                    Some("CREATE") => {
                        if kind.is_empty() {
                            eprintln!("Created [{rname}].");
                        } else {
                            eprintln!("Created {kind} [{rname}].");
                        }
                    }
                    Some("DELETE") => {
                        if kind.is_empty() {
                            eprintln!("Deleted [{rname}].");
                        } else {
                            eprintln!("Deleted {kind} [{rname}].");
                        }
                    }
                    Some("UPDATE") => {
                        if kind.is_empty() {
                            eprintln!("Updated [{rname}].");
                        } else {
                            eprintln!("Updated {kind} [{rname}].");
                        }
                    }
                    Some("SET_IAM_POLICY") => {
                        if kind.is_empty() {
                            eprintln!("Updated IAM policy for [{rname}].");
                        } else {
                            eprintln!("Updated IAM policy for {kind} [{rname}].");
                        }
                    }
                    _ => {}
                }
            }
        }
        // R19-S2-9 + R26-S2-15: Declarative `EXPORT` always serializes strictly as YAML
        // (ignoring `--format`) for both `--destination` and stdout.
        if spec.command_type.as_deref() == Some("EXPORT") {
            let yaml_disp = DisplayOptions {
                format: Some("yaml".to_string()),
                default_format: "yaml".to_string(),
                ..Default::default()
            };
            let rendered = format_single(&json, &yaml_disp);
            if let Some(dest_path) = args.flag("destination").filter(|s| *s != "-") {
                std::fs::write(dest_path, &rendered).map_err(|e| GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: format!("Unable to write destination file [{dest_path}]: {e}"),
                })?;
                return Ok(String::new());
            }
            return Ok(rendered);
        }
        let rendered = format_single(&json, &disp);
        Ok(rendered)
    }
}

fn validate_lro_poll_origin(command: &str, base: &str, op_url: &str) -> Result<url::Url> {
    let base_parsed = url::Url::parse(base).map_err(|e| GcloudError::CommandError {
        command: command.to_string(),
        message: format!("Invalid API base URL '{base}': {e}"),
    })?;
    let op_parsed = url::Url::parse(op_url).map_err(|e| GcloudError::CommandError {
        command: command.to_string(),
        message: format!("Invalid LRO poll URL '{op_url}': {e}"),
    })?;
    if !op_parsed.username().is_empty() || op_parsed.password().is_some() {
        return Err(GcloudError::CommandError {
            command: command.to_string(),
            message: format!(
                "Refusing to poll LRO URL containing embedded credentials: '{op_url}'"
            ),
        });
    }
    let same_origin = base_parsed.scheme() == op_parsed.scheme()
        && base_parsed.host_str() == op_parsed.host_str()
        && base_parsed.port_or_known_default() == op_parsed.port_or_known_default();
    if !same_origin {
        return Err(GcloudError::CommandError {
            command: command.to_string(),
            message: format!(
                "Refusing to poll cross-origin or scheme-mismatched operation URL '{op_url}' (expected origin of '{base}')."
            ),
        });
    }
    Ok(op_parsed)
}

fn join_declarative_url(base: &str, path: &str) -> String {
    let base_slash = if base.ends_with('/') {
        base.to_string()
    } else {
        format!("{base}/")
    };
    let rel = path.trim_start_matches('/');
    if let Some(scheme_end) = base_slash.find("://") {
        let after_scheme = &base_slash[scheme_end + 3..];
        if let Some(slash_idx) = after_scheme.find('/') {
            let base_path = after_scheme[slash_idx + 1..].trim_start_matches('/');
            if !base_path.is_empty() {
                if let Some(stripped) = rel.strip_prefix(base_path) {
                    return format!("{base_slash}{stripped}");
                }
                // Also deduplicate trailing version segment (e.g. base `.../prefix/v1/` + rel `v1/...`)
                let last_seg = base_path
                    .trim_end_matches('/')
                    .rsplit('/')
                    .next()
                    .unwrap_or("");
                if !last_seg.is_empty()
                    && let Some(stripped) = rel.strip_prefix(&format!("{last_seg}/"))
                {
                    return format!("{base_slash}{stripped}");
                }
            }
        }
    }
    format!("{base_slash}{rel}")
}

fn find_method<'a>(
    api: &'a gcloud_registry::ApiSpec,
    full_collection: &str,
    coll_rest: &str,
    method: &str,
) -> Option<&'a MethodSpec> {
    let exact = format!("{full_collection}.{method}");
    if let Some(m) = api.methods.get(&exact) {
        return Some(m);
    }
    let alt = format!("{}.{coll_rest}.{method}", api.name);
    if let Some(m) = api.methods.get(&alt) {
        return Some(m);
    }
    let suffix = format!(".{method}");
    api.methods
        .values()
        .find(|m| m.method_id.ends_with(&suffix) && m.method_id.contains(coll_rest))
}

/// Parse `pattern=<regex>,description=<desc>` from YAML `arg_parsers:RegexpValidator:...`,
/// tolerating arbitrary whitespace/newlines around `,` (e.g. multi-line `type: |` YAML blocks).
fn parse_regexp_validator_spec(spec: &str) -> Option<(String, String)> {
    let rest = spec.trim();
    let normalize_desc = |d: &str| -> String { d.split_whitespace().collect::<Vec<_>>().join(" ") };
    if let Some(after_pat) = rest.strip_prefix("pattern=") {
        if let Ok(re) = regex::Regex::new(r",\s*description=")
            && let Some(m) = re.find(after_pat)
        {
            let pat = after_pat[..m.start()].trim().to_string();
            let desc = normalize_desc(&after_pat[m.end()..]);
            return Some((pat, desc));
        }
        return Some((after_pat.trim().to_string(), "Invalid value.".to_string()));
    }
    if let Some(after_desc) = rest.strip_prefix("description=")
        && let Ok(re) = regex::Regex::new(r",\s*pattern=")
        && let Some(m) = re.find(after_desc)
    {
        let desc = normalize_desc(&after_desc[..m.start()]);
        let pat = after_desc[m.end()..].trim().to_string();
        return Some((pat, desc));
    }
    None
}

/// R27-S2-9: English pluralization to `*Id` path placeholders (`repository` -> `repositoriesId`,
/// `address` -> `addressesId`, `batch` -> `batchesId`, etc.).
fn english_plural_id(camel: &str) -> Option<String> {
    let bytes = camel.as_bytes();
    if bytes.len() >= 2
        && bytes[bytes.len() - 1] == b'y'
        && !matches!(bytes[bytes.len() - 2], b'a' | b'e' | b'i' | b'o' | b'u')
    {
        return Some(format!("{}iesId", &camel[..camel.len() - 1]));
    }
    if camel.ends_with('s')
        || camel.ends_with("sh")
        || camel.ends_with("ch")
        || camel.ends_with('x')
        || camel.ends_with('z')
    {
        return Some(format!("{camel}esId"));
    }
    None
}

fn english_singularize_flag(var_name: &str) -> String {
    let base = var_name.strip_suffix("Id").unwrap_or(var_name);
    let sing = if let Some(stem) = base.strip_suffix("ies") {
        format!("{stem}y")
    } else if base.ends_with("ses")
        || base.ends_with("shes")
        || base.ends_with("ches")
        || base.ends_with("xes")
        || base.ends_with("zes")
    {
        base[..base.len() - 2].to_string()
    } else {
        base.strip_suffix('s').unwrap_or(base).to_string()
    };
    let mut kebab = String::new();
    for (idx, ch) in sing.chars().enumerate() {
        if ch == '_' {
            kebab.push('-');
        } else if ch.is_ascii_uppercase() {
            if idx > 0 {
                kebab.push('-');
            }
            kebab.push(ch.to_ascii_lowercase());
        } else {
            kebab.push(ch.to_ascii_lowercase());
        }
    }
    kebab
}

/// R27-S2-3: Parse an `ArgObject(allow_key_only=True, enable_file_upload=True)` map parameter
/// (`spec: [{api_field: key}, {api_field: value}]`), accepting inline JSON objects, YAML/JSON
/// file paths, `k=v` pairs, and key-only entries (`k` -> `k: ""`).
fn parse_arg_object_map_entries(
    command: &str,
    flag_name: &str,
    raw: &str,
) -> Result<Vec<(String, String)>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    if trimmed.starts_with('{') {
        let val: Value = serde_json::from_str(trimmed)
            .or_else(|_| serde_yaml_ng::from_str(trimmed))
            .map_err(|e| GcloudError::InvalidArgument {
                command: command.to_string(),
                flag: format!("--{flag_name}"),
                message: format!("Bad syntax for dict arg: [{raw}]: {e}"),
            })?;
        let Some(obj) = val.as_object() else {
            return Err(GcloudError::InvalidArgument {
                command: command.to_string(),
                flag: format!("--{flag_name}"),
                message: format!("Bad syntax for dict arg: [{raw}]."),
            });
        };
        return Ok(obj
            .iter()
            .map(|(k, v)| {
                let s = match v {
                    Value::String(s) => s.clone(),
                    Value::Null => String::new(),
                    other => other.to_string(),
                };
                (k.clone(), s)
            })
            .collect());
    }
    if !trimmed.contains('=')
        && (trimmed.ends_with(".json") || trimmed.ends_with(".yaml") || trimmed.ends_with(".yml"))
        && std::path::Path::new(trimmed).is_file()
    {
        let contents =
            std::fs::read_to_string(trimmed).map_err(|e| GcloudError::InvalidArgument {
                command: command.to_string(),
                flag: format!("--{flag_name}"),
                message: format!("Unable to read file [{trimmed}]: {e}"),
            })?;
        let val: Value = serde_json::from_str(&contents)
            .or_else(|_| serde_yaml_ng::from_str(&contents))
            .map_err(|e| GcloudError::InvalidArgument {
                command: command.to_string(),
                flag: format!("--{flag_name}"),
                message: format!("Failed to parse [{trimmed}]: {e}"),
            })?;
        let Some(obj) = val.as_object() else {
            return Err(GcloudError::InvalidArgument {
                command: command.to_string(),
                flag: format!("--{flag_name}"),
                message: format!("Expected mapping object in [{trimmed}]."),
            });
        };
        return Ok(obj
            .iter()
            .map(|(k, v)| {
                let s = match v {
                    Value::String(s) => s.clone(),
                    Value::Null => String::new(),
                    other => other.to_string(),
                };
                (k.clone(), s)
            })
            .collect());
    }
    let mut parts = split_gcloud_list_value(raw);
    if parts.len() > 1 && parts.last().is_some_and(|s| s.is_empty()) {
        parts.pop();
    }
    let mut out = Vec::new();
    for pair in parts {
        if pair.is_empty() {
            return Err(GcloudError::InvalidArgument {
                command: command.to_string(),
                flag: format!("--{flag_name}"),
                message: "Invalid flag value []".into(),
            });
        }
        match pair.split_once('=') {
            Some((k, v)) => {
                if k.trim().is_empty() {
                    return Err(GcloudError::InvalidArgument {
                        command: command.to_string(),
                        flag: format!("--{flag_name}"),
                        message: format!("Invalid flag value [{pair}]"),
                    });
                }
                out.push((k.trim().to_string(), v.to_string()));
            }
            None => {
                out.push((pair.trim().to_string(), String::new()));
            }
        }
    }
    Ok(out)
}

fn parse_dict_entries_raw(raw: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for pair in split_gcloud_list_value(raw) {
        if let Some((k, v)) = pair.split_once('=') {
            out.push((k.trim().to_string(), v.to_string()));
        }
    }
    out
}

/// R27-S2-4: Upstream `labels_util.IsValidLabelKey` & `IsValidLabelValue` pre-auth validation.
fn validate_gcp_label_kv(command: &str, flag_name: &str, key: &str, val: &str) -> Result<()> {
    let is_valid_char = |c: char| c == '-' || c == '_' || c.is_lowercase() || c.is_numeric();
    let key_ok = !key.is_empty()
        && key.chars().count() <= 63
        && key.chars().next().is_some_and(|c| c.is_lowercase())
        && key.chars().all(is_valid_char);
    if !key_ok {
        return Err(GcloudError::InvalidArgument {
            command: command.to_string(),
            flag: format!("--{flag_name}"),
            message: format!(
                "Bad value [{key}]: Only hyphens (-), underscores (_), lowercase characters, and numbers are allowed. Keys must start with a lowercase character. International characters are allowed. Key length must not exceed 63 characters."
            ),
        });
    }
    let val_ok = val.chars().count() <= 63 && val.chars().all(is_valid_char);
    if !val_ok {
        return Err(GcloudError::InvalidArgument {
            command: command.to_string(),
            flag: format!("--{flag_name}"),
            message: format!(
                "Bad value [{val}]: Only hyphens (-), underscores (_), lowercase characters, and numbers are allowed. International characters are allowed. Value length must not exceed 63 characters."
            ),
        });
    }
    Ok(())
}

fn validate_region_label(command: &str, flag: &str, val: &str) -> Result<()> {
    if val.is_empty()
        || val.len() > 63
        || !val
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        || val.starts_with('-')
        || val.ends_with('-')
    {
        return Err(GcloudError::InvalidArgument {
            command: command.to_string(),
            flag: flag.to_string(),
            message: format!("Invalid location/region value: '{val}'."),
        });
    }
    Ok(())
}

fn encode_path_segment_checked(s: &str) -> Result<String> {
    gcloud_http::validate_path_segment(s, "resource parameter")?;
    Ok(gcloud_http::encode_path_segment(s))
}

fn encode_reserved_path(s: &str) -> Result<String> {
    gcloud_http::encode_resource_path(s)
}

fn declarative_display_kind(res_spec: Option<&ResourceSpec>, collection: &str) -> String {
    if let Some(rs) = res_spec
        && !rs.name.is_empty()
    {
        return rs.name.clone();
    }
    let leaf = collection.rsplit('.').next().unwrap_or("");
    if leaf.is_empty() {
        return String::new();
    }
    english_singularize_flag(leaf)
}

fn declarative_display_name(
    args: &ParsedCmdArgs,
    path_vars: &BTreeMap<String, String>,
    res_spec: Option<&ResourceSpec>,
    json: &Value,
) -> String {
    if let Some(pos) = args.positionals.first().filter(|s| !s.is_empty()) {
        return pos.rsplit('/').next().unwrap_or(pos).to_string();
    }
    // R29-S2-14: Check `res_spec`'s leaf attribute in `path_vars` BEFORE `json["name"]`
    // so flag-based resources (e.g. `--database=(default)`) never leak the LRO op ID!
    if let Some(rs) = res_spec
        && let Some(leaf) = rs
            .leaf_attribute
            .as_deref()
            .and_then(|la| lookup_path_var(path_vars, la))
            .or_else(|| {
                rs.attributes.last().and_then(|a| {
                    lookup_path_var(path_vars, &a.parameter_name)
                        .or_else(|| lookup_path_var(path_vars, &a.attribute_name))
                })
            })
        && !leaf.is_empty()
    {
        return leaf.rsplit('/').next().unwrap_or(leaf).to_string();
    }
    for (k, v) in path_vars.iter().rev() {
        if !matches!(
            k.as_str(),
            "project"
                | "projectsId"
                | "location"
                | "locationsId"
                | "region"
                | "regionsId"
                | "zone"
                | "zonesId"
        ) && !v.is_empty()
        {
            return v.rsplit('/').next().unwrap_or(v).to_string();
        }
    }
    if let Some(n) = json
        .get("name")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    {
        return n.rsplit('/').next().unwrap_or(n).to_string();
    }
    String::new()
}

fn validate_dict_arg_value(command: &str, flag_name: &str, raw: &str) -> Result<()> {
    validate_dict_arg_value_opts(command, flag_name, raw, false)
}

fn validate_dict_arg_value_opts(
    command: &str,
    flag_name: &str,
    raw: &str,
    allow_key_only: bool,
) -> Result<()> {
    if raw.is_empty() {
        return Ok(());
    }
    let mut parts = split_gcloud_list_value(raw);
    if parts.len() > 1 && parts.last().is_some_and(|s| s.is_empty()) {
        parts.pop();
    }
    for pair in parts {
        if pair.is_empty() {
            return Err(GcloudError::InvalidArgument {
                command: command.to_string(),
                flag: format!("--{flag_name}"),
                message: "Invalid flag value []".into(),
            });
        }
        match pair.split_once('=') {
            None if allow_key_only => {}
            None => {
                return Err(GcloudError::InvalidArgument {
                    command: command.to_string(),
                    flag: format!("--{flag_name}"),
                    message: format!("Bad syntax for dict arg: [{pair}]."),
                });
            }
            Some((k, _)) if k.trim().is_empty() => {
                return Err(GcloudError::InvalidArgument {
                    command: command.to_string(),
                    flag: format!("--{flag_name}"),
                    message: format!("Invalid flag value [{pair}]"),
                });
            }
            Some(_) => {}
        }
    }
    Ok(())
}

fn split_gcloud_list_value(raw: &str) -> Vec<String> {
    if let Some(rest) = raw.strip_prefix('^')
        && let Some(end) = rest.find('^')
        && end > 0
    {
        let delim = &rest[..end];
        let body = &rest[end + 1..];
        return body.split(delim).map(|s| s.to_string()).collect();
    }
    raw.split(',').map(|s| s.to_string()).collect()
}

fn lookup_path_var<'a>(vars: &'a BTreeMap<String, String>, var_name: &str) -> Option<&'a str> {
    if let Some(v) = vars.get(var_name) {
        return Some(v.as_str());
    }
    vars.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(var_name))
        .map(|(_, v)| v.as_str())
}

fn substitute_path_template(
    ctx: &RuntimeContext,
    template: &str,
    vars: &BTreeMap<String, String>,
    args: &ParsedCmdArgs,
    res_spec: Option<&ResourceSpec>,
) -> Result<String> {
    let mut out = String::new();
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let close = after.find('}').unwrap_or(after.len());
        let expr = &after[..close];
        let is_reserved = expr.starts_with('+');
        let var_name = expr.trim_start_matches('+');
        let remaining_after = if close < after.len() {
            &after[close + 1..]
        } else {
            ""
        };
        let is_last_placeholder = !remaining_after.contains('{');
        if let Some(val) = lookup_path_var(vars, var_name).or_else(|| {
            // R29-S2-10: Match Discovery `{<collection>Id}` (e.g. `{servicesId}`) against
            // `res_spec.attributes` via singularized attribute name (e.g. `service` / `serviceName`).
            let sing = english_singularize_flag(var_name);
            res_spec.and_then(|rs| {
                rs.attributes
                    .iter()
                    .find(|a| {
                        a.attribute_name.eq_ignore_ascii_case(&sing)
                            || a.parameter_name.eq_ignore_ascii_case(&sing)
                            || a.parameter_name.eq_ignore_ascii_case(var_name)
                    })
                    .and_then(|a| {
                        lookup_path_var(vars, &a.parameter_name)
                            .or_else(|| lookup_path_var(vars, &a.attribute_name))
                    })
            })
        }) {
            if var_name == "association" {
                // `compute.hosts.list` uses optional multi-segment `{association}` (e.g. `""` or `"reservations/my-res"`)
                if !val.is_empty() {
                    out.push_str(&encode_reserved_path(val)?);
                }
            } else if is_reserved {
                out.push_str(&encode_reserved_path(val)?);
            } else {
                out.push_str(&encode_path_segment_checked(val)?);
            }
        } else if var_name == "parent" || var_name == "name" {
            // R29-S2-16: For `additional_arguments_hook` commands without `res_spec` whose
            // positional[0] is a parent resource or org/folder/project ID (e.g. `scc assets group 12345`),
            // bind positional[0] when `locationsId` is not present.
            if var_name == "parent"
                && res_spec.is_none()
                && lookup_path_var(vars, "locationsId").is_none()
                && let Some(pos0) = args.positionals.first().filter(|s| !s.is_empty())
            {
                let full_parent = if pos0.contains('/') {
                    pos0.to_string()
                } else {
                    format!("organizations/{pos0}")
                };
                out.push_str(&encode_reserved_path(&full_parent)?);
                rest = remaining_after;
                continue;
            }
            // Construct hierarchical resource path (e.g. projects/{projectsId}/locations/{locationsId}...)
            let proj = lookup_path_var(vars, "projectsId").unwrap_or("-");
            let loc = match lookup_path_var(vars, "locationsId") {
                Some(l) => l,
                None => {
                    return Err(GcloudError::InvalidArgument {
                        command: ctx.command_dot_path.clone(),
                        flag: "--location".into(),
                        message: "Must be specified.".into(),
                    });
                }
            };
            let enc_proj = encode_path_segment_checked(proj)?;
            let enc_loc = encode_path_segment_checked(loc)?;
            if var_name == "parent" {
                out.push_str(&format!("projects/{enc_proj}/locations/{enc_loc}"));
            } else if let Some(pos) = args.positionals.first() {
                if pos.contains('/') {
                    out.push_str(&encode_reserved_path(pos)?);
                } else {
                    let coll_leaf = res_spec
                        .map(|r| r.collection.rsplit('.').next().unwrap_or("resources"))
                        .unwrap_or("resources");
                    let enc_pos = encode_path_segment_checked(pos)?;
                    out.push_str(&format!(
                        "projects/{enc_proj}/locations/{enc_loc}/{coll_leaf}/{enc_pos}"
                    ));
                }
            } else {
                let flag_hint = res_spec
                    .and_then(|rs| {
                        rs.attributes
                            .last()
                            .map(|a| a.attribute_name.replace('_', "-"))
                    })
                    .unwrap_or_else(|| "name".to_string());
                return Err(GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: format!("--{flag_hint}"),
                    message: "Must be specified.".into(),
                });
            }
        } else if var_name == "resource" {
            // R17-S2-13 + R29-S2-10: Bind `{resource}` (and `{+resource}` on single-leaf
            // collections like `endpoints services *-iam-policy*`) from `res_spec` or positional[0].
            let leaf_val = res_spec
                .and_then(|rs| {
                    rs.leaf_attribute
                        .as_deref()
                        .and_then(|la| lookup_path_var(vars, la))
                        .or_else(|| {
                            rs.attributes.last().and_then(|a| {
                                lookup_path_var(vars, &a.parameter_name)
                                    .or_else(|| lookup_path_var(vars, &a.attribute_name))
                            })
                        })
                })
                .or_else(|| args.positionals.first().map(|s| s.as_str()));
            if let Some(rv) = leaf_val {
                if is_reserved {
                    out.push_str(&encode_reserved_path(rv)?);
                } else {
                    let leaf = rv.rsplit('/').next().unwrap_or(rv);
                    out.push_str(&encode_path_segment_checked(leaf)?);
                }
            } else {
                return Err(GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: "--resource".into(),
                    message: "Must be specified.".into(),
                });
            }
        } else if res_spec.is_none()
            && is_last_placeholder
            && matches!(var_name, "organization" | "organizationsId")
            && let Some(first_pos) = args.positionals.first().filter(|s| !s.is_empty())
        {
            // R29-S2-16: `additional_arguments_hook` commands like `scc assets group 12345`
            // accept a positional org ID directly.
            let org_id = first_pos
                .strip_prefix("organizations/")
                .unwrap_or(first_pos);
            out.push_str(&encode_path_segment_checked(org_id)?);
        } else if res_spec.is_none()
            && is_last_placeholder
            && !matches!(
                var_name,
                "location"
                    | "locationsId"
                    | "region"
                    | "regionsId"
                    | "zone"
                    | "zonesId"
                    | "project"
                    | "projectId"
                    | "projectsId"
                    | "organization"
                    | "organizationsId"
            )
            && let Some(first_pos) = args.positionals.first()
        {
            if is_reserved {
                out.push_str(&encode_reserved_path(first_pos)?);
            } else {
                out.push_str(&encode_path_segment_checked(first_pos)?);
            }
        } else {
            let flag_hint = res_spec
                .and_then(|rs| {
                    rs.attributes
                        .iter()
                        .find(|a| {
                            a.parameter_name.eq_ignore_ascii_case(var_name)
                                || a.attribute_name.eq_ignore_ascii_case(var_name)
                        })
                        .map(|a| a.attribute_name.replace('_', "-"))
                })
                .unwrap_or_else(|| english_singularize_flag(var_name));
            // Upstream raises `concepts.ResourceParseError` / `RequiredPropertyError` (exit 1)
            // when the `project` attribute is missing (not argparse exit 2).
            if matches!(var_name, "project" | "projectId" | "projectsId") || flag_hint == "project"
            {
                return Err(GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: "Failed to find attribute [project]. The attribute can be set with --project or `gcloud config set core/project`.".into(),
                });
            }
            return Err(GcloudError::InvalidArgument {
                command: ctx.command_dot_path.clone(),
                flag: format!("--{flag_hint}"),
                message: "Must be specified.".into(),
            });
        }
        rest = remaining_after;
    }
    out.push_str(rest);
    Ok(out)
}

fn apply_param(
    api_field: &str,
    value: &str,
    param_type: &str,
    method: &MethodSpec,
    query_pairs: &mut Vec<(String, String)>,
    body_root: &mut Value,
) {
    if api_field.is_empty() || method.path_params.iter().any(|p| p == api_field) {
        return;
    }
    if method.query_params.iter().any(|q| q == api_field) {
        let qval = if param_type == "bool" {
            if matches!(value.to_ascii_lowercase().as_str(), "true" | "1" | "yes") {
                "True".to_string()
            } else {
                "False".to_string()
            }
        } else {
            value.to_string()
        };
        query_pairs.push((api_field.to_string(), qval));
    } else {
        insert_dotted_json(body_root, api_field, parse_typed_value(value, param_type));
    }
}

fn is_file_contents_param(param_type: &str) -> bool {
    param_type.contains("FileContents")
        || param_type.contains("file_contents")
        || param_type == "file_type"
}

fn is_arg_json_param(param_type: &str) -> bool {
    param_type.eq_ignore_ascii_case("arg_json")
        || param_type.contains("ArgJson")
        || param_type == "json"
}

fn is_arg_object_param(param_type: &str) -> bool {
    param_type.eq_ignore_ascii_case("arg_object") || param_type.contains("ArgObject")
}

fn is_duration_param(param_type: &str) -> bool {
    param_type.contains("ParseDuration")
        || param_type.contains(":Duration")
        || param_type.eq_ignore_ascii_case("duration")
}

fn read_file_or_stdin(path: &str) -> std::io::Result<Vec<u8>> {
    if path == "-" {
        use std::io::Read;
        let mut buf = Vec::new();
        std::io::stdin().read_to_end(&mut buf)?;
        Ok(buf)
    } else {
        std::fs::read(path)
    }
}

fn format_protobuf_duration(secs: f64) -> String {
    if secs.fract() == 0.0 {
        format!("{}s", secs as i64)
    } else {
        let s = format!("{secs:.9}");
        let trimmed = s.trim_end_matches('0').trim_end_matches('.');
        format!("{trimmed}s")
    }
}

/// Recursive parser for gcloud `arg_object` values:
/// accepts `.json`/`.yaml` file paths, JSON/YAML objects/arrays, `^<delim>^` custom delimiters,
/// or gcloud `key=val,nested={a=1,b=[x,y]}` syntax.
fn parse_gcloud_arg_object(raw: &str, repeated: bool) -> std::result::Result<Value, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(if repeated {
            Value::Array(Vec::new())
        } else {
            Value::Object(Map::new())
        });
    }
    // Upstream `ArgObject._file_path_pattern = r'^\S*\.(yaml|json)$'`
    if !trimmed.chars().any(char::is_whitespace)
        && !trimmed.contains('=')
        && (trimmed.ends_with(".json") || trimmed.ends_with(".yaml") || trimmed.ends_with(".yml"))
    {
        let content = std::fs::read_to_string(trimmed)
            .map_err(|e| format!("Unable to read file [{trimmed}]: {e}"))?;
        let parsed: Value = serde_json::from_str(&content)
            .or_else(|_| serde_yaml_ng::from_str(&content))
            .map_err(|e| format!("Failed to parse file [{trimmed}]: {e}"))?;
        return Ok(parsed);
    }
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
            return Ok(v);
        }
        // Try gcloud brace syntax `{k=v,...}` or `[{k=v},...]`, then YAML flow syntax `{k: v}`.
        match parse_gcloud_obj_expr(trimmed) {
            Ok(parsed) => return Ok(parsed),
            Err(err) => {
                if let Some(yaml_v) = try_parse_yaml_flow_object(trimmed) {
                    return Ok(yaml_v);
                }
                return Err(err);
            }
        }
    }
    let (delim, body) = if let Some(rest) = trimmed.strip_prefix('^')
        && let Some(end) = rest.find('^')
        && end > 0
    {
        (&rest[..end], &rest[end + 1..])
    } else {
        (",", trimmed)
    };
    let parts = split_top_level_str(body, delim);
    let mut obj = Map::new();
    for part in parts {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        let Some(eq_idx) = find_top_level_char(p, '=') else {
            return Err(format!("Invalid object value '{raw}': expected key=value."));
        };
        let k = p[..eq_idx].trim();
        let v_str = p[eq_idx + 1..].trim();
        if k.is_empty() {
            return Err(format!("Invalid object value '{raw}': empty key."));
        }
        let v = parse_gcloud_obj_expr(v_str)?;
        obj.insert(k.to_string(), v);
    }
    if obj.is_empty() {
        return Err(format!("Invalid object value '{raw}'."));
    }
    let val = Value::Object(obj);
    if repeated {
        Ok(Value::Array(vec![val]))
    } else {
        Ok(val)
    }
}

fn split_top_level_str(s: &str, delim: &str) -> Vec<String> {
    if delim.len() == 1
        && let Some(dc) = delim.chars().next()
    {
        return split_top_level(s, dc);
    }
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut depth_brace = 0usize;
    let mut depth_brack = 0usize;
    let mut quote: Option<char> = None;
    let mut escape = false;
    let bytes = s.as_bytes();
    let mut idx = 0usize;
    while idx < bytes.len() {
        let rest = &s[idx..];
        if quote.is_none()
            && depth_brace == 0
            && depth_brack == 0
            && !delim.is_empty()
            && rest.starts_with(delim)
        {
            out.push(std::mem::take(&mut cur));
            idx += delim.len();
            continue;
        }
        let ch = rest.chars().next().unwrap();
        idx += ch.len_utf8();
        if escape {
            cur.push(ch);
            escape = false;
            continue;
        }
        if let Some(q) = quote {
            cur.push(ch);
            if ch == '\\' && q == '"' {
                escape = true;
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => {
                quote = Some(ch);
                cur.push(ch);
            }
            '{' => {
                depth_brace += 1;
                cur.push(ch);
            }
            '}' => {
                depth_brace = depth_brace.saturating_sub(1);
                cur.push(ch);
            }
            '[' => {
                depth_brack += 1;
                cur.push(ch);
            }
            ']' => {
                depth_brack = depth_brack.saturating_sub(1);
                cur.push(ch);
            }
            _ => cur.push(ch),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn try_parse_yaml_flow_object(s: &str) -> Option<Value> {
    if !s.contains(':') {
        return None;
    }
    let val = serde_yaml_ng::from_str::<Value>(s).ok()?;
    if matches!(val, Value::Object(_) | Value::Array(_)) {
        Some(val)
    } else {
        None
    }
}

fn parse_gcloud_obj_expr(raw: &str) -> std::result::Result<Value, String> {
    let s = raw.trim();
    if s.is_empty() {
        return Ok(Value::String(String::new()));
    }
    if s.starts_with('{') {
        if !s.ends_with('}') {
            return Err(format!("Unclosed '{{' in '{s}'."));
        }
        if let Ok(v) = serde_json::from_str::<Value>(s) {
            return Ok(v);
        }
        let inner = s[1..s.len() - 1].trim();
        let mut obj = Map::new();
        if !inner.is_empty() {
            for part in split_top_level(inner, ',') {
                let p = part.trim();
                if p.is_empty() {
                    continue;
                }
                let Some(eq_idx) = find_top_level_char(p, '=') else {
                    if let Some(yv) = try_parse_yaml_flow_object(s) {
                        return Ok(yv);
                    }
                    return Err(format!("Invalid object entry '{p}': expected key=value."));
                };
                let k = p[..eq_idx].trim();
                let v = parse_gcloud_obj_expr(p[eq_idx + 1..].trim())?;
                obj.insert(k.to_string(), v);
            }
        }
        return Ok(Value::Object(obj));
    }
    if s.starts_with('[') {
        if !s.ends_with(']') {
            return Err(format!("Unclosed '[' in '{s}'."));
        }
        if let Ok(v) = serde_json::from_str::<Value>(s) {
            return Ok(v);
        }
        let inner = s[1..s.len() - 1].trim();
        let mut arr = Vec::new();
        if !inner.is_empty() {
            for part in split_top_level(inner, ',') {
                let p = part.trim();
                if !p.is_empty() {
                    match parse_gcloud_obj_expr(p) {
                        Ok(v) => arr.push(v),
                        Err(e) => {
                            if let Some(yv) = try_parse_yaml_flow_object(s) {
                                return Ok(yv);
                            }
                            return Err(e);
                        }
                    }
                }
            }
        }
        return Ok(Value::Array(arr));
    }
    if (s.starts_with('"') && s.ends_with('"') && s.len() >= 2)
        || (s.starts_with('\'') && s.ends_with('\'') && s.len() >= 2)
    {
        return Ok(Value::String(s[1..s.len() - 1].to_string()));
    }
    match s {
        "true" | "True" => Ok(Value::Bool(true)),
        "false" | "False" => Ok(Value::Bool(false)),
        "null" | "None" => Ok(Value::Null),
        _ => {
            if let Ok(n) = s.parse::<i64>() {
                Ok(Value::Number(n.into()))
            } else if let Ok(f) = s.parse::<f64>()
                && f.is_finite()
                && let Some(num) = serde_json::Number::from_f64(f)
            {
                Ok(Value::Number(num))
            } else {
                Ok(Value::String(s.to_string()))
            }
        }
    }
}

fn split_top_level(s: &str, delim: char) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut depth_brace = 0usize;
    let mut depth_brack = 0usize;
    let mut quote: Option<char> = None;
    let mut escape = false;
    for ch in s.chars() {
        if escape {
            cur.push(ch);
            escape = false;
            continue;
        }
        if let Some(q) = quote {
            cur.push(ch);
            if ch == '\\' && q == '"' {
                escape = true;
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => {
                quote = Some(ch);
                cur.push(ch);
            }
            '{' => {
                depth_brace += 1;
                cur.push(ch);
            }
            '}' => {
                depth_brace = depth_brace.saturating_sub(1);
                cur.push(ch);
            }
            '[' => {
                depth_brack += 1;
                cur.push(ch);
            }
            ']' => {
                depth_brack = depth_brack.saturating_sub(1);
                cur.push(ch);
            }
            c if c == delim && depth_brace == 0 && depth_brack == 0 => {
                out.push(std::mem::take(&mut cur));
            }
            _ => cur.push(ch),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn find_top_level_char(s: &str, target: char) -> Option<usize> {
    let mut depth_brace = 0usize;
    let mut depth_brack = 0usize;
    let mut quote: Option<char> = None;
    let mut escape = false;
    for (idx, ch) in s.char_indices() {
        if escape {
            escape = false;
            continue;
        }
        if let Some(q) = quote {
            if ch == '\\' && q == '"' {
                escape = true;
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '{' => depth_brace += 1,
            '}' => depth_brace = depth_brace.saturating_sub(1),
            '[' => depth_brack += 1,
            ']' => depth_brack = depth_brack.saturating_sub(1),
            c if c == target && depth_brace == 0 && depth_brack == 0 => return Some(idx),
            _ => {}
        }
    }
    None
}

fn remove_dotted_json(root: &mut Value, path: &str) {
    if let Some((parent_path, leaf_key)) = path.rsplit_once('.') {
        if let Some(obj) = parent_path
            .split('.')
            .try_fold(root, |node, seg| {
                node.as_object_mut().and_then(|m| m.get_mut(seg))
            })
            .and_then(|n| n.as_object_mut())
        {
            obj.remove(leaf_key);
        }
    } else if let Some(obj) = root.as_object_mut() {
        obj.remove(path);
    }
}

fn coerce_arg_object_single(
    sv: Value,
    field: &gcloud_registry::ArgObjectFieldSchema,
) -> std::result::Result<Value, String> {
    let preview = |v: &Value| match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    match field.kind.as_str() {
        "any" => Ok(sv),
        "str" => match sv {
            Value::String(s) => Ok(Value::String(s)),
            Value::Bool(b) => Ok(Value::String(if b { "true" } else { "false" }.to_string())),
            Value::Number(n) => Ok(Value::String(n.to_string())),
            Value::Null => Ok(Value::Null),
            other => Err(format!(
                "Invalid string value for '{}': '{}'",
                field.name,
                preview(&other)
            )),
        },
        "bool" => match sv {
            Value::Bool(b) => Ok(Value::Bool(b)),
            Value::String(ref s)
                if matches!(
                    s.trim().to_ascii_lowercase().as_str(),
                    "true" | "1" | "yes" | "on"
                ) =>
            {
                Ok(Value::Bool(true))
            }
            Value::String(ref s)
                if matches!(
                    s.trim().to_ascii_lowercase().as_str(),
                    "false" | "0" | "no" | "off"
                ) =>
            {
                Ok(Value::Bool(false))
            }
            Value::Number(ref n) if n.as_i64() == Some(1) => Ok(Value::Bool(true)),
            Value::Number(ref n) if n.as_i64() == Some(0) => Ok(Value::Bool(false)),
            other => Err(format!(
                "Invalid boolean value for '{}': '{}'",
                field.name,
                preview(&other)
            )),
        },
        "int32" => match sv {
            Value::Number(ref n) if n.as_i64().is_some_and(|v| i32::try_from(v).is_ok()) => Ok(sv),
            Value::String(ref s) => match gcloud_core::parse_py_int(s) {
                Some(n) if i32::try_from(n).is_ok() => Ok(Value::Number(n.into())),
                _ => Err(format!("Invalid int32 value for '{}': '{s}'", field.name)),
            },
            other => Err(format!(
                "Invalid int32 value for '{}': '{}'",
                field.name,
                preview(&other)
            )),
        },
        "int64" => match sv {
            Value::Number(ref n) if n.is_i64() || n.is_u64() => Ok(Value::String(n.to_string())),
            Value::String(ref s) => match gcloud_core::parse_py_int_str(s) {
                Some(cleaned) => Ok(Value::String(cleaned)),
                None => Err(format!("Invalid int64 value for '{}': '{s}'", field.name)),
            },
            other => Err(format!(
                "Invalid int64 value for '{}': '{}'",
                field.name,
                preview(&other)
            )),
        },
        "float" => match sv {
            Value::Number(n) => Ok(Value::Number(n)),
            Value::String(ref s) => s
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|f| f.is_finite())
                .and_then(serde_json::Number::from_f64)
                .map(Value::Number)
                .ok_or_else(|| format!("Invalid float value for '{}': '{s}'", field.name)),
            other => Err(format!(
                "Invalid float value for '{}': '{}'",
                field.name,
                preview(&other)
            )),
        },
        "enum" => {
            let s = match &sv {
                Value::String(s) => s.clone(),
                Value::Bool(b) => if *b { "true" } else { "false" }.to_string(),
                Value::Number(n) => n.to_string(),
                other => {
                    return Err(format!(
                        "Invalid choice '{}' for '{}'",
                        preview(other),
                        field.name
                    ));
                }
            };
            if field.choices.is_empty() {
                return Ok(Value::String(s));
            }
            let low = s.to_ascii_lowercase();
            let up = s.to_ascii_uppercase().replace('-', "_");
            if let Some(ev) = field.choices.get(&s).or_else(|| field.choices.get(&low)) {
                Ok(Value::String(ev.clone()))
            } else if let Some(ev) = field.choices.values().find(|ev| *ev == &s || *ev == &up) {
                Ok(Value::String(ev.clone()))
            } else {
                let allowed: Vec<&str> = field.choices.keys().map(|k| k.as_str()).collect();
                Err(format!(
                    "Invalid choice: {}. Valid choices are: [{}].",
                    s.to_ascii_lowercase().replace('_', "-"),
                    allowed.join(", ")
                ))
            }
        }
        "message" => {
            if !field.subfields.is_empty() {
                coerce_arg_object_with_schema(sv, &field.subfields)
            } else if matches!(sv, Value::Object(_) | Value::Null) {
                Ok(sv)
            } else {
                Err(format!(
                    "Expected object for '{}'; received: {}",
                    field.name,
                    preview(&sv)
                ))
            }
        }
        _ => Ok(sv),
    }
}

fn coerce_arg_object_with_schema(
    val: Value,
    schema: &[gcloud_registry::ArgObjectFieldSchema],
) -> std::result::Result<Value, String> {
    if schema.is_empty() {
        return Ok(val);
    }
    if schema.len() == 1 && schema[0].is_map_values {
        let Value::Object(map) = val else {
            return Err(format!("Expected object/map value; received: {val}"));
        };
        let mut out = Map::new();
        for (k, v) in map {
            let cv = coerce_arg_object_single(v, &schema[0])?;
            out.insert(k, cv);
        }
        return Ok(Value::Object(out));
    }
    let mut valid_keys: Vec<&str> = schema.iter().map(|f| f.name.as_str()).collect();
    valid_keys.sort();
    let Value::Object(map) = val else {
        let recv = match &val {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        return Err(format!(
            "valid keys are [{}]; received: {recv}",
            valid_keys.join(", ")
        ));
    };
    let mut out_val = Value::Object(Map::new());
    let mut seen_names: std::collections::HashSet<String> = std::collections::HashSet::new();
    for (k, v) in map {
        let Some(field) = schema
            .iter()
            .find(|f| f.name == k || (f.name.is_empty() && f.api_field == k))
        else {
            return Err(format!(
                "valid keys are [{}]; received: {k}",
                valid_keys.join(", ")
            ));
        };
        seen_names.insert(field.name.clone());
        let coerced = if field.repeated {
            let items = match v {
                Value::Array(arr) => arr,
                single => vec![single],
            };
            let mut arr_out = Vec::with_capacity(items.len());
            for item in items {
                arr_out.push(coerce_arg_object_single(item, field)?);
            }
            Value::Array(arr_out)
        } else {
            if matches!(v, Value::Array(_)) && field.kind != "any" {
                return Err(format!(
                    "Field '{}' is not repeated; received list: {v}",
                    field.name
                ));
            }
            coerce_arg_object_single(v, field)?
        };
        insert_dotted_json_raw(&mut out_val, &field.api_field, coerced, &[]);
    }
    for f in schema {
        if !seen_names.contains(&f.name) {
            if f.required {
                return Err(format!(
                    "Key [{}] required in dict arg but not provided",
                    f.name
                ));
            }
            if let Some(ref def) = f.default_value
                && let Ok(cv) = coerce_arg_object_single(Value::String(def.clone()), f)
            {
                insert_dotted_json_raw(&mut out_val, &f.api_field, cv, &[]);
            }
        }
    }
    Ok(out_val)
}

fn build_arg_dict_object(raw: &str, spec_fields: &[gcloud_registry::ArgDictSpecField]) -> Value {
    let mut obj = Value::Object(Map::new());
    for entry in split_gcloud_list_value(raw) {
        if let Some((k, v)) = entry.split_once('=') {
            let key_t = k.trim();
            if let Some(sf) = spec_fields.iter().find(|f| f.arg_name == key_t) {
                let convert_one = |raw_item: &str| -> Value {
                    let val_eff = if sf.param_type == "str" && sf.choices.is_empty() {
                        raw_item
                    } else {
                        raw_item.trim()
                    };
                    let mapped = if !sf.choices.is_empty() {
                        let low = val_eff.to_ascii_lowercase();
                        let up = val_eff.to_ascii_uppercase().replace('-', "_");
                        sf.choices
                            .get(val_eff)
                            .or_else(|| sf.choices.get(&low))
                            .cloned()
                            .or_else(|| {
                                sf.choices
                                    .values()
                                    .find(|ev| *ev == val_eff || *ev == &up)
                                    .cloned()
                            })
                            .unwrap_or_else(|| val_eff.to_string())
                    } else {
                        val_eff.to_string()
                    };
                    parse_typed_value(&mapped, &sf.param_type)
                };
                if sf.param_type.contains("PemCertificatesFilesList") {
                    let delim = if sf.param_type.contains("Semicolon") {
                        ';'
                    } else {
                        ','
                    };
                    if let Ok(certs) = expand_pem_cert_files_list("gcloud", key_t, &[v], delim) {
                        insert_dotted_json_raw(&mut obj, &sf.api_field, Value::Array(certs), &[]);
                        continue;
                    }
                }
                let val_out = if sf.repeated {
                    let d = sf.list_delim.unwrap_or(',');
                    let arr: Vec<Value> = v.split(d).map(convert_one).collect();
                    Value::Array(arr)
                } else {
                    convert_one(v)
                };
                insert_dotted_json_raw(&mut obj, &sf.api_field, val_out, &[]);
            } else {
                insert_dotted_json_raw(&mut obj, key_t, Value::String(v.to_string()), &[]);
            }
        }
    }
    obj
}

fn parse_typed_value(s: &str, param_type: &str) -> Value {
    match param_type {
        "int" | "int32" | "uint32" => gcloud_core::parse_py_int(s)
            .map(|n| Value::Number(n.into()))
            .unwrap_or_else(|| Value::String(s.to_string())),
        // Proto3 JSON encodes 64-bit integers (`int64`, `uint64`, `long`) as JSON strings
        "long" | "int64" | "uint64" => {
            Value::String(gcloud_core::parse_py_int_str(s).unwrap_or_else(|| s.to_string()))
        }
        "float" | "double" => s
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|f| f.is_finite())
            .and_then(serde_json::Number::from_f64)
            .map(Value::Number)
            .unwrap_or_else(|| Value::String(s.to_string())),
        "bool" => Value::Bool(matches!(
            s.trim().to_ascii_lowercase().as_str(),
            "true" | "1" | "yes"
        )),
        _ => Value::String(s.to_string()),
    }
}

std::thread_local! {
    static ACTIVE_REPEATED_MSG_PATHS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

struct RepeatedMsgPathsGuard(Vec<String>);

impl RepeatedMsgPathsGuard {
    fn enter(paths: &[String]) -> Self {
        let prev = ACTIVE_REPEATED_MSG_PATHS
            .with(|cell| std::mem::replace(&mut *cell.borrow_mut(), paths.to_vec()));
        Self(prev)
    }
}

impl Drop for RepeatedMsgPathsGuard {
    fn drop(&mut self) {
        ACTIVE_REPEATED_MSG_PATHS.with(|cell| {
            *cell.borrow_mut() = std::mem::take(&mut self.0);
        });
    }
}

fn extract_full_resource_segments(full_name: &str, path_vars: &mut BTreeMap<String, String>) {
    let segs: Vec<&str> = full_name.split('/').collect();
    let mut j = 0;
    while j + 1 < segs.len() {
        let coll_seg = segs[j];
        let id_seg = segs[j + 1];
        path_vars.insert(format!("{coll_seg}Id"), id_seg.to_string());
        if let Some(stem) = coll_seg.strip_suffix("ies") {
            let singular = format!("{stem}y");
            path_vars.insert(singular.clone(), id_seg.to_string());
            path_vars.insert(format!("{singular}Id"), id_seg.to_string());
        } else if let Some(stem) = coll_seg.strip_suffix("es")
            && (stem.ends_with("ss")
                || stem.ends_with("sh")
                || stem.ends_with("ch")
                || stem.ends_with('x'))
        {
            path_vars.insert(stem.to_string(), id_seg.to_string());
            path_vars.insert(format!("{stem}Id"), id_seg.to_string());
        } else if let Some(singular) = coll_seg.strip_suffix('s') {
            path_vars.insert(singular.to_string(), id_seg.to_string());
            path_vars.insert(format!("{singular}Id"), id_seg.to_string());
        }
        j += 2;
    }
}

fn insert_dotted_json(root: &mut Value, dotted: &str, val: Value) {
    ACTIVE_REPEATED_MSG_PATHS.with(|cell| {
        let rep = cell.borrow();
        insert_dotted_json_raw(root, dotted, val, &rep);
    });
}

fn insert_dotted_json_raw(root: &mut Value, dotted: &str, val: Value, repeated_paths: &[String]) {
    let parts: Vec<&str> = dotted.split('.').collect();
    let mut cur = root;
    let mut prefix = String::new();
    for &p in &parts[..parts.len() - 1] {
        if !prefix.is_empty() {
            prefix.push('.');
        }
        prefix.push_str(p);
        if !cur.is_object() {
            *cur = Value::Object(Map::new());
        }
        let is_rep = repeated_paths.iter().any(|rp| rp == &prefix);
        if is_rep {
            let entry = cur
                .as_object_mut()
                .unwrap()
                .entry(p.to_string())
                .or_insert_with(|| Value::Array(vec![Value::Object(Map::new())]));
            if !entry.is_array() {
                *entry = Value::Array(vec![Value::Object(Map::new())]);
            }
            let arr = entry.as_array_mut().unwrap();
            if arr.is_empty() {
                arr.push(Value::Object(Map::new()));
            }
            cur = &mut arr[0];
        } else {
            cur = cur
                .as_object_mut()
                .unwrap()
                .entry(p.to_string())
                .or_insert_with(|| Value::Object(Map::new()));
        }
    }
    if !cur.is_object() {
        *cur = Value::Object(Map::new());
    }
    if let Some(map) = cur.as_object_mut() {
        map.insert(parts[parts.len() - 1].to_string(), val);
    }
}

fn extract_list_items(json: &Value) -> Vec<Value> {
    if let Some(arr) = json.as_array() {
        return arr.clone();
    }
    if let Some(map) = json.as_object() {
        // Compute aggregatedList returns `{"items": {"zones/us-central1-a": {"storagePools": [...]}}}`
        if let Some(Value::Object(scope_map)) = map.get("items") {
            let mut flattened = Vec::new();
            for scope_val in scope_map.values() {
                if let Some(scope_obj) = scope_val.as_object() {
                    for (sk, sv) in scope_obj {
                        if sk != "warning"
                            && let Some(arr) = sv.as_array()
                        {
                            flattened.extend(arr.iter().cloned());
                        }
                    }
                }
            }
            return flattened;
        }
        for (k, v) in map {
            if !matches!(
                k.as_str(),
                "nextPageToken"
                    | "unreachable"
                    | "unreachables"
                    | "unreachableLocations"
                    | "unreachableInstancePartitions"
                    | "missingZones"
                    | "failedLocations"
                    | "warnings"
                    | "errors"
            ) && let Some(arr) = v.as_array()
            {
                return arr.clone();
            }
        }
    }
    vec![]
}

fn kebab_to_camel(s: &str) -> String {
    let mut out = String::new();
    let mut up = false;
    for ch in s.chars() {
        if ch == '-' || ch == '_' {
            up = true;
        } else if up {
            out.push(ch.to_ascii_uppercase());
            up = false;
        } else {
            out.push(ch);
        }
    }
    out
}

fn is_datetime_param(param_type: &str) -> bool {
    let p = param_type.to_ascii_lowercase();
    p == "datetime"
        || p == "timestamp"
        || p.ends_with(".datetime")
        || p.ends_with(":datetime")
        || p.contains("parsedatetime")
        || p.contains("datetime.parse")
        || p.contains("arg_parsers.datetime")
        || p.contains("arg_parsers:datetime")
}

fn parse_declarative_datetime(raw: &str) -> std::result::Result<String, String> {
    let s = raw.trim();
    if s.is_empty() {
        return Err("Failed to parse date/time value: empty string.".to_string());
    }
    // Normalize trailing ` UTC` / ` GMT` and colonless offsets (`+0530` -> `+05:30`) before RFC3339 parse
    let normalized_owned: String = if let Some(prefix) = s
        .strip_suffix(" UTC")
        .or_else(|| s.strip_suffix(" utc"))
        .or_else(|| s.strip_suffix(" GMT"))
        .or_else(|| s.strip_suffix(" gmt"))
    {
        format!("{}Z", prefix.trim_end())
    } else if s.len() >= 15 {
        let bytes = s.as_bytes();
        let n = bytes.len();
        if (bytes[n - 5] == b'+' || bytes[n - 5] == b'-')
            && bytes[n - 4..n].iter().all(|b| b.is_ascii_digit())
        {
            format!("{}:{}{}", &s[..n - 2], &s[n - 2..n - 1], &s[n - 1..])
        } else {
            s.to_string()
        }
    } else {
        s.to_string()
    };
    let s_norm = normalized_owned.as_str();
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(s_norm) {
        return Ok(dt.to_rfc3339_opts(
            chrono::SecondsFormat::Millis,
            dt.offset().local_minus_utc() == 0,
        ));
    }
    // Support YYYY-MM-DDTHH:MM:SS or YYYY-MM-DD HH:MM:SS (naive -> local TZ matching `times.ParseDateTime`)
    for fmt in [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(ndt) = chrono::NaiveDateTime::parse_from_str(s, fmt) {
            use chrono::TimeZone;
            if let Some(ldt) = chrono::Local.from_local_datetime(&ndt).earliest() {
                return Ok(ldt.to_rfc3339_opts(
                    chrono::SecondsFormat::Millis,
                    ldt.offset().local_minus_utc() == 0,
                ));
            }
            return Ok(ndt
                .and_utc()
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
        }
    }
    if let Ok(nd) = chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d")
        && let Some(ndt) = nd.and_hms_opt(0, 0, 0)
    {
        use chrono::TimeZone;
        if let Some(ldt) = chrono::Local.from_local_datetime(&ndt).earliest() {
            return Ok(ldt.to_rfc3339_opts(
                chrono::SecondsFormat::Millis,
                ldt.offset().local_minus_utc() == 0,
            ));
        }
        return Ok(ndt
            .and_utc()
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
    }
    // Relative ISO-8601 durations like `-P1D`, `P7D`, `+PT2H`, `-PT30M`
    let (sign, body) = if let Some(rest) = s.strip_prefix('-') {
        (-1i64, rest)
    } else if let Some(rest) = s.strip_prefix('+') {
        (1i64, rest)
    } else {
        (1i64, s)
    };
    if (body.starts_with('P') || body.starts_with('p'))
        && let Ok(secs) = gcloud_core::parse_duration_seconds(body, "s")
    {
        let delta_ms = (secs * 1000.0).round() as i64;
        let now = chrono::Utc::now();
        let target = now + chrono::Duration::milliseconds(sign * delta_ms);
        return Ok(target.to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true));
    }
    Err(format!("Unknown string format: {s}"))
}

fn resolve_iam_version_query_param(ver_path: &str, query_params: &[String]) -> String {
    // Upstream apitools maps Python attribute `options_requestedPolicyVersion` to wire query
    // parameter `options.requestedPolicyVersion` (dotted).
    let dotted = ver_path.replace('_', ".");
    if ver_path.contains('_') && !ver_path.contains('.') {
        return dotted;
    }
    if query_params.iter().any(|q| q == ver_path) {
        return ver_path.to_string();
    }
    if query_params.iter().any(|q| q == &dotted) {
        return dotted;
    }
    ver_path.to_string()
}

fn is_binary_size_param(param_type: &str) -> bool {
    let p = param_type.to_ascii_lowercase();
    p == "binary_size"
        || p == "binarysize"
        || p.ends_with(".binarysize")
        || p.ends_with(":binarysize")
        || p.contains("binarysize")
}

fn parse_binary_size_bytes(raw: &str) -> std::result::Result<u64, String> {
    let s = raw.trim();
    if s.is_empty() {
        return Err("Failed to parse binary size: empty value.".to_string());
    }
    let split_idx = s
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(s.len());
    let num_str = &s[..split_idx];
    let unit_str = s[split_idx..].trim();
    let num: f64 = num_str
        .parse()
        .map_err(|_| format!("Failed to parse binary size [{s}]."))?;
    if !num.is_finite() || num < 0.0 {
        return Err(format!("Invalid binary size [{s}]."));
    }
    // Upstream `arg_parsers.BinarySize` defaults unitless numbers to GiB (`default_unit='G'`)
    // and uses 1024-based units for KB/KiB, GB/GiB, TB/TiB, etc.
    let unit_up = unit_str.to_ascii_uppercase();
    let mult: f64 = match unit_up.as_str() {
        "B" => 1.0,
        "K" | "KB" | "KIB" => 1024.0,
        "M" | "MB" | "MIB" => 1024.0 * 1024.0,
        "" | "G" | "GB" | "GIB" => 1024.0 * 1024.0 * 1024.0,
        "T" | "TB" | "TIB" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        "P" | "PB" | "PIB" => 1024.0 * 1024.0 * 1024.0 * 1024.0 * 1024.0,
        _ => {
            return Err(format!(
                "Unit must be one of B, KB, MB, GB, TB, PB, KiB, MiB, GiB, TiB, PiB; got [{unit_str}]."
            ));
        }
    };
    Ok((num * mult).round() as u64)
}

fn strip_self_link_prefix(raw: &str) -> Option<String> {
    if !(raw.starts_with("http://") || raw.starts_with("https://")) {
        return None;
    }
    let parsed = url::Url::parse(raw).ok()?;
    let path = parsed.path().trim_start_matches('/');
    let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if segs.is_empty() {
        return None;
    }
    let is_ver = |s: &str| s.starts_with('v') && s.len() >= 2 && s.as_bytes()[1].is_ascii_digit();
    // Strip `<api>/<version>/` (e.g. `compute/v1/projects/...`) or `<version>/` (e.g. `v1/projects/...`)
    if segs.len() >= 3 && is_ver(segs[1]) {
        return Some(segs[2..].join("/"));
    }
    if segs.len() >= 2 && is_ver(segs[0]) {
        return Some(segs[1..].join("/"));
    }
    // Fallback: start from first well-known GCP top-level collection segment
    if let Some(idx) = segs.iter().position(|s| {
        matches!(
            *s,
            "projects" | "organizations" | "folders" | "billingAccounts" | "locations"
        )
    }) {
        return Some(segs[idx..].join("/"));
    }
    Some(path.to_string())
}

fn expand_secondary_resource_param(
    registry: &ShardedRegistryView<'_>,
    param: &gcloud_registry::DeclarativeParam,
    val: &str,
    path_vars: &BTreeMap<String, String>,
    args: &ParsedCmdArgs,
) -> String {
    let Some(ref sec_coll) = param.secondary_collection else {
        return val.to_string();
    };
    let wants_relative = param
        .secondary_resource_method_param
        .as_deref()
        .is_none_or(|mp| {
            mp.contains("relative_name") || mp.contains("RelativeName") || mp.is_empty()
        });
    if !wants_relative {
        return val.to_string();
    }
    if val.is_empty() {
        return val.to_string();
    }
    if val.contains('/') {
        if let Some(stripped) = strip_self_link_prefix(val) {
            return stripped;
        }
        return val.to_string();
    }
    // Look up the collection's canonical path template in the compiled registry
    // (checking both `api.collections` and `api.methods.<coll>.get`).
    let Some((api_name, coll_rest)) = sec_coll.split_once('.') else {
        return val.to_string();
    };
    let Some(api) = registry.get_api(api_name, None) else {
        return val.to_string();
    };
    let get_key = format!("{sec_coll}.get");
    let tpl_owned: Option<String> = api
        .collections
        .get(coll_rest)
        .or_else(|| api.collections.get(sec_coll))
        .map(|c| {
            c.flat_paths
                .get("")
                .or_else(|| c.flat_paths.values().next())
                .map(|s| s.as_str())
                .unwrap_or(&c.path)
                .to_string()
        })
        .or_else(|| {
            api.methods
                .get(&get_key)
                .or_else(|| {
                    let suffix = format!(".{coll_rest}.get");
                    api.methods
                        .values()
                        .find(|m| m.method_id.ends_with(&suffix))
                })
                .map(|m| {
                    m.flat_path
                        .as_deref()
                        .unwrap_or(&m.relative_path)
                        .to_string()
                })
        });
    let Some(tpl_str) = tpl_owned else {
        return val.to_string();
    };
    let tpl = tpl_str.as_str();
    // Strip leading version prefix like `v1/` or `v1beta1/`
    let clean_tpl = if let Some((first, rest)) = tpl.split_once('/')
        && first.starts_with('v')
        && first.len() >= 2
        && first.as_bytes()[1].is_ascii_digit()
    {
        rest
    } else {
        tpl
    };
    // Fill placeholders: check param-scoped override flags (e.g. `--<arg>-location`, `--key-ring`)
    // BEFORE falling back to primary resource `path_vars`.
    let mut out = String::new();
    let mut rest = clean_tpl;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else {
            return val.to_string();
        };
        let var_name = after[..close].trim_start_matches('+');
        let rem = &after[close + 1..];
        let is_last = !rem.contains('{');
        if is_last {
            out.push_str(val);
        } else {
            // Convert camelCase collection var (e.g. `keyRingsId` -> `key-ring`, `resourcePoliciesId` -> `resource-policy`)
            let base_camel = var_name.strip_suffix("Id").unwrap_or(var_name);
            let singular_owned: String;
            let singular_camel = if let Some(stem) = base_camel.strip_suffix("ies") {
                singular_owned = format!("{stem}y");
                singular_owned.as_str()
            } else if base_camel.ends_with("ses")
                || base_camel.ends_with("shes")
                || base_camel.ends_with("ches")
                || base_camel.ends_with("xes")
                || base_camel.ends_with("zes")
            {
                &base_camel[..base_camel.len() - 2]
            } else {
                base_camel.strip_suffix('s').unwrap_or(base_camel)
            };
            let kebab = to_kebab_case(singular_camel);
            let scoped_flag = format!("{}-{kebab}", param.arg_name);
            let resolved = args
                .flag(&scoped_flag)
                .or_else(|| args.flag(&kebab))
                .or_else(|| lookup_path_var(path_vars, var_name))
                .or_else(|| {
                    if var_name.eq_ignore_ascii_case("projectsId")
                        || var_name.eq_ignore_ascii_case("project")
                    {
                        lookup_path_var(path_vars, "projectsId")
                            .or_else(|| lookup_path_var(path_vars, "project"))
                    } else if var_name.eq_ignore_ascii_case("locationsId")
                        || var_name.eq_ignore_ascii_case("location")
                    {
                        lookup_path_var(path_vars, "locationsId")
                            .or_else(|| lookup_path_var(path_vars, "location"))
                    } else {
                        None
                    }
                });
            if let Some(v) = resolved {
                out.push_str(v);
            } else {
                return val.to_string();
            }
        }
        rest = rem;
    }
    out.push_str(rest);
    out
}

fn effective_param_type<'a>(param: &'a gcloud_registry::DeclarativeParam, mapped: &str) -> &'a str {
    // R16-S2-3: Choice-backed params sometimes have `param_type == "bool"` when choices map to enum strings.
    if !param.choices.is_empty()
        && param.param_type == "bool"
        && !matches!(mapped.to_ascii_lowercase().as_str(), "true" | "false")
    {
        return "str";
    }
    &param.param_type
}

fn resolve_api_base_preserving_path(
    ctx: &RuntimeContext,
    api_name: &str,
    default_base: &str,
) -> Result<String> {
    let resolved = ctx.try_resolve_api_base_url(api_name, default_base)?;
    if resolved == default_base {
        return Ok(resolved);
    }
    // If user overrode `api_endpoint_overrides/<api>` to an origin-only URL (e.g. `http://127.0.0.1:8080/`),
    // preserve the path prefix from `default_base` (e.g. `compute/v1/`) when `default_base` has one.
    if let (Ok(def_u), Ok(res_u)) = (url::Url::parse(default_base), url::Url::parse(&resolved)) {
        let def_path = def_u.path().trim_matches('/');
        let res_path = res_u.path().trim_matches('/');
        if !def_path.is_empty() && res_path.is_empty() {
            let base_trim = resolved.trim_end_matches('/');
            return Ok(format!("{base_trim}/{def_path}/"));
        }
    }
    Ok(resolved)
}

fn to_kebab_case(s: &str) -> String {
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if ch == '_' {
            out.push('-');
        } else if ch.is_ascii_uppercase() {
            if i > 0 {
                out.push('-');
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

fn deep_merge_json_with_replace(
    dst: &mut Value,
    src: &Value,
    cur_path: &str,
    replace_paths: &std::collections::BTreeSet<String>,
) {
    match (dst, src) {
        (Value::Object(dmap), Value::Object(smap)) => {
            for (k, sv) in smap {
                let child_path = if cur_path.is_empty() {
                    k.clone()
                } else {
                    format!("{cur_path}.{k}")
                };
                if replace_paths.contains(&child_path) {
                    dmap.insert(k.clone(), sv.clone());
                } else {
                    match dmap.get_mut(k) {
                        Some(dv) if dv.is_object() && sv.is_object() => {
                            deep_merge_json_with_replace(dv, sv, &child_path, replace_paths);
                        }
                        _ => {
                            dmap.insert(k.clone(), sv.clone());
                        }
                    }
                }
            }
        }
        (d, s) => {
            *d = s.clone();
        }
    }
}

fn lookup_dotted_json<'a>(val: &'a Value, dotted: &str) -> Option<&'a Value> {
    let segs: Vec<&str> = dotted.split('.').filter(|s| !s.is_empty()).collect();
    lookup_dotted_json_segs(val, &segs)
}

fn lookup_dotted_json_segs<'a>(val: &'a Value, segs: &[&str]) -> Option<&'a Value> {
    if segs.is_empty() {
        return Some(val);
    }
    match val {
        Value::Object(map) => {
            let next = map.get(segs[0])?;
            lookup_dotted_json_segs(next, &segs[1..])
        }
        Value::Array(items) => {
            // Upstream `yaml_command_translator.py:659-687` (`_FindPopulatedAttribute`):
            // traverse arrays and return the first populated non-null match.
            for item in items {
                if let Some(found) = lookup_dotted_json_segs(item, segs)
                    && !found.is_null()
                    && !found.as_object().is_some_and(|m| m.is_empty())
                {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

fn percent_decode_path(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            )
        {
            out.push(((hi << 4) | lo) as u8);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| input.to_string())
}

fn last_template_placeholder(tpl: &str) -> Option<&str> {
    let mut last: Option<&str> = None;
    let mut rest = tpl;
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else {
            break;
        };
        last = Some(after[..close].trim_start_matches('+'));
        rest = &after[close + 1..];
    }
    last
}

/// Upstream `command_lib/certificate_manager/arg_parsers.py` (`PemCertificatesFile`):
/// split multi-certificate PEM bundles using PEM BEGIN/END boundaries into individual
/// `{"pemCertificate": ...}` objects.
fn expand_pem_cert_files_list(
    command: &str,
    flag_label: &str,
    raw_vals: &[&str],
    delim: char,
) -> Result<Vec<Value>> {
    const BEGIN: &str = "-----BEGIN CERTIFICATE-----";
    const END: &str = "-----END CERTIFICATE-----";
    let mut certs = Vec::new();
    for raw in raw_vals {
        for raw_path in raw.split(delim).map(|s| s.trim()).filter(|s| !s.is_empty()) {
            let bytes = read_file_or_stdin(raw_path).map_err(|e| GcloudError::InvalidArgument {
                command: command.to_string(),
                flag: flag_label.to_string(),
                message: format!("Unable to read file [{raw_path}]: {e}"),
            })?;
            let text = String::from_utf8_lossy(&bytes);
            let mut rest = text.as_ref();
            let mut found_any = false;
            while let Some(start_idx) = rest.find(BEGIN) {
                let from_start = &rest[start_idx..];
                if let Some(end_rel) = from_start.find(END) {
                    let block = &from_start[..end_rel + END.len()];
                    certs.push(serde_json::json!({ "pemCertificate": block.trim() }));
                    found_any = true;
                    rest = &from_start[end_rel + END.len()..];
                } else {
                    break;
                }
            }
            if !found_any {
                let pem = text.trim().to_string();
                if !pem.is_empty() {
                    certs.push(serde_json::json!({ "pemCertificate": pem }));
                }
            }
        }
    }
    Ok(certs)
}

#[allow(clippy::too_many_arguments)]
fn fetch_primary_resource_after_lro(
    ctx: &RuntimeContext,
    http: &HttpClient,
    api: &gcloud_registry::ApiSpec,
    effective_collection: &str,
    coll_rest: &str,
    base: &str,
    path_vars: &BTreeMap<String, String>,
    args: &ParsedCmdArgs,
    res_spec: Option<&ResourceSpec>,
    token: &str,
    extra_headers: Option<&indexmap::IndexMap<String, String>>,
) -> Option<Value> {
    let get_m = find_method(api, effective_collection, coll_rest, "get")?;
    let get_tpl = get_m.flat_path.as_deref().unwrap_or(&get_m.relative_path);
    let get_rel = substitute_path_template(ctx, get_tpl, path_vars, args, res_spec).ok()?;
    let get_url = format!("{}?alt=json", join_declarative_url(base, &get_rel));
    let resp = http
        .api_request(ctx, "GET", &get_url, Some(token), None, extra_headers)
        .ok()?;
    if resp.is_success() {
        resp.json().ok()
    } else {
        None
    }
}
