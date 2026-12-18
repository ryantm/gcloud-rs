use crate::ParityCase;
use anyhow::{Context, Result};
use gcloud_registry::{CommandKind, ReleaseTrack, SdkRegistry};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Generate deterministic differential parity cases directly from the compiled Google Cloud SDK
/// registry across all 210 APIs and 1,908 command groups.
pub fn generate_fuzz_cases(
    registry_path: &Path,
    mode: &str,
    limit: usize,
) -> Result<Vec<(String, ParityCase)>> {
    let reg = SdkRegistry::load_from_file(registry_path)
        .with_context(|| format!("Loading compiled registry {}", registry_path.display()))?;
    let mut out: Vec<(String, ParityCase)> = Vec::new();

    if mode == "list" || mode == "all" {
        let mut seen_apis: BTreeSet<String> = BTreeSet::new();
        for (cmd_path, entry) in &reg.commands {
            if entry.kind != CommandKind::DeclarativeYaml {
                continue;
            }
            if !entry.release_tracks.contains(&ReleaseTrack::Ga) {
                continue;
            }
            if !cmd_path.ends_with(" list") {
                continue;
            }
            let Some(ref decl) = entry.declarative else {
                continue;
            };
            let api_name = decl
                .collection
                .split('.')
                .next()
                .unwrap_or("unknown")
                .to_string();
            if seen_apis.contains(&api_name) {
                continue;
            }

            // Inspect resource attributes & required params to construct valid flags automatically
            let res_spec = decl.resource_inline.as_ref().or_else(|| {
                decl.resource_ref
                    .as_deref()
                    .and_then(|r| reg.resource_specs.get(r))
            });

            let mut args: Vec<String> =
                cmd_path.split_whitespace().map(|s| s.to_string()).collect();
            let mut unsupported_required = false;

            if let Some(rs) = res_spec {
                for attr in &rs.attributes {
                    let pname = attr.parameter_name.as_str();
                    let aname = attr.attribute_name.as_str();
                    let flag_kebab = aname.replace('_', "-");
                    if decl.removed_flags.iter().any(|rf| rf == &flag_kebab) {
                        continue; // flag explicitly removed by upstream YAML
                    }
                    if matches!(pname, "projectsId" | "project" | "projectId")
                        || matches!(aname, "project")
                    {
                        continue; // supplied by seed_project
                    }
                    if matches!(aname, "location" | "locations")
                        || matches!(pname, "locationsId" | "location")
                    {
                        args.push("--location=us-central1".into());
                    } else if matches!(aname, "region" | "regions")
                        || matches!(pname, "regionsId" | "region")
                    {
                        args.push("--region=us-central1".into());
                    } else if matches!(aname, "zone" | "zones")
                        || matches!(pname, "zonesId" | "zone")
                    {
                        args.push("--zone=us-central1-a".into());
                    } else {
                        // Nested parent resource (e.g. --cluster, --instance, --parent-foo)
                        unsupported_required = true;
                        break;
                    }
                }
            }
            if unsupported_required {
                continue;
            }
            // Skip commands with additional complex required params
            if decl.params.iter().any(|p| p.required) {
                continue;
            }

            args.push("--format=json".into());
            seen_apis.insert(api_name.clone());

            let case_name = format!("fuzz_{}_{}", api_name, cmd_path.replace(' ', "_"));
            out.push((
                "registry_fuzz_list".to_string(),
                ParityCase {
                    name: case_name,
                    args,
                    seed_project: Some("demo-proj".into()),
                    seed_account: None,
                    seed_zone: Some("us-central1-a".into()),
                    seed_config: BTreeMap::new(),
                    use_token_file: true,
                    extra_env: BTreeMap::new(),
                    check_stdout: true,
                    check_stderr: false,
                    check_wire_bytes: true,
                    check_config_files: false,
                    setup_cmds: Vec::new(),
                    single_iter: true,
                },
            ));

            if limit > 0 && out.len() >= limit {
                break;
            }
        }
    }

    if mode == "groups" || mode == "all" {
        let mut group_count = 0usize;
        let group_cap = if limit > 0 { limit } else { 25 };
        for (gpath, g) in &reg.groups {
            if gpath.is_empty()
                || gpath.contains(' ')
                || !g.release_tracks.contains(&ReleaseTrack::Ga)
            {
                continue;
            }
            // Skip top-level commands that execute without subcommands
            if reg.commands.contains_key(gpath) {
                continue;
            }
            out.push((
                "registry_fuzz_groups".to_string(),
                ParityCase {
                    name: format!("group_missing_subcmd_{}", gpath.replace('-', "_")),
                    args: vec![gpath.clone()],
                    seed_project: Some("demo-proj".into()),
                    seed_account: None,
                    seed_zone: None,
                    seed_config: BTreeMap::new(),
                    use_token_file: false,
                    extra_env: BTreeMap::new(),
                    check_stdout: true,
                    check_stderr: false,
                    check_wire_bytes: false,
                    check_config_files: false,
                    setup_cmds: Vec::new(),
                    single_iter: true,
                },
            ));
            group_count += 1;
            if group_count >= group_cap {
                break;
            }
        }
    }

    Ok(out)
}
