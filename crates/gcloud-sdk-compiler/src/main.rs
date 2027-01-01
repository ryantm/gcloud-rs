use anyhow::{Context, Result};
use gcloud_registry::*;
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        eprintln!(
            "Usage:\n  {} compile --sdk-root <DIR> --out <FILE> [--summary <JSON>]\n  {} diff --old <REG1> --new <REG2>",
            args[0], args[0]
        );
        std::process::exit(2);
    }

    match args[1].as_str() {
        "compile" => {
            let mut sdk_root: Option<PathBuf> = None;
            let mut out_path: Option<PathBuf> = None;
            let mut summary_path: Option<PathBuf> = None;
            let mut skip_help = false;
            let mut i = 2;
            while i < args.len() {
                match args[i].as_str() {
                    "--sdk-root" => {
                        i += 1;
                        let v = args.get(i).context("Missing value for --sdk-root")?;
                        sdk_root = Some(PathBuf::from(v));
                    }
                    "--out" => {
                        i += 1;
                        let v = args.get(i).context("Missing value for --out")?;
                        out_path = Some(PathBuf::from(v));
                    }
                    "--summary" => {
                        i += 1;
                        let v = args.get(i).context("Missing value for --summary")?;
                        summary_path = Some(PathBuf::from(v));
                    }
                    "--skip-help" => {
                        skip_help = true;
                    }
                    other => anyhow::bail!("Unknown flag: {other}"),
                }
                i += 1;
            }
            let sdk_root = sdk_root
                .or_else(|| std::env::var("GCLOUD_SDK_ROOT").ok().map(PathBuf::from))
                .context("Missing --sdk-root or GCLOUD_SDK_ROOT")?;
            let out_path = out_path.context("Missing --out")?;

            let mut registry = compile_sdk(&sdk_root)?;
            if !skip_help {
                let help_path = out_path.with_file_name("gcloud-help.sharded.bin");
                match compile_help_archive(&sdk_root, &mut registry, &help_path) {
                    Ok((pages, bytes)) => {
                        println!(
                            "Compiled {} exact upstream help pages -> {} ({:.2} MiB sharded)",
                            pages,
                            help_path.display(),
                            bytes as f64 / (1024.0 * 1024.0)
                        );
                    }
                    Err(e) => {
                        eprintln!("Warning: help archive generation skipped ({e})");
                    }
                }
            }
            registry.save_to_file(&out_path)?;
            let sharded_path = out_path.with_file_name("gcloud-registry.sharded.bin");
            registry.save_sharded_to_file(&sharded_path)?;

            let size = fs::metadata(&out_path)?.len();
            let sharded_size = fs::metadata(&sharded_path)?.len();
            println!(
                "Compiled google-cloud-sdk {} -> {} ({:.2} MiB) + {} ({:.2} MiB sharded)",
                registry.sdk_version,
                out_path.display(),
                size as f64 / (1024.0 * 1024.0),
                sharded_path.display(),
                sharded_size as f64 / (1024.0 * 1024.0)
            );
            println!("{:#?}", registry.stats);

            if let Some(sp) = summary_path {
                if let Some(p) = sp.parent() {
                    fs::create_dir_all(p)?;
                }
                fs::write(&sp, serde_json::to_string_pretty(&registry.stats)?)?;
            }
        }
        "diff" => {
            let mut old_path: Option<PathBuf> = None;
            let mut new_path: Option<PathBuf> = None;
            let mut i = 2;
            while i < args.len() {
                match args[i].as_str() {
                    "--old" => {
                        i += 1;
                        let v = args.get(i).context("Missing value for --old")?;
                        old_path = Some(PathBuf::from(v));
                    }
                    "--new" => {
                        i += 1;
                        let v = args.get(i).context("Missing value for --new")?;
                        new_path = Some(PathBuf::from(v));
                    }
                    other => anyhow::bail!("Unknown flag: {other}"),
                }
                i += 1;
            }
            let old_reg = SdkRegistry::load_from_file(&old_path.context("Missing --old")?)?;
            let new_reg = SdkRegistry::load_from_file(&new_path.context("Missing --new")?)?;
            let diff = old_reg.diff(&new_reg);
            println!("{}", serde_json::to_string_pretty(&diff)?);
        }
        other => anyhow::bail!("Unknown subcommand: {other}"),
    }

    Ok(())
}

fn compile_sdk(sdk_root: &Path) -> Result<SdkRegistry> {
    let sdk_version = fs::read_to_string(sdk_root.join("VERSION"))
        .unwrap_or_else(|_| "unknown".to_string())
        .trim()
        .to_string();

    let mut reg = SdkRegistry {
        sdk_version,
        ..Default::default()
    };

    // 0. Parse installed upstream component versions (.install/*.snapshot.json)
    parse_installed_component_versions(sdk_root, &mut reg.component_versions);

    // 1. Parse all generated API clients & collections + apitools message field types
    let apis_dir = sdk_root.join("lib/googlecloudsdk/generated_clients/apis");
    let mut msg_types: ApiMessageTypes = BTreeMap::new();
    if apis_dir.exists() {
        let mut api_regional_endpoints: BTreeMap<String, BTreeMap<String, String>> =
            BTreeMap::new();
        parse_apis_map(
            &apis_dir.join("apis_map.py"),
            &mut reg.default_api_versions,
            &mut api_regional_endpoints,
        );
        parse_all_apis(&apis_dir, &mut reg)?;
        for (api_key, endpoints) in api_regional_endpoints {
            if let Some(api_spec) = reg.apis.get_mut(&api_key) {
                api_spec.regional_endpoints = endpoints;
            }
        }
        msg_types = parse_all_message_types(&apis_dir);
    }

    // 2. Parse all command_lib YAML specs for !REF resolution (resources + reusable param defs)
    let cmd_lib_dir = sdk_root.join("lib/googlecloudsdk/command_lib");
    let mut yaml_refs: BTreeMap<String, serde_yaml_ng::Value> = BTreeMap::new();
    if cmd_lib_dir.exists() {
        parse_all_resource_specs(&cmd_lib_dir, &mut reg.resource_specs, &mut yaml_refs);
    }

    // 3. Parse all surface YAML and Python commands, then infer implicit bool/int/float param types
    //    from apitools `*_messages.py` definitions for YAML params that omit explicit type/action/default.
    let surface_dir = sdk_root.join("lib/surface");
    let mut explicit_no_repeat: BTreeSet<(String, String)> = BTreeSet::new();
    if surface_dir.exists() {
        parse_surface(&surface_dir, &yaml_refs, &mut explicit_no_repeat, &mut reg)?;
    }
    // Mirror the 4 upstream `loader.AddModule(...)` surface aliases in `gcloud_main.py:166-197`
    let aliases: Vec<(&str, &str, Option<Vec<ReleaseTrack>>)> = vec![
        ("container fleet", "container hub", None),
        ("bigtable instances tables", "bigtable tables", None),
        ("migration vms", "compute migration", None),
        (
            "app-lifecycle-manager flags",
            "saas-runtime flags",
            Some(vec![ReleaseTrack::Alpha, ReleaseTrack::Beta]),
        ),
        (
            "app-lifecycle-manager releases",
            "saas-runtime releases",
            Some(vec![ReleaseTrack::Alpha, ReleaseTrack::Beta]),
        ),
        (
            "app-lifecycle-manager rollout-kinds",
            "saas-runtime rollout-kinds",
            Some(vec![ReleaseTrack::Alpha, ReleaseTrack::Beta]),
        ),
        (
            "app-lifecycle-manager rollouts",
            "saas-runtime rollouts",
            Some(vec![ReleaseTrack::Alpha, ReleaseTrack::Beta]),
        ),
        (
            "app-lifecycle-manager saas",
            "saas-runtime saas",
            Some(vec![ReleaseTrack::Alpha, ReleaseTrack::Beta]),
        ),
        (
            "app-lifecycle-manager tenants",
            "saas-runtime tenants",
            Some(vec![ReleaseTrack::Alpha, ReleaseTrack::Beta]),
        ),
        (
            "app-lifecycle-manager unit-kinds",
            "saas-runtime unit-kinds",
            Some(vec![ReleaseTrack::Alpha, ReleaseTrack::Beta]),
        ),
        (
            "app-lifecycle-manager unit-operations",
            "saas-runtime unit-operations",
            Some(vec![ReleaseTrack::Alpha, ReleaseTrack::Beta]),
        ),
        (
            "app-lifecycle-manager units",
            "saas-runtime units",
            Some(vec![ReleaseTrack::Alpha, ReleaseTrack::Beta]),
        ),
    ];
    let mut cloned_entries: Vec<(String, CommandEntry)> = Vec::new();
    for (src_pfx, dst_pfx, track_filter) in &aliases {
        let src_space = format!("{src_pfx} ");
        for (k, entry) in &reg.commands {
            let new_path = if k == src_pfx {
                dst_pfx.to_string()
            } else if let Some(rest) = k.strip_prefix(&src_space) {
                format!("{dst_pfx} {rest}")
            } else {
                continue;
            };
            if reg.commands.contains_key(&new_path) {
                continue;
            }
            let mut cloned = entry.clone();
            cloned.path = new_path.clone();
            if let Some(allowed) = track_filter {
                cloned.release_tracks.retain(|t| allowed.contains(t));
                if cloned.release_tracks.is_empty() {
                    continue;
                }
            }
            cloned_entries.push((new_path, cloned));
        }
    }
    for (k, v) in cloned_entries {
        reg.commands.entry(k).or_insert(v);
    }
    infer_implicit_param_types(&mut reg, &msg_types, &explicit_no_repeat, sdk_root);

    // 4. Build command group tree & overlay exact public track trees from STATIC_COMPLETION_CLI_TREE
    let (
        mut hidden_ga_paths,
        mut hidden_ga_groups,
        mut regional_ep_groups,
        mut not_regional_paths,
        deprecated_py_paths,
    ) = scan_surface_hidden_ga_and_regional_endpoints(&surface_dir);
    // Propagate parent-group `@base.Deprecate(...)` and Python command `@base.Deprecate(...)`
    // onto descendant commands that do not define their own command-level `deprecate:`.
    for (cmd_path, entry) in &mut reg.commands {
        let Some(ref mut decl) = entry.declarative else {
            continue;
        };
        if decl.deprecate_is_removed || decl.deprecate_warning.is_some() {
            continue;
        }
        let parts: Vec<&str> = cmd_path.split(' ').collect();
        for depth in (1..=parts.len()).rev() {
            let candidate = parts[..depth].join(" ");
            if let Some((is_rem, warn, err)) = deprecated_py_paths.get(&candidate) {
                decl.deprecate_is_removed = *is_rem;
                if decl.deprecate_warning.is_none() {
                    decl.deprecate_warning = warn.clone();
                }
                if decl.deprecate_error.is_none() {
                    decl.deprecate_error = err.clone();
                }
                break;
            }
        }
    }
    for (src_pfx, dst_pfx, track_filter) in &aliases {
        let allow_ga = track_filter
            .as_ref()
            .is_none_or(|ts| ts.contains(&ReleaseTrack::Ga));
        let src_space = format!("{src_pfx} ");
        let propagate = |set: &mut BTreeSet<String>, check_ga: bool| {
            if check_ga && !allow_ga {
                return;
            }
            let extra: Vec<String> = set
                .iter()
                .filter_map(|p| {
                    if p == src_pfx {
                        Some(dst_pfx.to_string())
                    } else {
                        p.strip_prefix(&src_space).map(|r| format!("{dst_pfx} {r}"))
                    }
                })
                .collect();
            for p in extra {
                set.insert(p);
            }
        };
        propagate(&mut hidden_ga_paths, true);
        propagate(&mut hidden_ga_groups, true);
        propagate(&mut regional_ep_groups, false);
        propagate(&mut not_regional_paths, false);
    }
    build_groups(&mut reg);
    parse_static_completion_cli_tree(
        sdk_root,
        &hidden_ga_paths,
        &hidden_ga_groups,
        &regional_ep_groups,
        &not_regional_paths,
        &msg_types,
        &mut reg,
    );
    infer_synthesized_global_location_defaults(&mut reg);

    // 5. Compute stats
    let unique_apis: BTreeSet<&str> = reg.apis.values().map(|a| a.name.as_str()).collect();
    let total_methods: usize = reg.apis.values().map(|a| a.methods.len()).sum();
    let total_collections: usize = reg.apis.values().map(|a| a.collections.len()).sum();
    let decl_cmds = reg
        .commands
        .values()
        .filter(|c| c.kind == CommandKind::DeclarativeYaml)
        .count();
    let synth_cmds = reg
        .commands
        .values()
        .filter(|c| c.kind == CommandKind::SynthesizedPython)
        .count();
    let py_cmds = reg
        .commands
        .values()
        .filter(|c| c.kind == CommandKind::PythonSurface)
        .count();

    reg.stats = RegistryStats {
        total_apis: unique_apis.len(),
        total_api_versions: reg.apis.len(),
        total_api_methods: total_methods,
        total_collections,
        total_resource_specs: reg.resource_specs.len(),
        total_declarative_commands: decl_cmds,
        total_synthesized_python_commands: synth_cmds,
        total_python_commands: py_cmds,
        total_command_groups: reg.groups.len(),
    };

    Ok(reg)
}

fn parse_installed_component_versions(sdk_root: &Path, out: &mut BTreeMap<String, String>) {
    let install_dir = sdk_root.join(".install");
    let Ok(rd) = fs::read_dir(&install_dir) else {
        return;
    };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let fname = entry.file_name().to_string_lossy().to_string();
        let Some(comp_id) = fname.strip_suffix(".snapshot.json") else {
            continue;
        };
        if let Ok(raw) = fs::read_to_string(entry.path())
            && let Ok(doc) = serde_json::from_str::<serde_json::Value>(&raw)
            && let Some(comps) = doc.get("components").and_then(|c| c.as_array())
        {
            for c in comps {
                let id = c.get("id").and_then(|s| s.as_str()).unwrap_or("");
                let hidden = c
                    .get("is_hidden")
                    .and_then(|b| b.as_bool())
                    .unwrap_or(false);
                if id == comp_id
                    && !hidden
                    && let Some(ver) = c
                        .get("version")
                        .and_then(|v| v.get("version_string"))
                        .and_then(|s| s.as_str())
                {
                    out.insert(id.to_string(), ver.to_string());
                }
            }
        }
    }
}

fn dedent_block(raw: &str) -> String {
    let lines: Vec<&str> = raw.lines().collect();
    let min_indent = lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.bytes().take_while(|b| *b == b' ' || *b == b'\t').count())
        .min()
        .unwrap_or(0);
    lines
        .into_iter()
        .map(|l| {
            let ws_prefix = l.bytes().take_while(|b| *b == b' ' || *b == b'\t').count();
            let strip = min_indent.min(ws_prefix);
            if l.is_char_boundary(strip) {
                l[strip..].trim_end()
            } else {
                l.trim()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

fn extract_python_detailed_help(src: &str) -> (String, String, String) {
    let mut brief = String::new();
    let mut desc = String::new();
    let mut examples = String::new();

    // Match `'brief': '...'` or `'brief': """..."""`
    let brief_re = Regex::new(
        r#"(?s)['"]brief['"]\s*:\s*(?:"""(.*?)"""|'''(.*?)'''|'([^'\n]+)'|"([^"\n]+)")"#,
    )
    .unwrap();
    if let Some(c) = brief_re.captures(src) {
        let s = c
            .get(1)
            .or_else(|| c.get(2))
            .or_else(|| c.get(3))
            .or_else(|| c.get(4))
            .map(|m| m.as_str())
            .unwrap_or("");
        brief = s.split_whitespace().collect::<Vec<_>>().join(" ");
    }

    let desc_re =
        Regex::new(r#"(?s)['"]DESCRIPTION['"]\s*:\s*(?:"""(.*?)"""|'''(.*?)''')"#).unwrap();
    if let Some(c) = desc_re.captures(src) {
        let s = c
            .get(1)
            .or_else(|| c.get(2))
            .map(|m| m.as_str())
            .unwrap_or("");
        desc = dedent_block(s);
    }

    let ex_re = Regex::new(r#"(?s)['"]EXAMPLES['"]\s*:\s*(?:"""(.*?)"""|'''(.*?)''')"#).unwrap();
    if let Some(c) = ex_re.captures(src) {
        let s = c
            .get(1)
            .or_else(|| c.get(2))
            .map(|m| m.as_str())
            .unwrap_or("");
        examples = dedent_block(s);
    }

    // Fallback: extract class docstring (`class Foo(base.Command):\n  # pylint: ...\n  """brief.\n\n  desc"""`)
    if brief.is_empty() || desc.is_empty() {
        let cls_re = Regex::new(
            r#"(?s)class\s+\w+\([^)]*base\.\w+Command[^)]*\):\s*\n(?:\s*#[^\n]*\n)*\s*(?:r?"""(.*?)"""|r?'''(.*?)''')"#,
        )
        .unwrap();
        if let Some(c) = cls_re.captures(src) {
            let raw_doc = dedent_block(
                c.get(1)
                    .or_else(|| c.get(2))
                    .map(|m| m.as_str())
                    .unwrap_or(""),
            );
            if let Some((first, rest)) = raw_doc.split_once("\n\n") {
                if brief.is_empty() {
                    brief = first
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                        .trim_end_matches('.')
                        .to_string();
                }
                if desc.is_empty() {
                    desc = rest.trim().to_string();
                }
            } else if brief.is_empty() && !raw_doc.is_empty() {
                brief = raw_doc
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .trim_end_matches('.')
                    .to_string();
            }
        }
    }

    (brief, desc, examples)
}

fn parse_apis_map(
    path: &Path,
    defaults: &mut BTreeMap<String, String>,
    regional_endpoints: &mut BTreeMap<String, BTreeMap<String, String>>,
) {
    let Ok(text) = fs::read_to_string(path) else {
        return;
    };
    // Match both SDK 594.0.0 tuple-packed `_ApiDefMap({ 'api': { 'ver': (apitools, gapic, default_version, enable_mtls, mtls_override, regional_endpoints) } })`
    // and legacy `'ver': APIDef(..., default_version=True, ...)`.
    let api_re = Regex::new(r"^\s{4}'([a-zA-Z0-9_]+)':\s*\{").unwrap();
    let ver_tuple_re = Regex::new(r"^\s{8}'([a-zA-Z0-9_]+)':\s*\($").unwrap();
    let ver_legacy_re = Regex::new(r"^\s*'([a-zA-Z0-9_]+)':\s*APIDef\(").unwrap();
    let kv_re = Regex::new(r"'([^']+)':\s*'([^']+)'").unwrap();

    let mut current_api: Option<String> = None;
    let mut current_ver: Option<String> = None;
    let mut tuple_field_idx: usize = 0;
    let mut in_tuple = false;

    for line in text.lines() {
        if let Some(cap) = api_re.captures(line) {
            current_api = Some(cap[1].to_string());
            current_ver = None;
            in_tuple = false;
            tuple_field_idx = 0;
            continue;
        }
        if let Some(cap) = ver_tuple_re.captures(line) {
            current_ver = Some(cap[1].to_string());
            in_tuple = true;
            tuple_field_idx = 0;
            continue;
        }
        if let Some(cap) = ver_legacy_re.captures(line) {
            current_ver = Some(cap[1].to_string());
            in_tuple = false;
        }
        if in_tuple {
            let trimmed = line.trim();
            if trimmed == ")," || trimmed == ")" {
                in_tuple = false;
                continue;
            }
            let indent = line.len() - line.trim_start().len();
            if indent == 12 {
                tuple_field_idx += 1;
                // Tuple element 3 is `default_version: bool`
                if tuple_field_idx == 3
                    && (trimmed == "True," || trimmed == "True")
                    && let (Some(api), Some(ver)) = (&current_api, &current_ver)
                {
                    defaults.insert(api.clone(), ver.clone());
                }
                // Tuple element 6 is `regional_endpoints: dict[str, str] | None`
                if tuple_field_idx == 6
                    && trimmed.starts_with('{')
                    && let (Some(api), Some(ver)) = (&current_api, &current_ver)
                {
                    let mut map = BTreeMap::new();
                    for cap in kv_re.captures_iter(trimmed) {
                        map.insert(cap[1].to_string(), cap[2].to_string());
                    }
                    if !map.is_empty() {
                        regional_endpoints.insert(format!("{api}/{ver}"), map);
                    }
                }
            }
        } else if line.contains("default_version=True")
            && let (Some(api), Some(ver)) = (&current_api, &current_ver)
        {
            defaults.insert(api.clone(), ver.clone());
        }
    }
}

fn extract_api_method_info_bodies(src: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let needle = "base_api.ApiMethodInfo(";
    let mut search_from = 0usize;
    while let Some(rel) = src[search_from..].find(needle) {
        let start = search_from + rel + needle.len();
        let bytes = src.as_bytes();
        let mut depth = 1usize;
        let mut i = start;
        let mut in_quote: Option<u8> = None;
        while i < bytes.len() && depth > 0 {
            let b = bytes[i];
            if let Some(q) = in_quote {
                if b == b'\\' {
                    i += 2;
                    continue;
                }
                if b == q {
                    in_quote = None;
                }
            } else {
                match b {
                    b'\'' | b'"' => in_quote = Some(b),
                    b'(' => depth += 1,
                    b')' => {
                        depth -= 1;
                        if depth == 0 {
                            out.push(&src[start..i]);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            i += 1;
        }
        search_from = i.saturating_add(1).min(src.len());
    }
    out
}

fn parse_all_apis(apis_dir: &Path, reg: &mut SdkRegistry) -> Result<()> {
    let base_url_re = Regex::new(r#"BASE_URL\s*=\s*['"]([^'"]+)['"]"#).unwrap();
    let mtls_url_re = Regex::new(r#"MTLS_BASE_URL\s*=\s*['"]([^'"]+)['"]"#).unwrap();
    let str_field_re = Regex::new(r#"([a-z_]+)\s*=\s*(?:u|r)?['"]([^'"]*)['"]"#).unwrap();
    let list_field_re = Regex::new(r"(?s)([a-z_]+)\s*=\s*\[(.*?)\]").unwrap();
    let list_item_re = Regex::new(r#"['"]([^'"]+)['"]"#).unwrap();
    let bool_field_re = Regex::new(r"([a-z_]+)\s*=\s*(True|False)").unwrap();

    let mut api_entries: Vec<_> = fs::read_dir(apis_dir)?.filter_map(|e| e.ok()).collect();
    api_entries.sort_by_key(|e| e.file_name());
    for api_entry in api_entries {
        if !api_entry.file_type()?.is_dir() {
            continue;
        }
        let api_name = api_entry.file_name().to_string_lossy().to_string();
        if api_name.starts_with('_') {
            continue;
        }

        let mut ver_entries: Vec<_> = fs::read_dir(api_entry.path())?
            .filter_map(|e| e.ok())
            .collect();
        ver_entries.sort_by_key(|e| e.file_name());
        for ver_entry in ver_entries {
            if !ver_entry.file_type()?.is_dir() {
                continue;
            }
            let ver_name = ver_entry.file_name().to_string_lossy().to_string();
            if ver_name.starts_with('_') {
                continue;
            }

            let ver_dir = ver_entry.path();
            let client_path = ver_dir.join(format!("{api_name}_{ver_name}_client.py"));
            let resources_path = ver_dir.join("resources.py");

            let mut base_url = format!("https://{api_name}.googleapis.com/");
            let mut mtls_base_url = format!("https://{api_name}.mtls.googleapis.com/");
            let mut methods = BTreeMap::new();

            if let Ok(client_src) = fs::read_to_string(&client_path) {
                if let Some(c) = base_url_re.captures(&client_src) {
                    base_url = c[1].to_string();
                }
                if let Some(c) = mtls_url_re.captures(&client_src) {
                    mtls_base_url = c[1].to_string();
                }

                for body in extract_api_method_info_bodies(&client_src) {
                    let mut str_fields: BTreeMap<String, String> = BTreeMap::new();
                    for sc in str_field_re.captures_iter(body) {
                        str_fields.insert(sc[1].to_string(), sc[2].to_string());
                    }
                    let mut list_fields: BTreeMap<String, Vec<String>> = BTreeMap::new();
                    for lc in list_field_re.captures_iter(body) {
                        let items = list_item_re
                            .captures_iter(&lc[2])
                            .map(|m| m[1].to_string())
                            .collect();
                        list_fields.insert(lc[1].to_string(), items);
                    }
                    let mut supports_download = false;
                    for bc in bool_field_re.captures_iter(body) {
                        if &bc[1] == "supports_download" {
                            supports_download = &bc[2] == "True";
                        }
                    }

                    if let Some(method_id) = str_fields.get("method_id") {
                        let spec = MethodSpec {
                            method_id: method_id.clone(),
                            http_method: str_fields
                                .get("http_method")
                                .cloned()
                                .unwrap_or_else(|| "GET".to_string()),
                            relative_path: str_fields
                                .get("relative_path")
                                .cloned()
                                .unwrap_or_default(),
                            flat_path: str_fields.get("flat_path").cloned(),
                            ordered_params: list_fields
                                .remove("ordered_params")
                                .unwrap_or_default(),
                            path_params: list_fields.remove("path_params").unwrap_or_default(),
                            query_params: list_fields.remove("query_params").unwrap_or_default(),
                            request_field: str_fields.get("request_field").cloned(),
                            request_type_name: str_fields.get("request_type_name").cloned(),
                            response_type_name: str_fields.get("response_type_name").cloned(),
                            supports_download,
                        };
                        methods.insert(method_id.clone(), spec);
                    }
                }
            }

            let collections = if resources_path.exists() {
                parse_resources_py(&resources_path)
            } else {
                BTreeMap::new()
            };

            reg.default_api_versions
                .entry(api_name.clone())
                .or_insert_with(|| ver_name.clone());

            let key = format!("{api_name}/{ver_name}");
            reg.apis.insert(
                key,
                ApiSpec {
                    name: api_name.clone(),
                    version: ver_name,
                    base_url,
                    mtls_base_url,
                    regional_endpoints: BTreeMap::new(),
                    collections,
                    methods,
                },
            );
        }
    }
    // Mirror the 4 upstream `loader.AddModule(...)` surface aliases in `gcloud_main.py:166-197`
    let aliases: Vec<(&str, &str, Option<Vec<ReleaseTrack>>)> = vec![
        ("container fleet", "container hub", None),
        ("bigtable instances tables", "bigtable tables", None),
        ("migration vms", "compute migration", None),
        (
            "app-lifecycle-manager flags",
            "saas-runtime flags",
            Some(vec![ReleaseTrack::Alpha, ReleaseTrack::Beta]),
        ),
        (
            "app-lifecycle-manager releases",
            "saas-runtime releases",
            Some(vec![ReleaseTrack::Alpha, ReleaseTrack::Beta]),
        ),
        (
            "app-lifecycle-manager rollout-kinds",
            "saas-runtime rollout-kinds",
            Some(vec![ReleaseTrack::Alpha, ReleaseTrack::Beta]),
        ),
        (
            "app-lifecycle-manager rollouts",
            "saas-runtime rollouts",
            Some(vec![ReleaseTrack::Alpha, ReleaseTrack::Beta]),
        ),
        (
            "app-lifecycle-manager saas",
            "saas-runtime saas",
            Some(vec![ReleaseTrack::Alpha, ReleaseTrack::Beta]),
        ),
        (
            "app-lifecycle-manager tenants",
            "saas-runtime tenants",
            Some(vec![ReleaseTrack::Alpha, ReleaseTrack::Beta]),
        ),
        (
            "app-lifecycle-manager unit-kinds",
            "saas-runtime unit-kinds",
            Some(vec![ReleaseTrack::Alpha, ReleaseTrack::Beta]),
        ),
        (
            "app-lifecycle-manager unit-operations",
            "saas-runtime unit-operations",
            Some(vec![ReleaseTrack::Alpha, ReleaseTrack::Beta]),
        ),
        (
            "app-lifecycle-manager units",
            "saas-runtime units",
            Some(vec![ReleaseTrack::Alpha, ReleaseTrack::Beta]),
        ),
    ];
    let mut cloned_entries: Vec<(String, CommandEntry)> = Vec::new();
    for (src_pfx, dst_pfx, track_filter) in &aliases {
        let src_space = format!("{src_pfx} ");
        for (k, entry) in &reg.commands {
            let new_path = if k == src_pfx {
                dst_pfx.to_string()
            } else if let Some(rest) = k.strip_prefix(&src_space) {
                format!("{dst_pfx} {rest}")
            } else {
                continue;
            };
            if reg.commands.contains_key(&new_path) {
                continue;
            }
            let mut cloned = entry.clone();
            cloned.path = new_path.clone();
            if let Some(allowed) = track_filter {
                cloned.release_tracks.retain(|t| allowed.contains(t));
                if cloned.release_tracks.is_empty() {
                    continue;
                }
            }
            cloned_entries.push((new_path, cloned));
        }
    }
    for (k, v) in cloned_entries {
        reg.commands.entry(k).or_insert(v);
    }

    Ok(())
}

fn parse_resources_py(path: &Path) -> BTreeMap<String, CollectionSpec> {
    let mut out = BTreeMap::new();
    let Ok(raw_src) = fs::read_to_string(path) else {
        return out;
    };
    // Collapse Python implicit adjacent string literal concatenation (`'a/'\n  'b'` -> `'a/b'`)
    // before matching collection/flat_path tuples (fixes 684 multiline collections & 2,698 flat_paths).
    let concat_re = Regex::new(r"'\s+'").unwrap();
    let src = concat_re.replace_all(&raw_src, "");
    let coll_re = Regex::new(
        r"(?s)\n\s+([A-Z0-9_]+)\s*=\s*\(\s*'([^']+)',\s*'([^']+)',\s*\{(.*?)\},\s*\[(.*?)\]",
    )
    .unwrap();
    let item_re = Regex::new(r"'([^']+)'").unwrap();
    let flat_re = Regex::new(r"'([^']*)':\s*'([^']+)'").unwrap();

    for cap in coll_re.captures_iter(&src) {
        let name = cap[2].to_string();
        let template = cap[3].to_string();
        let mut flat_paths = BTreeMap::new();
        for fc in flat_re.captures_iter(&cap[4]) {
            flat_paths.insert(fc[1].to_string(), fc[2].to_string());
        }
        let params: Vec<String> = item_re
            .captures_iter(&cap[5])
            .map(|m| m[1].to_string())
            .collect();
        out.insert(
            name.clone(),
            CollectionSpec {
                name,
                path: template,
                flat_paths,
                params,
            },
        );
    }
    out
}

fn preprocess_gcloud_yaml(raw: &str) -> String {
    // Convert custom `!REF foo.bar:baz` tags into valid YAML strings `"__REF__:foo.bar:baz"`
    let ref_re = Regex::new(r"!REF\s+([^\s,\}\]]+)").unwrap();
    ref_re.replace_all(raw, r#""__REF__:$1""#).into_owned()
}

fn parse_all_resource_specs(
    cmd_lib_dir: &Path,
    out: &mut BTreeMap<String, ResourceSpec>,
    yaml_refs: &mut BTreeMap<String, serde_yaml_ng::Value>,
) {
    for entry in WalkDir::new(cmd_lib_dir)
        .sort_by_file_name()
        .into_iter()
        .filter_map(|e| e.ok())
    {
        if !entry.file_type().is_file() {
            continue;
        }
        let fname = entry.file_name().to_string_lossy();
        if !fname.ends_with(".yaml") {
            continue;
        }
        let Ok(raw) = fs::read_to_string(entry.path()) else {
            continue;
        };
        let cleaned = preprocess_gcloud_yaml(&raw);
        let doc = match serde_yaml_ng::from_str::<serde_yaml_ng::Value>(&cleaned) {
            Ok(d) => d,
            Err(_) if cleaned.contains("*location") => {
                // Upstream `command_lib/ai/resources.yaml` uses `*location` without defining `&location`.
                let patched = cleaned.replace(
                    "- *location",
                    "- parameter_name: locationsId\n    attribute_name: region\n    property: ai/region",
                );
                let Ok(d) = serde_yaml_ng::from_str::<serde_yaml_ng::Value>(&patched) else {
                    continue;
                };
                d
            }
            Err(_) => continue,
        };
        let Some(map) = doc.as_mapping() else {
            continue;
        };

        let rel = entry
            .path()
            .strip_prefix(cmd_lib_dir)
            .unwrap_or(entry.path())
            .with_extension("");
        let mod_path = format!(
            "googlecloudsdk.command_lib.{}",
            rel.to_string_lossy().replace(['/', '\\'], ".")
        );

        for (k, v) in map {
            let Some(key_str) = k.as_str() else { continue };
            let full_key = format!("{mod_path}:{key_str}");
            if let Some(spec) = extract_resource_spec(v) {
                out.insert(full_key.clone(), spec);
            }
            yaml_refs.insert(full_key, v.clone());
        }
    }
}

fn extract_resource_spec(val: &serde_yaml_ng::Value) -> Option<ResourceSpec> {
    let map = val.as_mapping()?;
    let parse_attrs = |m: &serde_yaml_ng::Mapping, out: &mut Vec<ResourceAttribute>| {
        if let Some(seq) = m.get("attributes").and_then(|v| v.as_sequence()) {
            for item in seq {
                if let Some(amap) = item.as_mapping() {
                    let parameter_name = amap
                        .get("parameter_name")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string();
                    let attribute_name = amap
                        .get("attribute_name")
                        .and_then(|v| v.as_str())
                        .unwrap_or(&parameter_name)
                        .to_string();
                    let property = amap
                        .get("property")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string());
                    let help = amap
                        .get("help")
                        .and_then(|v| v.as_str())
                        .map(|s| s.trim().to_string());
                    let mut default_value: Option<String> = amap.get("default").and_then(|v| {
                        v.as_str()
                            .map(|s| s.to_string())
                            .or_else(|| v.as_i64().map(|n| n.to_string()))
                            .or_else(|| v.as_bool().map(|b| b.to_string()))
                    });
                    let mut fallthrough_properties: Vec<String> = Vec::new();
                    if let Some(fts) = amap.get("fallthroughs").and_then(|v| v.as_sequence()) {
                        for ft in fts {
                            let Some(ftmap) = ft.as_mapping() else {
                                continue;
                            };
                            if let Some(prop) = ftmap.get("property").and_then(|v| v.as_str())
                                && !fallthrough_properties.iter().any(|p| p == prop)
                            {
                                fallthrough_properties.push(prop.to_string());
                            }
                            if default_value.is_none()
                                && let Some(val) = ftmap.get("value").and_then(|v| {
                                    v.as_str()
                                        .map(|s| s.to_string())
                                        .or_else(|| v.as_i64().map(|n| n.to_string()))
                                        .or_else(|| v.as_bool().map(|b| b.to_string()))
                                })
                            {
                                default_value = Some(val);
                            }
                            if default_value.is_none()
                                && let Some(hook) = ftmap.get("hook").and_then(|v| v.as_str())
                            {
                                let hook_clean =
                                    hook.trim().trim_matches('"').trim_end_matches(':');
                                if hook_clean.ends_with(":DefaultToGlobal")
                                    || hook_clean.ends_with(":SetGlobalLocation")
                                    || hook_clean.ends_with(":SetLocationAsGlobal")
                                    || hook_clean.ends_with("certificate_manager.hooks:GetLocation")
                                {
                                    default_value = Some("global".to_string());
                                } else if hook_clean.ends_with(":DefaultToAllLocations")
                                    || hook_clean.ends_with(":GetDefaultLocation")
                                    || hook_clean.ends_with(":GetCollectionGroupFallthrough")
                                {
                                    default_value = Some("-".to_string());
                                } else if hook_clean.ends_with(":GetDefaultDatabase") {
                                    default_value = Some("(default)".to_string());
                                } else if hook_clean.ends_with(":DefaultFleetID") {
                                    default_value = Some("default".to_string());
                                } else if hook_clean
                                    .ends_with(":GetDefaultFieldCollectionGroupFallthrough")
                                {
                                    default_value = Some("__default__".to_string());
                                } else if hook_clean.ends_with(":GetDefaultFieldPathFallthrough") {
                                    default_value = Some("*".to_string());
                                }
                            }
                        }
                    }
                    if !parameter_name.is_empty()
                        && !out.iter().any(|a| a.attribute_name == attribute_name)
                    {
                        out.push(ResourceAttribute {
                            parameter_name,
                            attribute_name,
                            property,
                            help,
                            default_value,
                            fallthrough_properties,
                        });
                    }
                }
            }
        }
    };
    let name = map
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("resource")
        .to_string();
    let mut attributes = Vec::new();
    if let Some(collection) = map.get("collection").and_then(|v| v.as_str()) {
        let request_id_field = map
            .get("request_id_field")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        parse_attrs(map, &mut attributes);
        let leaf_attribute = attributes.last().map(|a| a.attribute_name.clone());
        return Some(ResourceSpec {
            name,
            collection: collection.to_string(),
            request_id_field,
            attributes,
            leaf_attribute,
        });
    }
    // Multitype resource specs (`resources: [ { collection: ..., attributes: [...] }, ... ]`):
    // take primary collection/request_id_field from first sub-resource, union all attributes,
    // and keep the first sub-resource's leaf attribute at the END of `attributes` + in `leaf_attribute`.
    let multi = map.get("resources").and_then(|v| v.as_sequence())?;
    let mut primary_collection: Option<String> = None;
    let mut request_id_field: Option<String> = map
        .get("request_id_field")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let mut first_leaf_name: Option<String> = None;
    for entry in multi {
        if let Some(emap) = entry.as_mapping() {
            if primary_collection.is_none()
                && let Some(c) = emap.get("collection").and_then(|v| v.as_str())
            {
                primary_collection = Some(c.to_string());
            }
            if request_id_field.is_none()
                && let Some(r) = emap.get("request_id_field").and_then(|v| v.as_str())
            {
                request_id_field = Some(r.to_string());
            }
            let before = attributes.len();
            parse_attrs(emap, &mut attributes);
            if first_leaf_name.is_none() && attributes.len() > before {
                first_leaf_name = attributes.last().map(|a| a.attribute_name.clone());
            }
        }
    }
    if let Some(ref leaf) = first_leaf_name
        && let Some(pos) = attributes.iter().position(|a| a.attribute_name == *leaf)
        && pos + 1 < attributes.len()
    {
        let leaf_attr = attributes.remove(pos);
        attributes.push(leaf_attr);
    }
    Some(ResourceSpec {
        name,
        collection: primary_collection?,
        request_id_field,
        attributes,
        leaf_attribute: first_leaf_name,
    })
}

fn resolve_common_lookup<'a>(
    dir: &Path,
    surface_dir: &Path,
    common_yamls: &'a BTreeMap<PathBuf, serde_yaml_ng::Value>,
    dotted_key: &str,
) -> Option<&'a serde_yaml_ng::Value> {
    let mut cur_dir = Some(dir);
    while let Some(d) = cur_dir {
        if let Some(root) = common_yamls.get(d) {
            let mut cur = root;
            let mut ok = true;
            for seg in dotted_key.split('.') {
                if let Some(next) = cur.as_mapping().and_then(|m| m.get(seg)) {
                    cur = next;
                } else {
                    ok = false;
                    break;
                }
            }
            if ok {
                return Some(cur);
            }
        }
        if d == surface_dir {
            break;
        }
        cur_dir = d.parent();
    }
    None
}

fn expand_common_yaml(
    val: &serde_yaml_ng::Value,
    dir: &Path,
    surface_dir: &Path,
    common_yamls: &BTreeMap<PathBuf, serde_yaml_ng::Value>,
    depth: usize,
) -> serde_yaml_ng::Value {
    if depth > 8 {
        return val.clone();
    }
    match val {
        serde_yaml_ng::Value::Mapping(map) => {
            let mut out = serde_yaml_ng::Mapping::new();
            if let Some(ckey) = map.get("_COMMON_").and_then(|v| v.as_str())
                && let Some(target) = resolve_common_lookup(dir, surface_dir, common_yamls, ckey)
            {
                let expanded_target =
                    expand_common_yaml(target, dir, surface_dir, common_yamls, depth + 1);
                if let Some(tmap) = expanded_target.as_mapping() {
                    for (tk, tv) in tmap {
                        out.insert(tk.clone(), tv.clone());
                    }
                } else if map.len() == 1 {
                    return expanded_target;
                }
            }
            for (k, v) in map {
                if k.as_str() == Some("_COMMON_") {
                    continue;
                }
                let ev = expand_common_yaml(v, dir, surface_dir, common_yamls, depth + 1);
                out.insert(k.clone(), ev);
            }
            serde_yaml_ng::Value::Mapping(out)
        }
        serde_yaml_ng::Value::Sequence(seq) => {
            let mut out = Vec::new();
            for item in seq {
                if let Some(s) = item.as_str()
                    && let Some(ckey) = s.strip_prefix("_COMMON_")
                    && let Some(target) =
                        resolve_common_lookup(dir, surface_dir, common_yamls, ckey)
                {
                    let expanded =
                        expand_common_yaml(target, dir, surface_dir, common_yamls, depth + 1);
                    if let Some(tseq) = expanded.as_sequence() {
                        out.extend(tseq.iter().cloned());
                    } else {
                        out.push(expanded);
                    }
                    continue;
                }
                let expanded = expand_common_yaml(item, dir, surface_dir, common_yamls, depth + 1);
                if item.as_mapping().and_then(|m| m.get("_COMMON_")).is_some()
                    && let Some(tseq) = expanded.as_sequence()
                {
                    out.extend(tseq.iter().cloned());
                } else {
                    out.push(expanded);
                }
            }
            serde_yaml_ng::Value::Sequence(out)
        }
        other => other.clone(),
    }
}

fn parse_surface(
    surface_dir: &Path,
    yaml_refs: &BTreeMap<String, serde_yaml_ng::Value>,
    explicit_no_repeat: &mut BTreeSet<(String, String)>,
    reg: &mut SdkRegistry,
) -> Result<()> {
    let mut seen_yaml_cmds: BTreeSet<String> = BTreeSet::new();
    let mut prior_py_decls: BTreeMap<String, DeclarativeCommandSpec> = BTreeMap::new();
    // Pre-index all `lib/surface/**/__init__.yaml` files for `_COMMON_` inheritance resolution
    let mut common_yamls: BTreeMap<PathBuf, serde_yaml_ng::Value> = BTreeMap::new();
    for entry in WalkDir::new(surface_dir)
        .sort_by_file_name()
        .into_iter()
        .filter_map(|e| e.ok())
    {
        if entry.file_type().is_file()
            && entry.path().file_name().and_then(|s| s.to_str()) == Some("__init__.yaml")
            && let Some(dir) = entry.path().parent()
            && let Ok(raw) = fs::read_to_string(entry.path())
        {
            let cleaned = preprocess_gcloud_yaml(&raw);
            if let Ok(doc) = serde_yaml_ng::from_str::<serde_yaml_ng::Value>(&cleaned)
                && doc.is_mapping()
            {
                common_yamls.insert(dir.to_path_buf(), doc);
            }
        }
    }

    for entry in WalkDir::new(surface_dir)
        .sort_by_file_name()
        .into_iter()
        .filter_map(|e| e.ok())
    {
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        let fname = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        if fname.starts_with('_') {
            continue;
        }
        // Skip files directly inside _partials (they are loaded via their parent _PARTIALS_: true file)
        if path
            .components()
            .any(|c| c.as_os_str().to_string_lossy() == "_partials")
        {
            continue;
        }

        let rel = path.strip_prefix(surface_dir).unwrap_or(path);
        let parts: Vec<String> = rel
            .with_extension("")
            .components()
            .map(|c| c.as_os_str().to_string_lossy().replace('_', "-"))
            .collect();
        if parts.is_empty() {
            continue;
        }
        // Strip leading alpha/beta/preview directory if present
        let (forced_track, cmd_parts) = match parts[0].as_str() {
            "alpha" => (Some(ReleaseTrack::Alpha), &parts[1..]),
            "beta" => (Some(ReleaseTrack::Beta), &parts[1..]),
            "preview" => (Some(ReleaseTrack::Preview), &parts[1..]),
            _ => (None, &parts[..]),
        };
        if cmd_parts.is_empty() {
            continue;
        }
        let cmd_path = cmd_parts.join(" ");

        if ext == "yaml" {
            let Ok(raw) = fs::read_to_string(path) else {
                continue;
            };
            let mut docs_to_process: Vec<serde_yaml_ng::Value> = Vec::new();
            let parse_all_yaml_docs = |raw_yaml: &str, out: &mut Vec<serde_yaml_ng::Value>| {
                use serde::Deserialize;
                let cleaned = preprocess_gcloud_yaml(raw_yaml);
                for de in serde_yaml_ng::Deserializer::from_str(&cleaned) {
                    if let Ok(doc) = serde_yaml_ng::Value::deserialize(de)
                        && !doc.is_null()
                    {
                        out.push(doc);
                    }
                }
            };
            if raw.contains("_PARTIALS_: true") {
                if let Some(parent_dir) = path.parent() {
                    let partials_dir = parent_dir.join("_partials");
                    if partials_dir.is_dir() {
                        let prefix = format!("_{}_", fname);
                        if let Ok(rd) = fs::read_dir(&partials_dir) {
                            let mut partial_paths: Vec<PathBuf> = rd
                                .flatten()
                                .map(|pe| pe.path())
                                .filter(|p| {
                                    let pn = p
                                        .file_name()
                                        .map(|s| s.to_string_lossy().into_owned())
                                        .unwrap_or_default();
                                    // Require exact track suffix (`_<fname>_{ga|beta|alpha|preview}.yaml`)
                                    // so sibling commands like `_create_token_auth_user_ga.yaml` never
                                    // overwrite `_create_ga.yaml`.
                                    pn.strip_prefix(&prefix)
                                        .and_then(|s| s.strip_suffix(".yaml"))
                                        .is_some_and(|track_suf| {
                                            matches!(track_suf, "ga" | "beta" | "alpha" | "preview")
                                        })
                                })
                                .collect();
                            partial_paths.sort();
                            for pp in partial_paths {
                                if let Ok(praw) = fs::read_to_string(&pp) {
                                    parse_all_yaml_docs(&praw, &mut docs_to_process);
                                }
                            }
                        }
                    }
                }
            } else {
                parse_all_yaml_docs(&raw, &mut docs_to_process);
            }

            let mut items: Vec<serde_yaml_ng::Value> = Vec::new();
            let doc_dir = path.parent().unwrap_or(surface_dir);
            for doc in docs_to_process {
                let expanded_doc = expand_common_yaml(&doc, doc_dir, surface_dir, &common_yamls, 0);
                if let Some(seq) = expanded_doc.as_sequence() {
                    items.extend(seq.iter().cloned());
                } else if expanded_doc.is_mapping() {
                    items.push(expanded_doc);
                }
            }
            if items.is_empty() {
                continue;
            }

            for item in &items {
                let Some(map) = item.as_mapping() else {
                    continue;
                };
                let is_py = map
                    .get("is_python_command")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);

                let mut tracks = extract_tracks(map);
                if let Some(ft) = forced_track
                    && tracks.is_empty()
                {
                    tracks.push(ft);
                }
                if tracks.is_empty() {
                    tracks.push(ReleaseTrack::Ga);
                }

                let read_only = map
                    .get("hints")
                    .and_then(|h| h.as_mapping())
                    .and_then(|m| m.get("read_only"))
                    .and_then(|v| v.as_bool());

                let brief = map
                    .get("help_text")
                    .and_then(|h| h.as_mapping())
                    .and_then(|m| m.get("brief"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let description = map
                    .get("help_text")
                    .and_then(|h| h.as_mapping())
                    .and_then(|m| m.get("description"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let examples = map
                    .get("help_text")
                    .and_then(|h| h.as_mapping())
                    .and_then(|m| m.get("examples"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();

                let declarative = if !is_py {
                    extract_declarative(
                        map,
                        &cmd_path,
                        cmd_parts.last().map(|s| s.as_str()).unwrap_or(""),
                        &tracks,
                        yaml_refs,
                        explicit_no_repeat,
                    )
                } else {
                    None
                };

                let kind = if declarative.is_some() {
                    CommandKind::DeclarativeYaml
                } else {
                    CommandKind::PythonSurface
                };

                let already_seen_yaml = !seen_yaml_cmds.insert(cmd_path.clone());
                let new_is_ga = tracks.contains(&ReleaseTrack::Ga);
                let new_is_beta = tracks.contains(&ReleaseTrack::Beta);
                reg.commands
                    .entry(cmd_path.clone())
                    .and_modify(|existing| {
                        let existing_had_ga = already_seen_yaml
                            && existing.release_tracks.contains(&ReleaseTrack::Ga);
                        let prev_tracks = existing.release_tracks.clone();
                        if !already_seen_yaml {
                            // Authoritative YAML release_tracks replace any prior synthetic .py tracks
                            existing.release_tracks = tracks.clone();
                        } else {
                            for t in &tracks {
                                if !existing.release_tracks.contains(t) {
                                    existing.release_tracks.push(*t);
                                }
                            }
                        }
                        // Prefer GA > BETA > ALPHA/PREVIEW as primary declarative spec, while
                        // preserving per-track api_version and track-scoped params from all YAML docs.
                        let should_replace_decl = declarative.is_some()
                            && (existing.declarative.is_none()
                                || !already_seen_yaml
                                || new_is_ga
                                || (new_is_beta && !existing_had_ga));
                        if already_seen_yaml
                            && existing.declarative.is_some()
                            && let Some(mut incoming) = declarative.clone()
                        {
                            let mut current = existing.declarative.take().unwrap();
                            // Tag untagged params with their originating doc's release tracks
                            for p in &mut current.params {
                                if p.release_tracks.is_empty() {
                                    p.release_tracks = prev_tracks.clone();
                                }
                            }
                            for g in &mut current.groups {
                                if g.release_tracks.is_empty() {
                                    g.release_tracks = prev_tracks.clone();
                                }
                            }
                            for p in &mut incoming.params {
                                if p.release_tracks.is_empty() {
                                    p.release_tracks = tracks.clone();
                                }
                            }
                            for g in &mut incoming.groups {
                                if g.release_tracks.is_empty() {
                                    g.release_tracks = tracks.clone();
                                }
                            }
                            let (mut primary, secondary) = if should_replace_decl {
                                (incoming, current)
                            } else {
                                (current, incoming)
                            };
                            for dt in secondary.declarative_tracks {
                                if !primary.declarative_tracks.contains(&dt) {
                                    primary.declarative_tracks.push(dt);
                                }
                            }
                            for (t, ver) in secondary.track_api_versions {
                                primary.track_api_versions.entry(t).or_insert(ver);
                            }
                            for (t, coll) in secondary.track_collections {
                                primary.track_collections.entry(t).or_insert(coll);
                            }
                            for (t, fmt) in secondary.track_output_formats {
                                primary.track_output_formats.entry(t).or_insert(fmt);
                            }
                            for (t, rref) in secondary.track_resource_refs {
                                primary.track_resource_refs.entry(t).or_insert(rref);
                            }
                            for (t, rinline) in secondary.track_resource_inlines {
                                primary.track_resource_inlines.entry(t).or_insert(rinline);
                            }
                            for (t, acoll) in secondary.track_async_collections {
                                primary.track_async_collections.entry(t).or_insert(acoll);
                            }
                            for (t, sf_map) in secondary.track_static_fields {
                                primary.track_static_fields.entry(t).or_insert(sf_map);
                            }
                            for (t, ver) in secondary.track_iam_policy_versions {
                                primary.track_iam_policy_versions.entry(t).or_insert(ver);
                            }
                            if primary.iam_get_policy_version_path.is_none() {
                                primary.iam_get_policy_version_path =
                                    secondary.iam_get_policy_version_path;
                            }
                            if primary.iam_set_policy_request_path.is_none() {
                                primary.iam_set_policy_request_path =
                                    secondary.iam_set_policy_request_path;
                            }
                            for (k, v) in secondary.arg_dict_specs {
                                primary.arg_dict_specs.entry(k).or_insert(v);
                            }
                            for (k, v) in secondary.arg_object_schemas {
                                primary.arg_object_schemas.entry(k).or_insert(v);
                            }
                            if !secondary.async_extract_resource_result {
                                primary.async_extract_resource_result = false;
                            }
                            for ac in secondary.alt_collections {
                                if ac != primary.collection
                                    && !primary.alt_collections.contains(&ac)
                                {
                                    primary.alt_collections.push(ac);
                                }
                            }
                            for p in secondary.params {
                                push_or_merge_param(&mut primary.params, p);
                            }
                            for g in secondary.groups {
                                if !primary.groups.contains(&g) {
                                    primary.groups.push(g);
                                }
                            }
                            existing.declarative = Some(primary);
                            existing.kind = CommandKind::DeclarativeYaml;
                        } else if should_replace_decl {
                            if !already_seen_yaml
                                && existing.kind == CommandKind::SynthesizedPython
                                && let Some(old_py) = existing.declarative.take()
                            {
                                prior_py_decls.insert(cmd_path.clone(), old_py);
                            }
                            existing.declarative = declarative.clone();
                            existing.kind = CommandKind::DeclarativeYaml;
                        } else if is_py && let Some(ref mut current) = existing.declarative {
                            // Mixed multi-doc YAML: an earlier doc was declarative (e.g. ALPHA)
                            // and this doc is `is_python_command: true` (e.g. BETA/GA).
                            // Scope existing untagged YAML params/groups strictly to declarative_tracks
                            // so ALPHA YAML specs never leak into BETA/GA Python tracks, while keeping
                            // universal implicit IAM parameters (`policy-file`, `member`, `role`, `condition`, `all`).
                            let decl_tracks = if current.declarative_tracks.is_empty() {
                                prev_tracks.clone()
                            } else {
                                current.declarative_tracks.clone()
                            };
                            current.declarative_tracks = decl_tracks.clone();
                            let is_iam_cmd = matches!(
                                current.command_type.as_deref(),
                                Some(
                                    "SET_IAM_POLICY"
                                        | "ADD_IAM_POLICY_BINDING"
                                        | "REMOVE_IAM_POLICY_BINDING"
                                )
                            );
                            for p in &mut current.params {
                                let keep_all_tracks = p.api_field == "__policy_file__"
                                    || (is_iam_cmd
                                        && matches!(
                                            p.arg_name.as_str(),
                                            "member" | "role" | "condition" | "all"
                                        ));
                                if p.release_tracks.is_empty() && !keep_all_tracks {
                                    p.release_tracks = decl_tracks.clone();
                                }
                            }
                            for g in &mut current.groups {
                                if g.release_tracks.is_empty() {
                                    g.release_tracks = decl_tracks.clone();
                                }
                            }
                            // R21-S2-14 + R24-S2-12: If the sibling `.py` was processed BEFORE this `.yaml`,
                            // restore its synthesized API version/collection/params onto the
                            // `is_python_command: true` tracks ONLY when the synthesized collection matches
                            // the YAML's resource noun and the synthesized API version actually exposes the method.
                            if let Some(py_saved) = prior_py_decls.get(&cmd_path) {
                                let py_only_tracks: Vec<ReleaseTrack> = tracks
                                    .iter()
                                    .copied()
                                    .filter(|t| !decl_tracks.contains(t))
                                    .collect();
                                let same_leaf_coll = py_saved.collection.rsplit('.').next()
                                    == current.collection.rsplit('.').next();
                                let candidate_coll = if same_leaf_coll {
                                    &py_saved.collection
                                } else {
                                    &current.collection
                                };
                                let api_name =
                                    candidate_coll.split('.').next().unwrap_or(candidate_coll);
                                let method_id = format!("{candidate_coll}.{}", current.method);
                                for &t in &py_only_tracks {
                                    let chosen_ver =
                                        if matches!(t, ReleaseTrack::Ga | ReleaseTrack::Beta)
                                            && py_saved
                                                .api_version
                                                .as_deref()
                                                .is_some_and(|v| v.contains("alpha"))
                                            && reg
                                                .apis
                                                .get(&format!("{api_name}/v1"))
                                                .is_some_and(|a| a.methods.contains_key(&method_id))
                                        {
                                            Some("v1".to_string())
                                        } else {
                                            py_saved.api_version.clone().filter(|v| {
                                                reg.apis
                                                    .get(&format!("{api_name}/{v}"))
                                                    .is_some_and(|a| {
                                                        a.methods.contains_key(&method_id)
                                                    })
                                            })
                                        };
                                    if let Some(v) = chosen_ver {
                                        current.track_api_versions.insert(t, v);
                                    }
                                    if same_leaf_coll {
                                        current
                                            .track_collections
                                            .insert(t, py_saved.collection.clone());
                                    }
                                }
                                if !py_only_tracks.is_empty() {
                                    for mut p in py_saved.params.clone() {
                                        p.release_tracks = py_only_tracks.clone();
                                        push_or_merge_param(&mut current.params, p);
                                    }
                                }
                            }
                        }
                        if existing.brief.is_empty() && !brief.is_empty() {
                            existing.brief = brief.clone();
                        }
                    })
                    .or_insert_with(|| CommandEntry {
                        path: cmd_path.clone(),
                        release_tracks: tracks,
                        public_tracks: Vec::new(),
                        kind,
                        brief,
                        description,
                        examples,
                        read_only,
                        declarative,
                    });
            }
        } else if ext == "py" {
            let py_src = fs::read_to_string(path).unwrap_or_default();
            let (py_brief, py_format, py_params, py_decl) =
                synthesize_python_command(cmd_parts, &py_src, reg);
            let (dh_brief, py_desc, py_examples) = extract_python_detailed_help(&py_src);
            let py_brief = if !dh_brief.is_empty() {
                dh_brief
            } else {
                py_brief
            };

            let tracks = match forced_track {
                Some(t) => vec![t],
                None => extract_python_release_tracks(&py_src).unwrap_or_else(|| {
                    vec![
                        ReleaseTrack::Ga,
                        ReleaseTrack::Beta,
                        ReleaseTrack::Alpha,
                        ReleaseTrack::Preview,
                    ]
                }),
            };
            let kind = if py_decl.is_some() {
                CommandKind::SynthesizedPython
            } else {
                CommandKind::PythonSurface
            };
            let is_yaml_authoritative = seen_yaml_cmds.contains(&cmd_path);

            reg.commands
                .entry(cmd_path.clone())
                .and_modify(|existing| {
                    if !is_yaml_authoritative {
                        for t in &tracks {
                            if !existing.release_tracks.contains(t) {
                                existing.release_tracks.push(*t);
                            }
                        }
                    }
                    if existing.declarative.is_none()
                        && let Some(ref d) = py_decl
                    {
                        existing.declarative = Some(d.clone());
                        existing.kind = CommandKind::SynthesizedPython;
                    } else if let Some(ref mut existing_decl) = existing.declarative
                        && !existing_decl.declarative_tracks.is_empty()
                    {
                        // Mixed multi-doc YAML (`ALPHA` YAML + `BETA`/`GA` `is_python_command: true`):
                        // attach synthesized Python API version/collection/params ONLY to the
                        // non-declarative tracks so GA/BETA never inherit ALPHA's v1alpha1 spec.
                        let py_only_tracks: Vec<ReleaseTrack> = existing
                            .release_tracks
                            .iter()
                            .copied()
                            .filter(|t| !existing_decl.declarative_tracks.contains(t))
                            .collect();
                        if !py_only_tracks.is_empty() {
                            if let Some(ref d) = py_decl {
                                let api_name =
                                    d.collection.split('.').next().unwrap_or(&d.collection);
                                let method_id = format!("{}.{}", d.collection, d.method);
                                for &t in &py_only_tracks {
                                    let chosen_ver =
                                        if matches!(t, ReleaseTrack::Ga | ReleaseTrack::Beta)
                                            && d.api_version
                                                .as_deref()
                                                .is_some_and(|v| v.contains("alpha"))
                                            && reg
                                                .apis
                                                .get(&format!("{api_name}/v1"))
                                                .is_some_and(|a| a.methods.contains_key(&method_id))
                                        {
                                            Some("v1".to_string())
                                        } else {
                                            d.api_version.clone()
                                        };
                                    if let Some(v) = chosen_ver {
                                        existing_decl.track_api_versions.insert(t, v);
                                    }
                                    existing_decl
                                        .track_collections
                                        .insert(t, d.collection.clone());
                                }
                            }
                            for mut p in py_params.clone() {
                                p.release_tracks = py_only_tracks.clone();
                                push_or_merge_param(&mut existing_decl.params, p);
                            }
                        }
                    }
                    if existing.brief.is_empty() && !py_brief.is_empty() {
                        existing.brief = py_brief.clone();
                    }
                    if existing.description.is_empty() && !py_desc.is_empty() {
                        existing.description = py_desc.clone();
                    }
                    if existing.examples.is_empty() && !py_examples.is_empty() {
                        existing.examples = py_examples.clone();
                    }
                })
                .or_insert_with(|| {
                    let mut decl = py_decl;
                    if let Some(ref mut d) = decl {
                        if d.output_format.is_none() {
                            d.output_format = py_format.clone();
                        }
                        if d.params.is_empty() {
                            d.params = py_params.clone();
                        }
                    }
                    CommandEntry {
                        path: cmd_path,
                        release_tracks: tracks,
                        public_tracks: Vec::new(),
                        kind,
                        brief: py_brief,
                        description: py_desc,
                        examples: py_examples,
                        read_only: None,
                        declarative: decl,
                    }
                });
        }
    }

    // Mirror the 4 upstream `loader.AddModule(...)` surface aliases in `gcloud_main.py:166-197`
    let aliases: Vec<(&str, &str, Option<Vec<ReleaseTrack>>)> = vec![
        ("container fleet", "container hub", None),
        ("bigtable instances tables", "bigtable tables", None),
        ("migration vms", "compute migration", None),
        (
            "app-lifecycle-manager flags",
            "saas-runtime flags",
            Some(vec![ReleaseTrack::Alpha, ReleaseTrack::Beta]),
        ),
        (
            "app-lifecycle-manager releases",
            "saas-runtime releases",
            Some(vec![ReleaseTrack::Alpha, ReleaseTrack::Beta]),
        ),
        (
            "app-lifecycle-manager rollout-kinds",
            "saas-runtime rollout-kinds",
            Some(vec![ReleaseTrack::Alpha, ReleaseTrack::Beta]),
        ),
        (
            "app-lifecycle-manager rollouts",
            "saas-runtime rollouts",
            Some(vec![ReleaseTrack::Alpha, ReleaseTrack::Beta]),
        ),
        (
            "app-lifecycle-manager saas",
            "saas-runtime saas",
            Some(vec![ReleaseTrack::Alpha, ReleaseTrack::Beta]),
        ),
        (
            "app-lifecycle-manager tenants",
            "saas-runtime tenants",
            Some(vec![ReleaseTrack::Alpha, ReleaseTrack::Beta]),
        ),
        (
            "app-lifecycle-manager unit-kinds",
            "saas-runtime unit-kinds",
            Some(vec![ReleaseTrack::Alpha, ReleaseTrack::Beta]),
        ),
        (
            "app-lifecycle-manager unit-operations",
            "saas-runtime unit-operations",
            Some(vec![ReleaseTrack::Alpha, ReleaseTrack::Beta]),
        ),
        (
            "app-lifecycle-manager units",
            "saas-runtime units",
            Some(vec![ReleaseTrack::Alpha, ReleaseTrack::Beta]),
        ),
    ];
    let mut cloned_entries: Vec<(String, CommandEntry)> = Vec::new();
    for (src_pfx, dst_pfx, track_filter) in &aliases {
        let src_space = format!("{src_pfx} ");
        for (k, entry) in &reg.commands {
            let new_path = if k == src_pfx {
                dst_pfx.to_string()
            } else if let Some(rest) = k.strip_prefix(&src_space) {
                format!("{dst_pfx} {rest}")
            } else {
                continue;
            };
            if reg.commands.contains_key(&new_path) {
                continue;
            }
            let mut cloned = entry.clone();
            cloned.path = new_path.clone();
            if let Some(allowed) = track_filter {
                cloned.release_tracks.retain(|t| allowed.contains(t));
                if cloned.release_tracks.is_empty() {
                    continue;
                }
            }
            cloned_entries.push((new_path, cloned));
        }
    }
    for (k, v) in cloned_entries {
        reg.commands.entry(k).or_insert(v);
    }

    Ok(())
}

fn extract_python_release_tracks(py_src: &str) -> Option<Vec<ReleaseTrack>> {
    let mut tracks = Vec::new();
    let mut search = py_src;
    while let Some(pos) = search.find("ReleaseTracks(") {
        let after = &search[pos + "ReleaseTracks(".len()..];
        let end = after.find(')').unwrap_or(after.len());
        let body = &after[..end];
        for (needle, tr) in [
            ("ReleaseTrack.GA", ReleaseTrack::Ga),
            ("ReleaseTrack.BETA", ReleaseTrack::Beta),
            ("ReleaseTrack.ALPHA", ReleaseTrack::Alpha),
            ("ReleaseTrack.PREVIEW", ReleaseTrack::Preview),
        ] {
            if body.contains(needle) && !tracks.contains(&tr) {
                tracks.push(tr);
            }
        }
        search = &after[end..];
    }
    if tracks.is_empty() {
        None
    } else {
        Some(tracks)
    }
}

fn extract_tracks(map: &serde_yaml_ng::Mapping) -> Vec<ReleaseTrack> {
    let mut tracks = Vec::new();
    if let Some(seq) = map.get("release_tracks").and_then(|v| v.as_sequence()) {
        for item in seq {
            if let Some(s) = item.as_str()
                && let Some(t) = ReleaseTrack::from_str_upper(s)
                && !tracks.contains(&t)
            {
                tracks.push(t);
            }
        }
    }
    tracks
}

fn infer_default_method(cmd_leaf: &str) -> String {
    match cmd_leaf {
        "list" => "list".to_string(),
        "describe" | "get" => "get".to_string(),
        "create" => "create".to_string(),
        "delete" => "delete".to_string(),
        "update" => "patch".to_string(),
        "get-iam-policy" => "getIamPolicy".to_string(),
        "set-iam-policy" => "setIamPolicy".to_string(),
        other => to_camel_case(other),
    }
}

fn track_keys_for(tracks: &[ReleaseTrack]) -> &'static [&'static str] {
    if tracks.contains(&ReleaseTrack::Ga) {
        &["GA"]
    } else if tracks.contains(&ReleaseTrack::Beta) {
        &["BETA", "ALPHA", "PREVIEW"]
    } else if tracks.contains(&ReleaseTrack::Alpha) {
        &["ALPHA", "PREVIEW"]
    } else {
        &["PREVIEW"]
    }
}

fn lookup_req_track_or_top<'a>(
    req: &'a serde_yaml_ng::Mapping,
    tracks: &[ReleaseTrack],
    key: &str,
) -> Option<&'a serde_yaml_ng::Value> {
    for tk in track_keys_for(tracks) {
        if let Some(v) = req
            .get(*tk)
            .and_then(|m| m.as_mapping())
            .and_then(|m| m.get(key))
        {
            return Some(v);
        }
    }
    req.get(key)
}

fn extract_declarative(
    map: &serde_yaml_ng::Mapping,
    cmd_path: &str,
    cmd_leaf: &str,
    tracks: &[ReleaseTrack],
    yaml_refs: &BTreeMap<String, serde_yaml_ng::Value>,
    explicit_no_repeat: &mut BTreeSet<(String, String)>,
) -> Option<DeclarativeCommandSpec> {
    let req = map.get("request")?.as_mapping()?;
    let (collection, alt_collections) = {
        let val = lookup_req_track_or_top(req, tracks, "collection")?;
        if let Some(s) = val.as_str() {
            (s.to_string(), Vec::new())
        } else {
            let seq = val.as_sequence()?;
            let mut all: Vec<String> = seq
                .iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect();
            if all.is_empty() {
                return None;
            }
            let first = all.remove(0);
            (first, all)
        }
    };
    let api_version = lookup_req_track_or_top(req, tracks, "api_version")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let mut track_api_versions: BTreeMap<ReleaseTrack, String> = BTreeMap::new();
    for (tk_key, tk_enum) in [
        ("GA", ReleaseTrack::Ga),
        ("BETA", ReleaseTrack::Beta),
        ("ALPHA", ReleaseTrack::Alpha),
        ("PREVIEW", ReleaseTrack::Preview),
    ] {
        if let Some(v) = req
            .get(tk_key)
            .and_then(|v| v.as_mapping())
            .and_then(|m| m.get("api_version"))
            .and_then(|v| v.as_str())
        {
            track_api_versions.insert(tk_enum, v.to_string());
        }
    }
    if let Some(ref fallback_ver) = api_version {
        for &t in tracks {
            track_api_versions
                .entry(t)
                .or_insert_with(|| fallback_ver.clone());
        }
    }
    let command_type = map
        .get("command_type")
        .and_then(|v| v.as_str())
        .map(|s| s.to_ascii_uppercase())
        .or_else(|| match cmd_leaf {
            "create" => Some("CREATE".to_string()),
            "update" => Some("UPDATE".to_string()),
            "describe" => Some("DESCRIBE".to_string()),
            "list" => Some("LIST".to_string()),
            "get-iam-policy" => Some("GET_IAM_POLICY".to_string()),
            "set-iam-policy" => Some("SET_IAM_POLICY".to_string()),
            "add-iam-policy-binding" => Some("ADD_IAM_POLICY_BINDING".to_string()),
            "remove-iam-policy-binding" => Some("REMOVE_IAM_POLICY_BINDING".to_string()),
            "delete" => Some("DELETE".to_string()),
            "wait" => Some("WAIT".to_string()),
            "import" => Some("IMPORT".to_string()),
            "export" => Some("EXPORT".to_string()),
            "config-export" => Some("CONFIG_EXPORT".to_string()),
            _ => None,
        });
    let method = lookup_req_track_or_top(req, tracks, "method")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .or_else(|| {
            command_type.as_deref().and_then(|ct| match ct {
                "CREATE" => Some("create".to_string()),
                "UPDATE" | "IMPORT" => Some("patch".to_string()),
                "LIST" => Some("list".to_string()),
                "DESCRIBE" | "EXPORT" => Some("get".to_string()),
                "DELETE" => Some("delete".to_string()),
                "GET_IAM_POLICY" | "ADD_IAM_POLICY_BINDING" | "REMOVE_IAM_POLICY_BINDING" => {
                    Some("getIamPolicy".to_string())
                }
                "SET_IAM_POLICY" => Some("setIamPolicy".to_string()),
                "WAIT" => Some("get".to_string()),
                _ => None,
            })
        })
        .unwrap_or_else(|| infer_default_method(cmd_leaf));
    let disable_paging_flags = map
        .get("generic")
        .and_then(|v| v.as_mapping())
        .and_then(|m| m.get("disable_paging_flags"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let is_list = !disable_paging_flags
        && match command_type.as_deref() {
            Some("LIST") => true,
            Some(_) => false,
            None => {
                method == "list"
                    || method == "aggregatedList"
                    || method == "search"
                    || method.starts_with("list")
                    || cmd_leaf == "list"
                    || cmd_leaf.starts_with("list-")
                    || cmd_leaf == "search"
            }
        };

    let mut static_fields = BTreeMap::new();
    if let Some(sf) =
        lookup_req_track_or_top(req, tracks, "static_fields").and_then(|v| v.as_mapping())
    {
        for (k, v) in sf {
            if let (Some(ks), Ok(jv)) = (k.as_str(), serde_json::to_value(v))
                && let Ok(js) = serde_json::to_string(&jv)
            {
                static_fields.insert(ks.to_string(), js);
            }
        }
    }
    let mut track_static_fields: BTreeMap<ReleaseTrack, BTreeMap<String, String>> = BTreeMap::new();
    for &t in tracks {
        let tk = match t {
            ReleaseTrack::Ga => "GA",
            ReleaseTrack::Beta => "BETA",
            ReleaseTrack::Alpha => "ALPHA",
            ReleaseTrack::Preview => "PREVIEW",
        };
        let mut t_sf = BTreeMap::new();
        if let Some(top_sf) = req.get("static_fields").and_then(|v| v.as_mapping()) {
            for (k, v) in top_sf {
                if let (Some(ks), Ok(jv)) = (k.as_str(), serde_json::to_value(v))
                    && let Ok(js) = serde_json::to_string(&jv)
                {
                    t_sf.insert(ks.to_string(), js);
                }
            }
        }
        if let Some(per_sf) = req
            .get(tk)
            .and_then(|v| v.as_mapping())
            .and_then(|m| m.get("static_fields"))
            .and_then(|v| v.as_mapping())
        {
            for (k, v) in per_sf {
                if let (Some(ks), Ok(jv)) = (k.as_str(), serde_json::to_value(v))
                    && let Ok(js) = serde_json::to_string(&jv)
                {
                    t_sf.insert(ks.to_string(), js);
                }
            }
        }
        if !t_sf.is_empty() {
            track_static_fields.insert(t, t_sf);
        }
    }

    let mut resource_ref = None;
    let mut resource_inline = None;
    // In upstream yaml_command_schema.py, `arguments.resource` is the parent resource on standard LIST
    // commands and defaults to non-positional, EXCEPT when the resource IS the target collection itself
    // (e.g. `listRevisions`, `listDisks`, `listCleanupPolicies`) where it defaults to positional.
    let mut resource_is_positional = !is_list;
    let mut explicit_is_positional = false;
    let mut has_additional_arguments_hook = false;
    let mut spec_request_id_field: Option<String> = None;
    let mut removed_flags: Vec<String> = Vec::new();
    let mut params = Vec::new();
    let mut groups: Vec<ArgumentGroupConstraint> = Vec::new();
    let mut track_resource_refs: BTreeMap<ReleaseTrack, String> = BTreeMap::new();
    let mut track_resource_inlines: BTreeMap<ReleaseTrack, ResourceSpec> = BTreeMap::new();
    let track_key_str = |t: ReleaseTrack| -> &'static str {
        match t {
            ReleaseTrack::Ga => "GA",
            ReleaseTrack::Beta => "BETA",
            ReleaseTrack::Alpha => "ALPHA",
            ReleaseTrack::Preview => "PREVIEW",
        }
    };

    let mut excluded_flags: Vec<String> = Vec::new();
    let mut arg_dict_specs: BTreeMap<String, Vec<ArgDictSpecField>> = BTreeMap::new();
    let mut arg_object_schemas: BTreeMap<String, Vec<ArgObjectFieldSchema>> = BTreeMap::new();
    if let Some(args) = map.get("arguments").and_then(|v| v.as_mapping()) {
        has_additional_arguments_hook = args.get("additional_arguments_hook").is_some();
        if let Some(ex_seq) = args.get("exclude").and_then(|v| v.as_sequence()) {
            for ex in ex_seq {
                if let Some(s) = ex.as_str() {
                    let norm = s.trim_start_matches('-').replace('_', "-");
                    if !excluded_flags.contains(&norm) {
                        excluded_flags.push(norm);
                    }
                }
            }
        }
        if let Some(res) = args.get("resource").and_then(|v| v.as_mapping()) {
            if let Some(pos) = res.get("is_positional").and_then(|v| v.as_bool()) {
                resource_is_positional = pos;
                explicit_is_positional = true;
            }
            if let Some(rf) = res.get("request_id_field").and_then(|v| v.as_str()) {
                spec_request_id_field = Some(rf.to_string());
            }
            if let Some(rseq) = res.get("removed_flags").and_then(|v| v.as_sequence()) {
                for rf in rseq {
                    if let Some(s) = rf.as_str() {
                        removed_flags.push(s.replace('_', "-"));
                    }
                }
            }
            if let Some(spec) = lookup_req_track_or_top(res, tracks, "spec") {
                if let Some(s) = spec.as_str() {
                    if let Some(stripped) = s.strip_prefix("__REF__:") {
                        resource_ref = Some(stripped.to_string());
                    }
                } else {
                    resource_inline = extract_resource_spec(spec);
                }
            }
            for &t in tracks {
                let tk = track_key_str(t);
                let t_spec = res
                    .get(tk)
                    .and_then(|v| v.as_mapping())
                    .and_then(|m| m.get("spec"))
                    .or_else(|| res.get("spec"));
                if let Some(spec) = t_spec {
                    if let Some(s) = spec.as_str() {
                        if let Some(stripped) = s.strip_prefix("__REF__:") {
                            track_resource_refs.insert(t, stripped.to_string());
                        }
                    } else if let Some(ri) = extract_resource_spec(spec) {
                        track_resource_inlines.insert(t, ri);
                    }
                }
            }
        }
        if let Some(pseq) = args.get("params").and_then(|v| v.as_sequence()) {
            // Check for autogen primary resource (or parent resource_spec) inside params
            let mut primary_param_idx: Option<usize> = None;
            for (pidx, p) in pseq.iter().enumerate() {
                if let Some(pmap) = p.as_mapping() {
                    let is_primary = pmap
                        .get("is_primary_resource")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    let has_res_spec = pmap.get("resource_spec").is_some();
                    if is_primary
                        || (has_res_spec && resource_ref.is_none() && resource_inline.is_none())
                    {
                        primary_param_idx = Some(pidx);
                        if let Some(pos) = pmap.get("is_positional").and_then(|v| v.as_bool()) {
                            resource_is_positional = pos;
                            explicit_is_positional = true;
                        }
                        if spec_request_id_field.is_none()
                            && let Some(rf) = pmap.get("request_id_field").and_then(|v| v.as_str())
                        {
                            spec_request_id_field = Some(rf.to_string());
                        }
                        if let Some(rseq) = pmap.get("removed_flags").and_then(|v| v.as_sequence())
                        {
                            for rf in rseq {
                                if let Some(s) = rf.as_str() {
                                    removed_flags.push(s.replace('_', "-"));
                                }
                            }
                        }
                        if let Some(spec) = pmap.get("resource_spec") {
                            if let Some(s) = spec.as_str() {
                                if let Some(stripped) = s.strip_prefix("__REF__:") {
                                    resource_ref = Some(stripped.to_string());
                                }
                            } else {
                                resource_inline = extract_resource_spec(spec);
                            }
                        }
                    }
                }
            }
            let mut aux_params: Vec<DeclarativeParam> = Vec::new();
            collect_params(
                pseq,
                yaml_refs,
                cmd_path,
                &[],
                tracks,
                false,
                0,
                explicit_no_repeat,
                &mut params,
                &mut aux_params,
                &mut groups,
                &mut arg_dict_specs,
                &mut arg_object_schemas,
                &mut removed_flags,
            );
            for ap in aux_params {
                if !params.iter().any(|p| p.arg_name == ap.arg_name) {
                    push_or_merge_param(&mut params, ap);
                }
            }
            // R25-S2-4 + R27-S2-1: Upstream `ConceptParser` (`concepts.py:576-605`) demotes a
            // primary resource's anchor from positional to `--<anchor>` whenever a *secondary*
            // resource param shares that same anchor attribute. Skip `pidx == primary_param_idx`
            // so primary resources that omit `is_primary_resource: true` never self-demote!
            if resource_is_positional {
                let primary_rs = resource_inline.clone().or_else(|| {
                    resource_ref
                        .as_deref()
                        .and_then(|rk| resolve_yaml_ref(yaml_refs, rk))
                        .and_then(extract_resource_spec)
                });
                if let Some(prs) = primary_rs
                    && let Some(leaf_attr) = prs
                        .leaf_attribute
                        .as_deref()
                        .or_else(|| prs.attributes.last().map(|a| a.attribute_name.as_str()))
                {
                    let mut shared_anchor = false;
                    for (pidx, p) in pseq.iter().enumerate() {
                        if Some(pidx) == primary_param_idx {
                            continue;
                        }
                        if let Some(pmap) = p.as_mapping()
                            && !pmap
                                .get("is_primary_resource")
                                .and_then(|v| v.as_bool())
                                .unwrap_or(false)
                            && let Some(sec_rs_val) = pmap.get("resource_spec")
                        {
                            let sec_rs = if let Some(s) = sec_rs_val.as_str() {
                                s.strip_prefix("__REF__:")
                                    .and_then(|rk| resolve_yaml_ref(yaml_refs, rk))
                                    .and_then(extract_resource_spec)
                            } else {
                                extract_resource_spec(sec_rs_val)
                            };
                            if let Some(srs) = sec_rs
                                && srs.attributes.iter().any(|a| a.attribute_name == leaf_attr)
                            {
                                shared_anchor = true;
                                break;
                            }
                        }
                    }
                    if shared_anchor {
                        resource_is_positional = false;
                    }
                }
            }
        }
        if let Some(labels_cfg) = args.get("labels").and_then(|v| v.as_mapping()) {
            let api_field = labels_cfg
                .get("api_field")
                .and_then(|v| v.as_str())
                .unwrap_or("labels")
                .to_string();
            let push_if_missing = |params: &mut Vec<DeclarativeParam>,
                                   arg_name: &str,
                                   field: &str,
                                   ptype: &str,
                                   repeated: bool,
                                   append: bool| {
                if !params.iter().any(|p| p.arg_name == arg_name) {
                    params.push(DeclarativeParam {
                        arg_name: arg_name.to_string(),
                        api_field: field.to_string(),
                        required: false,
                        repeated,
                        append,
                        param_type: ptype.to_string(),
                        default_value: None,
                        help_text: String::new(),
                        choices: BTreeMap::new(),
                        is_positional: false,
                        hidden: false,
                        secondary_collection: None,
                        secondary_resource_method_param: None,
                        processor: None,
                        release_tracks: Vec::new(),
                        ..Default::default()
                    });
                }
            };
            if matches!(cmd_leaf, "update" | "edit" | "modify") {
                let upd_field = format!("__update_map__:{api_field}");
                let rm_field = format!("__remove_map__:{api_field}");
                let clr_field = format!("__clear_map__:{api_field}");
                push_if_missing(
                    &mut params,
                    "update-labels",
                    &upd_field,
                    "dict",
                    false,
                    true,
                );
                push_if_missing(&mut params, "remove-labels", &rm_field, "str", true, true);
                push_if_missing(
                    &mut params,
                    "clear-labels",
                    &clr_field,
                    "bool",
                    false,
                    false,
                );
            } else {
                push_if_missing(&mut params, "labels", &api_field, "dict", false, false);
            }
        }
    }

    // R16-S2-8: On LIST commands where `is_positional` was omitted, if the resource spec
    // points to the target `request.collection` itself (e.g. `pubsub schemas list-revisions`,
    // `compute storage-pools list-disks`), it is positional, not a parent flag.
    if is_list && !explicit_is_positional {
        let resolved_res_coll: Option<String> = resource_inline
            .as_ref()
            .map(|r| r.collection.clone())
            .or_else(|| {
                resource_ref
                    .as_deref()
                    .and_then(|rk| resolve_yaml_ref(yaml_refs, rk))
                    .and_then(extract_resource_spec)
                    .map(|r| r.collection)
            });
        if resolved_res_coll.as_deref() == Some(collection.as_str())
            && method != "list"
            && method != "aggregatedList"
        {
            resource_is_positional = true;
        }
    }

    // Register implicit command-type flags matching upstream `yaml_command_schema.py`:
    // SET_IAM_POLICY (required positional `policy-file`),
    // ADD/REMOVE_IAM_POLICY_BINDING (`--member`, `--role`, and `--condition`/`--condition-from-file`/`--all`
    // ONLY when `iam.enable_condition: true` on the active release track),
    // IMPORT (`--source`), EXPORT (`--destination`).
    {
        let push_implicit = |params: &mut Vec<DeclarativeParam>,
                             arg_name: &str,
                             api_field: &str,
                             required: bool,
                             ptype: &str,
                             is_positional: bool,
                             param_tracks: Vec<ReleaseTrack>| {
            if !params
                .iter()
                .any(|p| p.arg_name == arg_name && p.release_tracks == param_tracks)
            {
                params.push(DeclarativeParam {
                    arg_name: arg_name.to_string(),
                    api_field: api_field.to_string(),
                    required,
                    repeated: false,
                    append: false,
                    param_type: ptype.to_string(),
                    default_value: None,
                    help_text: String::new(),
                    choices: BTreeMap::new(),
                    is_positional,
                    hidden: false,
                    secondary_collection: None,
                    secondary_resource_method_param: None,
                    processor: None,
                    release_tracks: param_tracks,
                    ..Default::default()
                });
            }
        };
        let ct = command_type.as_deref().unwrap_or("");
        let iam_map = map.get("iam").and_then(|v| v.as_mapping());
        let lookup_track_iam_field =
            |t: ReleaseTrack, field: &str| -> Option<&serde_yaml_ng::Value> {
                let tk = track_key_str(t);
                map.get(tk)
                    .and_then(|v| v.as_mapping())
                    .and_then(|tm| tm.get("iam"))
                    .and_then(|v| v.as_mapping())
                    .and_then(|im| im.get(field))
                    .or_else(|| {
                        iam_map.and_then(|m| {
                            m.get(tk)
                                .and_then(|v| v.as_mapping())
                                .and_then(|tm| tm.get(field))
                                .or_else(|| m.get(field))
                        })
                    })
            };
        let cond_tracks: Vec<ReleaseTrack> = tracks
            .iter()
            .copied()
            .filter(|&t| {
                lookup_track_iam_field(t, "enable_condition")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false)
            })
            .collect();
        let cond_param_tracks = if cond_tracks.len() == tracks.len() {
            Vec::new()
        } else {
            cond_tracks.clone()
        };
        if ct == "SET_IAM_POLICY" {
            push_implicit(
                &mut params,
                "policy-file",
                "__policy_file__",
                true,
                "str",
                true,
                Vec::new(),
            );
        } else if ct == "ADD_IAM_POLICY_BINDING" {
            push_implicit(&mut params, "member", "", true, "str", false, Vec::new());
            push_implicit(&mut params, "role", "", true, "str", false, Vec::new());
            if !cond_tracks.is_empty() {
                push_implicit(
                    &mut params,
                    "condition",
                    "",
                    false,
                    "dict",
                    false,
                    cond_param_tracks.clone(),
                );
                push_implicit(
                    &mut params,
                    "condition-from-file",
                    "",
                    false,
                    "str",
                    false,
                    cond_param_tracks.clone(),
                );
                groups.push(ArgumentGroupConstraint {
                    mutex: true,
                    required: false,
                    branches: vec![vec!["condition".into()], vec!["condition-from-file".into()]],
                    release_tracks: cond_param_tracks,
                    required_when_active: Vec::new(),
                });
            }
        } else if ct == "REMOVE_IAM_POLICY_BINDING" {
            push_implicit(&mut params, "member", "", true, "str", false, Vec::new());
            push_implicit(&mut params, "role", "", true, "str", false, Vec::new());
            if !cond_tracks.is_empty() {
                push_implicit(
                    &mut params,
                    "condition",
                    "",
                    false,
                    "dict",
                    false,
                    cond_param_tracks.clone(),
                );
                push_implicit(
                    &mut params,
                    "condition-from-file",
                    "",
                    false,
                    "str",
                    false,
                    cond_param_tracks.clone(),
                );
                push_implicit(
                    &mut params,
                    "all",
                    "",
                    false,
                    "bool",
                    false,
                    cond_param_tracks.clone(),
                );
                groups.push(ArgumentGroupConstraint {
                    mutex: true,
                    required: false,
                    branches: vec![
                        vec!["all".into()],
                        vec!["condition".into()],
                        vec!["condition-from-file".into()],
                    ],
                    release_tracks: cond_param_tracks,
                    required_when_active: Vec::new(),
                });
            }
        } else if ct == "IMPORT" {
            push_implicit(&mut params, "source", "", false, "str", false, Vec::new());
        } else if ct == "EXPORT" {
            push_implicit(
                &mut params,
                "destination",
                "",
                false,
                "str",
                false,
                Vec::new(),
            );
        }
    }

    let lookup_top_section_map = |section: &str| -> Option<&serde_yaml_ng::Mapping> {
        map.get(section).and_then(|v| v.as_mapping()).or_else(|| {
            for &t in tracks {
                if let Some(sm) = map
                    .get(track_key_str(t))
                    .and_then(|v| v.as_mapping())
                    .and_then(|tm| tm.get(section))
                    .and_then(|v| v.as_mapping())
                {
                    return Some(sm);
                }
            }
            None
        })
    };
    let output_map = lookup_top_section_map("output");
    let output_format = output_map
        .and_then(|m| lookup_req_track_or_top(m, tracks, "format"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string());
    let mut track_output_formats: BTreeMap<ReleaseTrack, String> = BTreeMap::new();
    if let Some(om) = output_map {
        for &t in tracks {
            if let Some(tf) = om
                .get(track_key_str(t))
                .and_then(|v| v.as_mapping())
                .and_then(|tm| tm.get("format"))
                .and_then(|v| v.as_str())
            {
                track_output_formats.insert(t, tf.trim().to_string());
            }
        }
    }
    let output_flatten: Vec<String> = output_map
        .and_then(|m| lookup_req_track_or_top(m, tracks, "flatten"))
        .and_then(|v| v.as_sequence())
        .map(|seq| {
            seq.iter()
                .filter_map(|x| x.as_str().map(|s| s.trim().to_string()))
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();

    let input_map = lookup_top_section_map("input");
    let default_continue = input_map
        .and_then(|m| lookup_req_track_or_top(m, tracks, "default_continue"))
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let confirmation_prompt = input_map
        .and_then(|m| lookup_req_track_or_top(m, tracks, "confirmation_prompt"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .or_else(|| {
            if command_type.as_deref() == Some("DELETE") {
                Some("You are about to delete {resource} [{__name__}]".to_string())
            } else {
                None
            }
        });

    let response_map = lookup_top_section_map("response");
    let response_id_field = response_map
        .and_then(|m| lookup_req_track_or_top(m, tracks, "id_field"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let response_result_attribute = response_map
        .and_then(|m| lookup_req_track_or_top(m, tracks, "result_attribute"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let response_error_map = response_map
        .and_then(|m| lookup_req_track_or_top(m, tracks, "error"))
        .and_then(|v| v.as_mapping());
    let response_error_field = response_error_map
        .and_then(|m| m.get("field"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let response_error_code_field = response_error_map
        .and_then(|m| m.get("code"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let response_error_message_field = response_error_map
        .and_then(|m| m.get("message"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    // R18-S2-3 & R19-S2-14: Honor YAML `request.regional_endpoint_compatibility: SUPPORTED|REQUIRED|NOT_SUPPORTED`
    let regional_endpoint_compatibility =
        lookup_req_track_or_top(req, tracks, "regional_endpoint_compatibility")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
    if let Some(ref compat) = regional_endpoint_compatibility
        && matches!(compat.as_str(), "SUPPORTED" | "REQUIRED")
        && !params.iter().any(|p| p.arg_name == "endpoint-mode")
    {
        let mut ep_choices = BTreeMap::new();
        for c in ["global", "regional", "regional-preferred"] {
            ep_choices.insert(c.to_string(), c.to_string());
        }
        params.push(DeclarativeParam {
            arg_name: "endpoint-mode".to_string(),
            api_field: String::new(),
            help_text: "Endpoint mode for regional endpoints.".to_string(),
            required: false,
            repeated: false,
            param_type: "str".to_string(),
            is_positional: false,
            default_value: None,
            choices: ep_choices,
            append: false,
            release_tracks: Vec::new(),
            hidden: false,
            secondary_collection: None,
            secondary_resource_method_param: None,
            processor: None,
            ..Default::default()
        });
    }

    // R18-S2-13: Emit upstream mutex groups for every `clearable: true` param family
    // (`--clear-X` vs `--remove-X`, and `--X` vs `--clear-X`/`--remove-X`/`--update-X`/`--add-X`).
    {
        let param_names: BTreeSet<String> = params.iter().map(|p| p.arg_name.clone()).collect();
        let clear_bases: Vec<(String, Vec<ReleaseTrack>)> = params
            .iter()
            .filter_map(|p| {
                p.arg_name
                    .strip_prefix("clear-")
                    .filter(|_| p.api_field.starts_with("__clear_"))
                    .map(|base| (base.to_string(), p.release_tracks.clone()))
            })
            .collect();
        for (base, rtracks) in clear_bases {
            let clr = format!("clear-{base}");
            let rem = format!("remove-{base}");
            let upd = format!("update-{base}");
            let add = format!("add-{base}");
            if param_names.contains(&rem) {
                groups.push(ArgumentGroupConstraint {
                    mutex: true,
                    required: false,
                    branches: vec![vec![clr.clone()], vec![rem.clone()]],
                    release_tracks: rtracks.clone(),
                    required_when_active: Vec::new(),
                });
            }
            if param_names.contains(&base) {
                for other in [&clr, &rem, &upd, &add] {
                    if param_names.contains(other) {
                        groups.push(ArgumentGroupConstraint {
                            mutex: true,
                            required: false,
                            branches: vec![vec![base.clone()], vec![other.clone()]],
                            release_tracks: rtracks.clone(),
                            required_when_active: Vec::new(),
                        });
                    }
                }
            }
        }
    }

    // R18-S2-16: Extract `request.resource_method_params` (present in 463+ YAML files)
    let mut resource_method_params: BTreeMap<String, String> = BTreeMap::new();
    if let Some(rmp) =
        lookup_req_track_or_top(req, tracks, "resource_method_params").and_then(|v| v.as_mapping())
    {
        for (k, v) in rmp {
            if let (Some(ks), Some(vs)) = (k.as_str(), v.as_str()) {
                resource_method_params.insert(ks.to_string(), vs.to_string());
            }
        }
    }

    // R18-S2-12 & R18-S2-16: Inspect `request.modify_request_hooks` for
    // `UseMaxRequestedPolicyVersion`, `add_name_to_payload`, and `SetRunNameInBody`.
    let mut hook_max_iam_ver: Option<u8> = None;
    let mut body_name_mode: Option<String> = None;
    if let Some(hooks) =
        lookup_req_track_or_top(req, tracks, "modify_request_hooks").and_then(|v| v.as_sequence())
    {
        for h in hooks {
            if let Some(hs) = h.as_str() {
                if hs.contains("UseMaxRequestedPolicyVersion") {
                    hook_max_iam_ver = Some(3);
                }
                if hs.contains("NameInBody") {
                    body_name_mode = Some("full".to_string());
                } else if hs.contains("add_name_to_payload")
                    || hs.contains("AddNameToPayload")
                    || hs.contains("SetNameInRequest")
                {
                    body_name_mode = Some("short".to_string());
                }
            }
        }
    }
    if body_name_mode.is_none()
        && collection.starts_with("compute.")
        && method == "insert"
        && resource_is_positional
    {
        body_name_mode = Some("short".to_string());
    }

    let iam_map_top = map.get("iam").and_then(|v| v.as_mapping());
    let lookup_iam_track_val = |t: ReleaseTrack, field: &str| -> Option<&serde_yaml_ng::Value> {
        let tk = track_key_str(t);
        map.get(tk)
            .and_then(|v| v.as_mapping())
            .and_then(|tm| tm.get("iam"))
            .and_then(|v| v.as_mapping())
            .and_then(|im| im.get(field))
            .or_else(|| {
                iam_map_top.and_then(|m| {
                    m.get(tk)
                        .and_then(|v| v.as_mapping())
                        .and_then(|tm| tm.get(field))
                        .or_else(|| m.get(field))
                })
            })
    };
    let mut track_iam_policy_versions: BTreeMap<ReleaseTrack, u8> = BTreeMap::new();
    for &t in tracks {
        if let Some(v) = lookup_iam_track_val(t, "policy_version")
            .and_then(|v| v.as_u64())
            .map(|n| n as u8)
            .or(hook_max_iam_ver)
        {
            track_iam_policy_versions.insert(t, v);
        }
    }
    let iam_policy_version = iam_map_top
        .and_then(|m| m.get("policy_version"))
        .and_then(|v| v.as_u64())
        .map(|n| n as u8)
        .or(hook_max_iam_ver);
    let iam_get_policy_version_path = iam_map_top
        .and_then(|m| lookup_req_track_or_top(m, tracks, "get_iam_policy_version_path"))
        .or_else(|| {
            tracks
                .iter()
                .find_map(|&t| lookup_iam_track_val(t, "get_iam_policy_version_path"))
        })
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let iam_set_policy_request_path = iam_map_top
        .and_then(|m| lookup_req_track_or_top(m, tracks, "set_iam_policy_request_path"))
        .or_else(|| {
            tracks
                .iter()
                .find_map(|&t| lookup_iam_track_val(t, "set_iam_policy_request_path"))
        })
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    let update_map = map.get("update").and_then(|v| v.as_mapping());
    let update_read_modify_update = update_map
        .and_then(|m| m.get("read_modify_update"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let update_disable_auto_field_mask = update_map
        .and_then(|m| m.get("disable_auto_field_mask"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let import_map = map.get("import").and_then(|v| v.as_mapping());
    let import_abort_if_equivalent = import_map
        .and_then(|m| m.get("abort_if_equivalent"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let import_create_if_not_exists = import_map
        .and_then(|m| m.get("create_if_not_exists"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let import_create_req = import_map
        .and_then(|m| m.get("create_request"))
        .and_then(|v| v.as_mapping());
    let import_create_method = import_create_req
        .and_then(|m| m.get("method"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let import_create_collection = import_create_req
        .and_then(|m| m.get("collection"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    let async_map = map.get("async").and_then(|v| v.as_mapping());
    let default_extract_result = !matches!(command_type.as_deref(), Some("DELETE" | "WAIT"));
    let async_extract_resource_result = async_map
        .and_then(|m| lookup_req_track_or_top(m, tracks, "extract_resource_result"))
        .and_then(|v| v.as_bool())
        .unwrap_or(default_extract_result);
    let async_result_attribute = async_map
        .and_then(|m| lookup_req_track_or_top(m, tracks, "result_attribute"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let async_method = async_map
        .and_then(|m| lookup_req_track_or_top(m, tracks, "method"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let async_api_version = async_map
        .and_then(|m| lookup_req_track_or_top(m, tracks, "api_version"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let async_request_issued_message = async_map
        .and_then(|m| lookup_req_track_or_top(m, tracks, "request_issued_message"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let disable_pagination = lookup_req_track_or_top(req, tracks, "disable_pagination")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let disable_resource_check = lookup_req_track_or_top(req, tracks, "disable_resource_check")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let display_resource_type = lookup_req_track_or_top(req, tracks, "display_resource_type")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let deprecate_map = map.get("deprecate").and_then(|v| v.as_mapping());
    let deprecate_is_removed = deprecate_map
        .and_then(|m| m.get("is_removed"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let deprecate_warning = deprecate_map
        .and_then(|m| m.get("warning"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let deprecate_error = deprecate_map
        .and_then(|m| m.get("error"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let async_collection = async_map
        .and_then(|m| lookup_req_track_or_top(m, tracks, "collection"))
        .and_then(|v| {
            v.as_str().map(|s| s.to_string()).or_else(|| {
                v.as_sequence()
                    .and_then(|seq| seq.first())
                    .and_then(|first| first.as_str())
                    .map(|s| s.to_string())
            })
        });

    let mut alt_collections = alt_collections;
    let mut track_collections: BTreeMap<ReleaseTrack, String> = BTreeMap::new();
    let mut track_async_collections: BTreeMap<ReleaseTrack, String> = BTreeMap::new();
    for &t in tracks {
        let tk = track_key_str(t);
        let t_coll = req
            .get(tk)
            .and_then(|v| v.as_mapping())
            .and_then(|m| m.get("collection"))
            .or_else(|| req.get("collection"));
        if let Some(v) = t_coll {
            if let Some(s) = v.as_str() {
                track_collections.insert(t, s.to_string());
            } else if let Some(seq) = v.as_sequence() {
                let mut all: Vec<String> = seq
                    .iter()
                    .filter_map(|x| x.as_str().map(|s| s.to_string()))
                    .collect();
                if !all.is_empty() {
                    let first = all.remove(0);
                    track_collections.insert(t, first);
                    for ac in all {
                        if ac != collection && !alt_collections.contains(&ac) {
                            alt_collections.push(ac);
                        }
                    }
                }
            }
        } else {
            track_collections.insert(t, collection.clone());
        }
        if !track_resource_refs.contains_key(&t) && !track_resource_inlines.contains_key(&t) {
            if let Some(ref rr) = resource_ref {
                track_resource_refs.insert(t, rr.clone());
            } else if let Some(ref ri) = resource_inline {
                track_resource_inlines.insert(t, ri.clone());
            }
        }
        let t_async = async_map
            .and_then(|m| {
                m.get(tk)
                    .and_then(|v| v.as_mapping())
                    .and_then(|tm| tm.get("collection"))
                    .or_else(|| m.get("collection"))
            })
            .and_then(|v| {
                v.as_str().map(|s| s.to_string()).or_else(|| {
                    v.as_sequence()
                        .and_then(|seq| seq.first())
                        .and_then(|first| first.as_str())
                        .map(|s| s.to_string())
                })
            })
            .or_else(|| async_collection.clone());
        if let Some(ac) = t_async {
            track_async_collections.insert(t, ac);
        }
    }

    Some(DeclarativeCommandSpec {
        api_version,
        track_api_versions,
        collection,
        alt_collections,
        track_collections,
        track_resource_refs,
        track_resource_inlines,
        track_async_collections,
        method,
        static_fields,
        track_static_fields,
        declarative_tracks: tracks.to_vec(),
        resource_ref,
        resource_inline,
        resource_is_positional,
        params,
        output_format,
        track_output_formats,
        response_id_field,
        response_result_attribute,
        async_collection,
        async_extract_resource_result,
        iam_policy_version,
        track_iam_policy_versions,
        iam_get_policy_version_path,
        iam_set_policy_request_path,
        update_read_modify_update,
        update_disable_auto_field_mask,
        has_additional_arguments_hook,
        removed_flags,
        is_list,
        request_id_field: spec_request_id_field,
        disable_paging_flags,
        command_type,
        groups,
        resource_method_params,
        set_iam_policy_has_update_mask: false,
        body_name_mode,
        excluded_flags,
        confirmation_prompt,
        default_continue,
        output_flatten,
        async_result_attribute,
        async_method,
        async_api_version,
        async_request_issued_message,
        disable_pagination,
        disable_resource_check,
        display_resource_type,
        deprecate_is_removed,
        deprecate_warning,
        deprecate_error,
        response_error_field,
        response_error_code_field,
        response_error_message_field,
        regional_endpoint_compatibility,
        repeated_message_paths: Vec::new(),
        arg_dict_specs,
        arg_object_schemas,
        tree_flags_validated: false,
        update_mask_path: None,
        import_abort_if_equivalent,
        import_create_if_not_exists,
        import_create_method,
        import_create_collection,
        import_required_fields: Vec::new(),
        export_schema_fields: Vec::new(),
    })
}

fn resolve_yaml_ref<'a>(
    yaml_refs: &'a BTreeMap<String, serde_yaml_ng::Value>,
    ref_key: &str,
) -> Option<&'a serde_yaml_ng::Value> {
    if let Some(exact) = yaml_refs.get(ref_key) {
        return Some(exact);
    }
    let (mod_part, attr_path) = ref_key.split_once(':')?;
    let mut parts = attr_path.split('.');
    let root_attr = parts.next()?;
    let mut cur = yaml_refs.get(&format!("{mod_part}:{root_attr}"))?;
    for seg in parts {
        cur = cur.as_mapping()?.get(seg)?;
    }
    Some(cur)
}

fn push_or_merge_param(out: &mut Vec<DeclarativeParam>, param: DeclarativeParam) {
    if let Some(existing) = out
        .iter_mut()
        .find(|p| p.arg_name == param.arg_name && p.release_tracks == param.release_tracks)
    {
        for (k, v) in param.choices {
            existing.choices.entry(k).or_insert(v);
        }
        existing.required = existing.required && param.required;
        if existing.api_field.is_empty() && !param.api_field.is_empty() {
            existing.api_field = param.api_field;
        }
        if existing.help_text.is_empty() && !param.help_text.is_empty() {
            existing.help_text = param.help_text;
        }
        return;
    }
    out.push(param);
}

fn parse_yaml_arg_object_spec(seq: &[serde_yaml_ng::Value]) -> Vec<ArgObjectFieldSchema> {
    let mut out = Vec::new();
    for entry in seq {
        let Some(em) = entry.as_mapping() else {
            continue;
        };
        let Some(af) = em.get("api_field").and_then(|v| v.as_str()) else {
            continue;
        };
        let name = em
            .get("json_name")
            .or_else(|| em.get("arg_name"))
            .and_then(|v| v.as_str())
            .unwrap_or(af)
            .to_string();
        let required = em
            .get("required")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let repeated = em
            .get("repeated")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let default_value = em.get("default").and_then(|v| {
            v.as_str()
                .map(|s| s.to_string())
                .or_else(|| v.as_bool().map(|b| b.to_string()))
                .or_else(|| v.as_i64().map(|n| n.to_string()))
                .or_else(|| v.as_f64().map(|f| f.to_string()))
        });
        let mut choices = BTreeMap::new();
        if let Some(cseq) = em.get("choices").and_then(|v| v.as_sequence()) {
            for c in cseq {
                if let Some(cm) = c.as_mapping()
                    && let Some(arg) = cm.get("arg_value").and_then(|v| v.as_str())
                {
                    let ev = cm.get("enum_value").and_then(|v| v.as_str()).unwrap_or(arg);
                    choices.insert(arg.to_string(), ev.to_string());
                }
            }
        }
        let nested_seq = em.get("spec").and_then(|v| v.as_sequence()).or_else(|| {
            em.get("type").and_then(|v| v.as_mapping()).and_then(|tm| {
                tm.get("arg_object")
                    .or_else(|| tm.get("arg_dict"))
                    .and_then(|v| v.as_mapping())
                    .and_then(|m| m.get("spec"))
                    .or_else(|| tm.get("spec"))
                    .and_then(|v| v.as_sequence())
            })
        });
        let subfields = nested_seq
            .map(|ns| parse_yaml_arg_object_spec(ns))
            .unwrap_or_default();
        let raw_t = em.get("type").and_then(|v| v.as_str()).unwrap_or("");
        let kind = if !subfields.is_empty() {
            "message".to_string()
        } else if !choices.is_empty() {
            "enum".to_string()
        } else {
            match raw_t {
                "int" | "int32" | "uint32" => "int32".to_string(),
                "long" | "int64" | "uint64" => "int64".to_string(),
                "float" | "double" => "float".to_string(),
                "bool" => "bool".to_string(),
                "str" => "str".to_string(),
                _ => String::new(),
            }
        };
        out.push(ArgObjectFieldSchema {
            name,
            api_field: af.to_string(),
            kind,
            repeated,
            required,
            default_value,
            is_map_values: false,
            choices,
            subfields,
        });
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn collect_params(
    seq: &[serde_yaml_ng::Value],
    yaml_refs: &BTreeMap<String, serde_yaml_ng::Value>,
    cmd_path: &str,
    inherited_tracks: &[ReleaseTrack],
    doc_tracks: &[ReleaseTrack],
    in_group: bool,
    depth: usize,
    explicit_no_repeat: &mut BTreeSet<(String, String)>,
    out: &mut Vec<DeclarativeParam>,
    aux_params: &mut Vec<DeclarativeParam>,
    groups: &mut Vec<ArgumentGroupConstraint>,
    arg_dict_specs: &mut BTreeMap<String, Vec<ArgDictSpecField>>,
    arg_object_schemas: &mut BTreeMap<String, Vec<ArgObjectFieldSchema>>,
    _removed_flags: &mut Vec<String>,
) {
    if depth > 32 {
        return;
    }
    for item in seq {
        if let Some(ref_str) = item.as_str()
            && let Some(ref_key) = ref_str.strip_prefix("__REF__:")
            && let Some(target) = resolve_yaml_ref(yaml_refs, ref_key)
        {
            if let Some(tseq) = target.as_sequence() {
                collect_params(
                    tseq,
                    yaml_refs,
                    cmd_path,
                    inherited_tracks,
                    doc_tracks,
                    in_group,
                    depth + 1,
                    explicit_no_repeat,
                    out,
                    aux_params,
                    groups,
                    arg_dict_specs,
                    arg_object_schemas,
                    _removed_flags,
                );
            } else {
                collect_params(
                    std::slice::from_ref(target),
                    yaml_refs,
                    cmd_path,
                    inherited_tracks,
                    doc_tracks,
                    in_group,
                    depth + 1,
                    explicit_no_repeat,
                    out,
                    aux_params,
                    groups,
                    arg_dict_specs,
                    arg_object_schemas,
                    _removed_flags,
                );
            }
            continue;
        }
        let Some(raw_pmap) = item.as_mapping() else {
            continue;
        };
        let owned_merged: Option<serde_yaml_ng::Mapping> =
            if let Some(ref_key) = raw_pmap.get("_REF_").and_then(|v| v.as_str()) {
                if let Some(target) = resolve_yaml_ref(yaml_refs, ref_key) {
                    if let Some(tseq) = target.as_sequence() {
                        collect_params(
                            tseq,
                            yaml_refs,
                            cmd_path,
                            inherited_tracks,
                            doc_tracks,
                            in_group,
                            depth + 1,
                            explicit_no_repeat,
                            out,
                            aux_params,
                            groups,
                            arg_dict_specs,
                            arg_object_schemas,
                            _removed_flags,
                        );
                        continue;
                    }
                    if let Some(tmap) = target.as_mapping() {
                        let mut merged = tmap.clone();
                        for (k, v) in raw_pmap {
                            if k.as_str() != Some("_REF_") {
                                merged.insert(k.clone(), v.clone());
                            }
                        }
                        Some(merged)
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            };
        let pmap = owned_merged.as_ref().unwrap_or(raw_pmap);
        let item_tracks = {
            let own = extract_tracks(pmap);
            if !own.is_empty() {
                own
            } else {
                inherited_tracks.to_vec()
            }
        };
        if let Some(group) = pmap.get("group").and_then(|v| v.as_mapping()) {
            let grp_tracks = {
                let own = extract_tracks(group);
                if !own.is_empty() {
                    own
                } else {
                    item_tracks.clone()
                }
            };
            let grp_required = group
                .get("required")
                .or_else(|| pmap.get("required"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let grp_mutex = group
                .get("mutex")
                .or_else(|| pmap.get("mutex"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            // Support `group:` with `clearable: true` or `settable: true` (emits `--clear-<name>` / `--<name>`)
            let grp_arg_name = group
                .get("arg_name")
                .or_else(|| pmap.get("arg_name"))
                .and_then(|v| v.as_str())
                .map(|s| s.replace('_', "-"));
            let grp_api_field = group
                .get("api_field")
                .or_else(|| pmap.get("api_field"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let grp_clearable = group
                .get("clearable")
                .or_else(|| pmap.get("clearable"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let grp_settable = group
                .get("settable")
                .or_else(|| pmap.get("settable"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let mut branches: Vec<Vec<String>> = Vec::new();
            let mut has_unmapped_or_pos = false;
            if let Some(ref gname) = grp_arg_name {
                if grp_clearable {
                    let cname = format!("clear-{gname}");
                    branches.push(vec![cname.clone()]);
                    push_or_merge_param(
                        out,
                        DeclarativeParam {
                            arg_name: cname,
                            api_field: format!("__clear_scalar__:{grp_api_field}"),
                            required: false,
                            repeated: false,
                            append: false,
                            param_type: "bool".to_string(),
                            default_value: None,
                            help_text: String::new(),
                            choices: BTreeMap::new(),
                            is_positional: false,
                            hidden: false,
                            secondary_collection: None,
                            secondary_resource_method_param: None,
                            processor: None,
                            release_tracks: grp_tracks.clone(),
                            ..Default::default()
                        },
                    );
                }
                if grp_settable {
                    branches.push(vec![gname.clone()]);
                    push_or_merge_param(
                        out,
                        DeclarativeParam {
                            arg_name: gname.clone(),
                            api_field: grp_api_field,
                            required: false,
                            repeated: false,
                            append: false,
                            param_type: "arg_object".to_string(),
                            default_value: None,
                            help_text: String::new(),
                            choices: BTreeMap::new(),
                            is_positional: false,
                            hidden: false,
                            secondary_collection: None,
                            secondary_resource_method_param: None,
                            processor: None,
                            release_tracks: grp_tracks.clone(),
                            ..Default::default()
                        },
                    );
                }
            }
            let mut required_when_active: Vec<String> = Vec::new();
            let mut settable_child_flags: Vec<String> = Vec::new();
            if let Some(nested) = group.get("params").and_then(|v| v.as_sequence()) {
                for child in nested {
                    let child_start = out.len();
                    let child_is_direct_required = child
                        .as_mapping()
                        .and_then(|cm| {
                            if cm.get("group").is_some() {
                                None
                            } else {
                                cm.get("required").and_then(|v| v.as_bool())
                            }
                        })
                        .unwrap_or(false);
                    collect_params(
                        std::slice::from_ref(child),
                        yaml_refs,
                        cmd_path,
                        &grp_tracks,
                        doc_tracks,
                        true,
                        depth + 1,
                        explicit_no_repeat,
                        out,
                        aux_params,
                        groups,
                        arg_dict_specs,
                        arg_object_schemas,
                        _removed_flags,
                    );
                    let mut branch_flags: Vec<String> = Vec::new();
                    for p in &out[child_start..] {
                        if p.is_positional {
                            has_unmapped_or_pos = true;
                        } else {
                            let fname = p.arg_name.replace('_', "-");
                            if !branch_flags.contains(&fname) {
                                branch_flags.push(fname.clone());
                            }
                            if !settable_child_flags.contains(&fname) {
                                settable_child_flags.push(fname);
                            }
                        }
                    }
                    if branch_flags.is_empty() {
                        has_unmapped_or_pos = true;
                    } else {
                        if !grp_mutex && child_is_direct_required {
                            for bf in &branch_flags {
                                if !required_when_active.contains(bf) {
                                    required_when_active.push(bf.clone());
                                }
                            }
                        }
                        branches.push(branch_flags);
                    }
                }
            }
            if grp_settable
                && !grp_mutex
                && !settable_child_flags.is_empty()
                && let Some(ref gname) = grp_arg_name
            {
                let settable_mutex = ArgumentGroupConstraint {
                    required: false,
                    mutex: true,
                    branches: vec![vec![gname.clone()], settable_child_flags],
                    release_tracks: grp_tracks.clone(),
                    required_when_active: Vec::new(),
                };
                if !groups.contains(&settable_mutex) {
                    groups.push(settable_mutex);
                }
            }
            let effective_required = grp_required && !in_group && !has_unmapped_or_pos;
            if (effective_required || grp_mutex || !required_when_active.is_empty())
                && !branches.is_empty()
            {
                let constraint = ArgumentGroupConstraint {
                    required: effective_required,
                    mutex: grp_mutex,
                    branches,
                    release_tracks: grp_tracks,
                    required_when_active,
                };
                if !groups.contains(&constraint) {
                    groups.push(constraint);
                }
            }
            continue;
        }
        // Support param-level track sub-mappings (`GA:`, `BETA:`, `ALPHA:`, `PREVIEW:`)
        // that override `api_field`, `type`, `default`, `choices`, `required`, `help_text`, etc. per track.
        const TRACK_KEYS: [(&str, ReleaseTrack); 4] = [
            ("GA", ReleaseTrack::Ga),
            ("BETA", ReleaseTrack::Beta),
            ("ALPHA", ReleaseTrack::Alpha),
            ("PREVIEW", ReleaseTrack::Preview),
        ];
        let mut track_variants: Vec<(serde_yaml_ng::Mapping, Vec<ReleaseTrack>)> = Vec::new();
        let mut overridden_tracks: Vec<ReleaseTrack> = Vec::new();
        let mut submap_sets_api_field = false;
        let effective_scope: &[ReleaseTrack] = if !item_tracks.is_empty() {
            &item_tracks
        } else {
            doc_tracks
        };
        let has_any_track_submap = TRACK_KEYS
            .iter()
            .any(|(tk_str, _)| pmap.get(*tk_str).and_then(|v| v.as_mapping()).is_some());
        for (tk_str, tk_enum) in TRACK_KEYS {
            if let Some(sub_map) = pmap.get(tk_str).and_then(|v| v.as_mapping()) {
                if sub_map.get("api_field").is_some()
                    || sub_map.get("resource_method_params").is_some()
                {
                    submap_sets_api_field = true;
                }
                overridden_tracks.push(tk_enum);
                if !effective_scope.is_empty() && !effective_scope.contains(&tk_enum) {
                    continue;
                }
                let mut merged = pmap.clone();
                for (rm_key, _) in TRACK_KEYS {
                    merged.remove(serde_yaml_ng::Value::String(rm_key.to_string()));
                }
                for (k, v) in sub_map {
                    merged.insert(k.clone(), v.clone());
                }
                track_variants.push((merged, vec![tk_enum]));
            }
        }
        if has_any_track_submap {
            // Preserve the base param on all non-overridden tracks unless sub-mappings exclusively
            // define track-specific `api_field`s and the base param omits `api_field`.
            let has_base_field = pmap.get("api_field").and_then(|v| v.as_str()).is_some()
                || pmap.get("resource_method_params").is_some();
            if has_base_field || !submap_sets_api_field {
                let candidate_tracks: Vec<ReleaseTrack> = if effective_scope.is_empty() {
                    TRACK_KEYS.iter().map(|(_, t)| *t).collect()
                } else {
                    effective_scope.to_vec()
                };
                let rem: Vec<ReleaseTrack> = candidate_tracks
                    .into_iter()
                    .filter(|t| !overridden_tracks.contains(t))
                    .collect();
                if !rem.is_empty() {
                    let mut base_clean = pmap.clone();
                    for (rm_key, _) in TRACK_KEYS {
                        base_clean.remove(serde_yaml_ng::Value::String(rm_key.to_string()));
                    }
                    track_variants.push((base_clean, rem));
                }
            }
        } else {
            track_variants.push((pmap.clone(), item_tracks));
        }

        for (pmap, item_tracks) in track_variants {
            let pmap = &pmap;
            let Some(arg_name) = pmap.get("arg_name").and_then(|v| v.as_str()) else {
                continue;
            };
            let is_primary_res = pmap
                .get("is_primary_resource")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
                && pmap.get("resource_spec").is_some();
            let is_positional = pmap
                .get("is_positional")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if is_primary_res && is_positional {
                // Primary positional resource is bound via `res_spec` + `request_id_field`.
                continue;
            }
            let api_field = pmap
                .get("api_field")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .or_else(|| {
                    // Support `resource_method_params: { '<api_field>': '{__relative_name__}' }`
                    // used by 162 autogenerated YAML resource flags that omit top-level `api_field`.
                    pmap.get("resource_method_params")
                        .and_then(|v| v.as_mapping())
                        .and_then(|rmp| rmp.keys().next())
                        .and_then(|k| k.as_str())
                        .map(|s| s.to_string())
                })
                .unwrap_or_default();
            let required = !in_group
                && pmap
                    .get("required")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(is_positional);
            // R21-S2-12 + R29-S2-11: Extract mapping-valued `action: { deprecated: { removed, warn, error } }`
            // onto `DeclarativeParam` so removed/deprecated flags emit exact Calliope warnings/errors
            // (instead of `unrecognized arguments` when `removed: true`).
            let dep_action_map = pmap
                .get("action")
                .and_then(|v| v.as_mapping())
                .and_then(|m| m.get("deprecated"))
                .and_then(|v| v.as_mapping());
            let param_deprecate_removed = dep_action_map
                .and_then(|dm| dm.get("removed"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let param_deprecate_warn = dep_action_map
                .and_then(|dm| dm.get("warn"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let param_deprecate_error = dep_action_map
                .and_then(|dm| dm.get("error"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let action = pmap.get("action").and_then(|v| v.as_str()).unwrap_or("");
            let raw_type = pmap.get("type").and_then(|v| v.as_str()).unwrap_or("");
            let arg_dict_map = pmap
                .get("type")
                .and_then(|v| v.as_mapping())
                .and_then(|m| m.get("arg_dict"))
                .and_then(|v| v.as_mapping());
            let arg_dict_flatten = arg_dict_map
                .and_then(|m| m.get("flatten"))
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            // Inspect BOTH `type.arg_dict.spec` AND top-level `spec:` (R21-S2-5 & R21-S2-6).
            let spec_seq = arg_dict_map
                .and_then(|m| m.get("spec"))
                .or_else(|| pmap.get("spec"))
                .and_then(|v| v.as_sequence());
            let spec_is_kv_map = spec_seq.is_some_and(|seq| {
                seq.len() == 2
                    && seq.iter().all(|s| {
                        matches!(
                            s.as_mapping()
                                .and_then(|m| m.get("api_field"))
                                .and_then(|v| v.as_str()),
                            Some("key" | "value")
                        )
                    })
                    && seq.iter().any(|s| {
                        s.as_mapping()
                            .and_then(|m| m.get("api_field"))
                            .and_then(|v| v.as_str())
                            == Some("key")
                    })
                    && seq.iter().any(|s| {
                        s.as_mapping()
                            .and_then(|m| m.get("api_field"))
                            .and_then(|v| v.as_str())
                            == Some("value")
                    })
            });
            let has_nested_spec = spec_seq.is_some_and(|seq| {
                seq.iter().any(|entry| {
                    entry.as_mapping().is_some_and(|em| {
                        em.contains_key("spec")
                            || em
                                .get("type")
                                .and_then(|v| v.as_mapping())
                                .is_some_and(|tm| {
                                    tm.contains_key("arg_object")
                                        || tm.contains_key("arg_dict")
                                        || tm.contains_key("spec")
                                })
                    })
                })
            });
            let is_arg_object_raw = raw_type.eq_ignore_ascii_case("arg_object")
                || raw_type.contains("ArgObject")
                || pmap
                    .get("type")
                    .and_then(|v| v.as_mapping())
                    .is_some_and(|tm| tm.contains_key("arg_object"));
            let is_kv_map_of_messages = spec_is_kv_map && has_nested_spec;
            let yaml_arg_obj_schema: Vec<ArgObjectFieldSchema> = if is_kv_map_of_messages {
                // R25-S2-3: `spec: [{api_field: key}, {api_field: value, spec: [...]}]` is a
                // map-of-messages (`is_map_values: true`) whose value schema comes from `value.spec`.
                let val_subfields = spec_seq
                    .and_then(|seq| {
                        seq.iter().find(|s| {
                            s.as_mapping()
                                .and_then(|m| m.get("api_field"))
                                .and_then(|v| v.as_str())
                                == Some("value")
                        })
                    })
                    .and_then(|v| v.as_mapping())
                    .and_then(|m| {
                        m.get("spec").and_then(|s| s.as_sequence()).or_else(|| {
                            m.get("type")
                                .and_then(|t| t.as_mapping())
                                .and_then(|tm| {
                                    tm.get("arg_object")
                                        .or_else(|| tm.get("arg_dict"))
                                        .and_then(|x| x.as_mapping())
                                        .and_then(|xm| xm.get("spec"))
                                        .or_else(|| tm.get("spec"))
                                })
                                .and_then(|s| s.as_sequence())
                        })
                    })
                    .map(|seq| parse_yaml_arg_object_spec(seq))
                    .unwrap_or_default();
                vec![ArgObjectFieldSchema {
                    name: "*".to_string(),
                    api_field: "*".to_string(),
                    kind: if val_subfields.is_empty() {
                        "any".to_string()
                    } else {
                        "message".to_string()
                    },
                    repeated: false,
                    required: false,
                    default_value: None,
                    is_map_values: true,
                    choices: BTreeMap::new(),
                    subfields: val_subfields,
                }]
            } else if is_arg_object_raw || has_nested_spec {
                spec_seq
                    .map(|seq| parse_yaml_arg_object_spec(seq))
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            let structured_spec_fields: Vec<ArgDictSpecField> = if is_arg_object_raw
                || has_nested_spec
            {
                Vec::new()
            } else {
                spec_seq
                    .map(|seq| {
                        seq.iter()
                            .filter_map(|entry| {
                                let em = entry.as_mapping()?;
                                let af = em.get("api_field").and_then(|v| v.as_str())?;
                                let an = em
                                    .get("arg_name")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or(af)
                                    .to_string();
                                let raw_sf_type =
                                    em.get("type").and_then(|v| v.as_str()).unwrap_or("str");
                                let mut sf_repeated = em
                                    .get("repeated")
                                    .and_then(|v| v.as_bool())
                                    .unwrap_or(false);
                                let mut list_delim: Option<char> = None;
                                let pt = if raw_sf_type.contains("ArgList")
                                    || raw_sf_type.eq_ignore_ascii_case("arg_list")
                                {
                                    sf_repeated = true;
                                    if let Some(idx) = raw_sf_type.find("custom_delim_char=") {
                                        let rest = &raw_sf_type[idx + "custom_delim_char=".len()..];
                                        let d = rest.trim_start_matches(['\'', '"']).chars().next();
                                        list_delim = d;
                                    }
                                    "str".to_string()
                                } else {
                                    raw_sf_type.to_string()
                                };
                                let req = em
                                    .get("required")
                                    .and_then(|v| v.as_bool())
                                    .unwrap_or(false);
                                let mut sf_choices = BTreeMap::new();
                                if let Some(cseq) = em.get("choices").and_then(|v| v.as_sequence())
                                {
                                    for c in cseq {
                                        if let Some(cm) = c.as_mapping()
                                            && let Some(arg) =
                                                cm.get("arg_value").and_then(|v| v.as_str())
                                        {
                                            let ev = cm
                                                .get("enum_value")
                                                .and_then(|v| v.as_str())
                                                .unwrap_or(arg);
                                            sf_choices.insert(arg.to_string(), ev.to_string());
                                        }
                                    }
                                }
                                Some(ArgDictSpecField {
                                    arg_name: an,
                                    api_field: af.to_string(),
                                    param_type: pt,
                                    required: req,
                                    choices: sf_choices,
                                    repeated: sf_repeated,
                                    list_delim,
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default()
            };
            let is_structured_arg_dict = !spec_is_kv_map && !structured_spec_fields.is_empty();
            let type_is_dict = !is_arg_object_raw
                && !has_nested_spec
                && (raw_type.eq_ignore_ascii_case("arg_dict")
                    || raw_type.contains("ArgDict")
                    || api_field.ends_with(".additionalProperties")
                    || spec_is_kv_map
                    || is_structured_arg_dict
                    || arg_dict_map.is_some());
            let type_is_list = raw_type.eq_ignore_ascii_case("arg_list")
                || raw_type.contains("ArgList")
                || (pmap.get("type").and_then(|v| v.as_mapping()).is_some()
                    && pmap
                        .get("type")
                        .and_then(|v| v.as_mapping())
                        .and_then(|m| m.get("arg_list"))
                        .is_some());
            let explicit_repeated = pmap.get("repeated").and_then(|v| v.as_bool());
            let is_typed_repeatable = is_structured_arg_dict
                || raw_type.contains("ArgJSON")
                || raw_type.contains("FileContents")
                || raw_type.contains("Duration")
                || raw_type.contains("DateTime")
                || raw_type.contains("BinarySize");
            let append =
                action == "append" || (explicit_repeated == Some(true) && is_typed_repeatable);
            let repeated = if is_structured_arg_dict {
                explicit_repeated.unwrap_or(!arg_dict_flatten) || append
            } else if is_kv_map_of_messages {
                false
            } else {
                !type_is_dict && (explicit_repeated.unwrap_or(false) || append || type_is_list)
            };
            if is_structured_arg_dict {
                arg_dict_specs.insert(arg_name.to_string(), structured_spec_fields);
            }
            if !yaml_arg_obj_schema.is_empty() {
                arg_object_schemas.insert(arg_name.to_string(), yaml_arg_obj_schema);
            }
            let dict_allow_key_only = raw_type.contains("allow_key_only=True")
                || raw_type.contains("allow_key_only=true")
                || arg_dict_map
                    .and_then(|m| m.get("allow_key_only"))
                    .and_then(|v| v.as_bool())
                    == Some(true);
            let default_yaml = pmap.get("default");
            let param_type = if matches!(action, "store_true" | "store_false" | "store_true_false")
            {
                "bool".to_string()
            } else if is_arg_object_raw || has_nested_spec {
                "arg_object".to_string()
            } else if spec_is_kv_map {
                // R27-S2-3: Autogenerated `spec: [{api_field: key}, {api_field: value}]` map fields
                // are backed by `ArgObject(allow_key_only=True, enable_file_upload=True)` upstream.
                "arg_object_map".to_string()
            } else if type_is_dict && dict_allow_key_only {
                "dict_allow_key_only".to_string()
            } else if type_is_dict {
                "dict".to_string()
            } else if !raw_type.is_empty() {
                raw_type.to_string()
            } else if default_yaml.and_then(|v| v.as_bool()).is_some() {
                "bool".to_string()
            } else if default_yaml.and_then(|v| v.as_i64()).is_some() {
                "int".to_string()
            } else {
                "str".to_string()
            };
            let default_value = match default_yaml {
                Some(v) if v.is_null() => Some("__explicit_null__".to_string()),
                Some(v) => v
                    .as_str()
                    .map(|s| s.to_string())
                    .or_else(|| v.as_bool().map(|b| b.to_string()))
                    .or_else(|| v.as_i64().map(|n| n.to_string())),
                None if action == "store_true_false" || in_group => {
                    Some("__explicit_null__".to_string())
                }
                None => None,
            };
            let help_text = pmap
                .get("help_text")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let mut choices = BTreeMap::new();
            if let Some(cseq) = pmap.get("choices").and_then(|v| v.as_sequence()) {
                for c in cseq {
                    if let Some(cm) = c.as_mapping() {
                        let arg_opt = cm.get("arg_value").and_then(|v| {
                            v.as_str()
                                .map(|s| s.to_string())
                                .or_else(|| {
                                    v.as_bool()
                                        .map(|b| if b { "true" } else { "false" }.to_string())
                                })
                                .or_else(|| v.as_i64().map(|n| n.to_string()))
                        });
                        if let Some(arg) = arg_opt {
                            let ev = cm
                                .get("enum_value")
                                .and_then(|v| {
                                    v.as_str()
                                        .map(|s| s.to_string())
                                        .or_else(|| {
                                            v.as_bool().map(|b| {
                                                if b { "true" } else { "false" }.to_string()
                                            })
                                        })
                                        .or_else(|| v.as_i64().map(|n| n.to_string()))
                                })
                                .unwrap_or_else(|| arg.clone());
                            choices.insert(arg, ev);
                        }
                    }
                }
            }
            let hidden = pmap
                .get("hidden")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let processor = pmap
                .get("processor")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let secondary_resource_method_param = pmap
                .get("resource_method_params")
                .and_then(|v| v.as_mapping())
                .and_then(|rmp| rmp.values().next())
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let mut secondary_collection: Option<String> = None;
            // Register parent attribute flags for secondary `resource_spec` params (e.g. `--key-ring` for `--kms-key`).
            if !is_primary_res && let Some(sec_rs_val) = pmap.get("resource_spec") {
                let resolved_rs = if let Some(s) = sec_rs_val.as_str() {
                    s.strip_prefix("__REF__:")
                        .and_then(|rk| resolve_yaml_ref(yaml_refs, rk))
                        .and_then(extract_resource_spec)
                } else {
                    extract_resource_spec(sec_rs_val)
                };
                if let Some(rs) = resolved_rs {
                    secondary_collection = Some(rs.collection.clone());
                    let sec_removed: BTreeSet<String> = pmap
                        .get("removed_flags")
                        .and_then(|v| v.as_sequence())
                        .map(|seq| {
                            seq.iter()
                                .filter_map(|v| v.as_str().map(|s| s.replace('_', "-")))
                                .collect()
                        })
                        .unwrap_or_default();
                    let attr_len = rs.attributes.len();
                    for (aidx, attr) in rs.attributes.iter().enumerate() {
                        if aidx + 1 == attr_len {
                            continue;
                        }
                        let parent_flag = attr.attribute_name.replace('_', "-");
                        if matches!(parent_flag.as_str(), "project" | "projects-id")
                            || sec_removed.contains(&parent_flag)
                        {
                            continue;
                        }
                        if !aux_params.iter().any(|p| p.arg_name == parent_flag) {
                            push_or_merge_param(
                                aux_params,
                                DeclarativeParam {
                                    arg_name: parent_flag,
                                    api_field: String::new(),
                                    required: false,
                                    repeated: false,
                                    append: false,
                                    param_type: "str".to_string(),
                                    default_value: None,
                                    help_text: String::new(),
                                    choices: BTreeMap::new(),
                                    is_positional: false,
                                    hidden,
                                    secondary_collection: None,
                                    secondary_resource_method_param: None,
                                    processor: None,
                                    release_tracks: item_tracks.clone(),
                                    ..Default::default()
                                },
                            );
                        }
                    }
                }
            }
            // R16-S2-13: Preserve exact YAML `arg_name` (including underscores when upstream YAML explicitly uses them)
            let norm_arg_name = arg_name.to_string();
            if pmap.get("repeated").and_then(|v| v.as_bool()) == Some(false) {
                explicit_no_repeat.insert((cmd_path.to_string(), norm_arg_name.clone()));
            }
            let is_clearable = pmap
                .get("clearable")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if is_clearable && (type_is_dict || is_kv_map_of_messages || norm_arg_name == "labels")
            {
                // Autogenerated `clearable: true` map params expose `--update-<name>`,
                // `--remove-<name>`, `--clear-<name>` (in addition to `--<name>`).
                let base_field = api_field
                    .strip_suffix(".additionalProperties")
                    .unwrap_or(&api_field)
                    .to_string();
                let update_param_type = if is_kv_map_of_messages {
                    if let Some(base_schema) = arg_object_schemas.get(&norm_arg_name).cloned() {
                        arg_object_schemas.insert(format!("update-{norm_arg_name}"), base_schema);
                    }
                    "arg_object".to_string()
                } else if spec_is_kv_map {
                    "arg_object_map".to_string()
                } else {
                    "dict".to_string()
                };
                push_or_merge_param(
                    out,
                    DeclarativeParam {
                        arg_name: format!("update-{norm_arg_name}"),
                        api_field: format!("__update_map__:{base_field}"),
                        required: false,
                        repeated: false,
                        append: true,
                        param_type: update_param_type,
                        default_value: None,
                        help_text: help_text.clone(),
                        choices: BTreeMap::new(),
                        is_positional: false,
                        hidden,
                        secondary_collection: None,
                        secondary_resource_method_param: None,
                        processor: None,
                        release_tracks: item_tracks.clone(),
                        ..Default::default()
                    },
                );
                push_or_merge_param(
                    out,
                    DeclarativeParam {
                        arg_name: format!("remove-{norm_arg_name}"),
                        api_field: format!("__remove_map__:{base_field}"),
                        required: false,
                        repeated: true,
                        append: true,
                        param_type: "str".to_string(),
                        default_value: None,
                        help_text: String::new(),
                        choices: BTreeMap::new(),
                        is_positional: false,
                        hidden,
                        secondary_collection: None,
                        secondary_resource_method_param: None,
                        processor: None,
                        release_tracks: item_tracks.clone(),
                        ..Default::default()
                    },
                );
                push_or_merge_param(
                    out,
                    DeclarativeParam {
                        arg_name: format!("clear-{norm_arg_name}"),
                        api_field: format!("__clear_map__:{base_field}"),
                        required: false,
                        repeated: false,
                        append: false,
                        param_type: "bool".to_string(),
                        default_value: None,
                        help_text: String::new(),
                        choices: BTreeMap::new(),
                        is_positional: false,
                        hidden,
                        secondary_collection: None,
                        secondary_resource_method_param: None,
                        processor: None,
                        release_tracks: item_tracks.clone(),
                        ..Default::default()
                    },
                );
            } else if is_clearable && repeated {
                push_or_merge_param(
                    out,
                    DeclarativeParam {
                        arg_name: format!("clear-{norm_arg_name}"),
                        api_field: format!("__clear_list__:{api_field}"),
                        required: false,
                        repeated: false,
                        append: false,
                        param_type: "bool".to_string(),
                        default_value: None,
                        help_text: String::new(),
                        choices: BTreeMap::new(),
                        is_positional: false,
                        hidden,
                        secondary_collection: None,
                        secondary_resource_method_param: None,
                        processor: None,
                        release_tracks: item_tracks.clone(),
                        ..Default::default()
                    },
                );
                push_or_merge_param(
                    out,
                    DeclarativeParam {
                        arg_name: format!("add-{norm_arg_name}"),
                        api_field: format!("__add_list__:{api_field}"),
                        required: false,
                        repeated: true,
                        append: false,
                        param_type: param_type.clone(),
                        default_value: None,
                        help_text: help_text.clone(),
                        choices: choices.clone(),
                        is_positional: false,
                        hidden,
                        secondary_collection: None,
                        secondary_resource_method_param: None,
                        processor: None,
                        release_tracks: item_tracks.clone(),
                        ..Default::default()
                    },
                );
                push_or_merge_param(
                    out,
                    DeclarativeParam {
                        arg_name: format!("remove-{norm_arg_name}"),
                        api_field: format!("__remove_list__:{api_field}"),
                        required: false,
                        repeated: true,
                        append: false,
                        param_type: param_type.clone(),
                        default_value: None,
                        help_text: String::new(),
                        choices: choices.clone(),
                        is_positional: false,
                        hidden,
                        secondary_collection: None,
                        secondary_resource_method_param: None,
                        processor: None,
                        release_tracks: item_tracks.clone(),
                        ..Default::default()
                    },
                );
            } else if is_clearable {
                push_or_merge_param(
                    out,
                    DeclarativeParam {
                        arg_name: format!("clear-{norm_arg_name}"),
                        api_field: format!("__clear_scalar__:{api_field}"),
                        required: false,
                        repeated: false,
                        append: false,
                        param_type: "bool".to_string(),
                        default_value: None,
                        help_text: String::new(),
                        choices: BTreeMap::new(),
                        is_positional: false,
                        hidden,
                        secondary_collection: None,
                        secondary_resource_method_param: None,
                        processor: None,
                        release_tracks: item_tracks.clone(),
                        ..Default::default()
                    },
                );
            }
            push_or_merge_param(
                out,
                DeclarativeParam {
                    arg_name: norm_arg_name,
                    api_field,
                    required,
                    repeated,
                    append,
                    param_type,
                    default_value,
                    help_text,
                    choices,
                    is_positional,
                    hidden,
                    secondary_collection,
                    secondary_resource_method_param,
                    processor,
                    release_tracks: item_tracks,
                    deprecate_removed: param_deprecate_removed,
                    deprecate_warn: param_deprecate_warn,
                    deprecate_error: param_deprecate_error,
                },
            );
        }
    }
}

fn build_groups(reg: &mut SdkRegistry) {
    let mut group_subcmds: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut group_subgroups: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut group_tracks: BTreeMap<String, BTreeSet<ReleaseTrack>> = BTreeMap::new();

    for (cmd_path, entry) in &reg.commands {
        let parts: Vec<&str> = cmd_path.split(' ').collect();
        if parts.is_empty() {
            continue;
        }
        let parent = parts[..parts.len() - 1].join(" ");
        let leaf = parts[parts.len() - 1].to_string();
        group_subcmds
            .entry(parent.clone())
            .or_default()
            .insert(leaf);
        for &t in &entry.release_tracks {
            group_tracks.entry(parent.clone()).or_default().insert(t);
        }

        // Register all ancestor group edges
        for depth in 1..parts.len() {
            let g_parent = parts[..depth - 1].join(" ");
            let g_child = parts[depth - 1].to_string();
            group_subgroups
                .entry(g_parent.clone())
                .or_default()
                .insert(g_child);
            for &t in &entry.release_tracks {
                group_tracks.entry(g_parent.clone()).or_default().insert(t);
            }
        }
    }

    let mut all_groups: BTreeSet<String> = BTreeSet::new();
    all_groups.extend(group_subcmds.keys().cloned());
    all_groups.extend(group_subgroups.keys().cloned());

    for g in all_groups {
        let subcommands = group_subcmds
            .remove(&g)
            .map(|s| s.into_iter().collect())
            .unwrap_or_default();
        let subgroups = group_subgroups
            .remove(&g)
            .map(|s| s.into_iter().collect())
            .unwrap_or_default();
        let release_tracks = group_tracks
            .remove(&g)
            .map(|s| s.into_iter().collect())
            .unwrap_or_else(|| vec![ReleaseTrack::Ga]);
        reg.groups.insert(
            g.clone(),
            GroupEntry {
                path: g,
                brief: String::new(),
                subcommands,
                subgroups,
                release_tracks,
                public_ga_subgroups: Vec::new(),
                public_ga_subcommands: Vec::new(),
                public_track_subgroups: BTreeMap::new(),
                public_track_subcommands: BTreeMap::new(),
                public_tracks: Vec::new(),
            },
        );
    }
}

/// Scan `lib/surface` for:
/// 1) `@base.Hidden` / top-level `hidden: true` commands & groups available in GA (including
///    `hidden_ga_groups` so all descendants of a hidden GA group keep `ReleaseTrack::Ga`),
/// 2) `@base.RegionalEndpointsSupported` / `@base.RegionalEndpointsRequired` groups, and
/// 3) `@base.RegionalEndpointsNotSupported` overrides so they do NOT inherit `--endpoint-mode`.
#[allow(clippy::type_complexity)]
fn scan_surface_hidden_ga_and_regional_endpoints(
    surface_dir: &Path,
) -> (
    BTreeSet<String>,
    BTreeSet<String>,
    BTreeSet<String>,
    BTreeSet<String>,
    BTreeMap<String, (bool, Option<String>, Option<String>)>,
) {
    let mut hidden_ga = BTreeSet::new();
    let mut hidden_ga_groups = BTreeSet::new();
    let mut regional_groups = BTreeSet::new();
    let mut not_regional = BTreeSet::new();
    let mut deprecated_py: BTreeMap<String, (bool, Option<String>, Option<String>)> =
        BTreeMap::new();
    if !surface_dir.exists() {
        return (
            hidden_ga,
            hidden_ga_groups,
            regional_groups,
            not_regional,
            deprecated_py,
        );
    }
    for entry in WalkDir::new(surface_dir).into_iter().filter_map(|e| e.ok()) {
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        let Ok(rel) = path.strip_prefix(surface_dir) else {
            continue;
        };
        let rel_str = rel.to_string_lossy();
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        if ext != "py" && ext != "yaml" {
            continue;
        }
        let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if fname.starts_with('_') && fname != "__init__.py" && !rel_str.contains("_partials/") {
            continue;
        }
        let Ok(src) = fs::read_to_string(path) else {
            continue;
        };
        // Compute command/group path from relative directory + stem
        let mut segs: Vec<String> = Vec::new();
        let is_partial = rel_str.contains("_partials/");
        for comp in rel.components() {
            let s = comp.as_os_str().to_string_lossy();
            if s == "_partials" {
                continue;
            }
            if s == "__init__.py" {
                continue;
            }
            let stem = s
                .strip_suffix(".py")
                .or_else(|| s.strip_suffix(".yaml"))
                .unwrap_or(&s);
            let stem = if is_partial {
                stem.trim_start_matches('_')
                    .strip_suffix("_ga")
                    .or_else(|| stem.trim_start_matches('_').strip_suffix("_beta"))
                    .or_else(|| stem.trim_start_matches('_').strip_suffix("_alpha"))
                    .unwrap_or(stem.trim_start_matches('_'))
            } else {
                stem
            };
            if !stem.is_empty() {
                segs.push(stem.replace('_', "-"));
            }
        }
        if segs.is_empty() {
            continue;
        }
        let cmd_path = segs.join(" ");
        if ext == "py" {
            if src.contains("RegionalEndpointsNotSupported") {
                not_regional.insert(cmd_path.clone());
            } else if fname == "__init__.py"
                && (src.contains("RegionalEndpointsSupported")
                    || src.contains("RegionalEndpointsRequired"))
            {
                regional_groups.insert(cmd_path.clone());
            }
            if python_has_hidden_ga_class(&src) {
                for depth in 1..=segs.len() {
                    hidden_ga.insert(segs[..depth].join(" "));
                }
                if fname == "__init__.py" {
                    hidden_ga_groups.insert(cmd_path.clone());
                }
            }
            if let Some(dep) = extract_python_deprecate(&src) {
                deprecated_py.entry(cmd_path.clone()).or_insert(dep);
            }
        } else if ext == "yaml" {
            // Match top-level and list-doc-level `hidden: true` / `is_hidden: true`
            // (indent 0 or 2 spaces, never 4+ space param-level `hidden: true`).
            let is_hidden_yaml = src.lines().any(|l| {
                let no_cr = l.trim_end_matches('\r');
                matches!(
                    no_cr,
                    "hidden: true"
                        | "is_hidden: true"
                        | "  hidden: true"
                        | "  is_hidden: true"
                        | "- hidden: true"
                        | "- is_hidden: true"
                )
            });
            if is_hidden_yaml {
                let mentions_tracks = src.contains("release_tracks:");
                let has_ga = !mentions_tracks
                    || src.contains("[GA")
                    || src.contains("- GA")
                    || src.contains(", GA");
                if has_ga {
                    for depth in 1..=segs.len() {
                        hidden_ga.insert(segs[..depth].join(" "));
                    }
                }
            }
        }
    }
    (
        hidden_ga,
        hidden_ga_groups,
        regional_groups,
        not_regional,
        deprecated_py,
    )
}

/// Extract `@base.Deprecate(is_removed=..., warning=..., error=...)` from Python surface modules.
fn extract_python_deprecate(src: &str) -> Option<(bool, Option<String>, Option<String>)> {
    let idx = src.find("@base.Deprecate(")?;
    let after = &src[idx + "@base.Deprecate(".len()..];
    let mut depth = 1i32;
    let mut end = 0usize;
    let mut in_sq = false;
    let mut in_dq = false;
    let mut prev_bs = false;
    for (i, ch) in after.char_indices() {
        if in_sq {
            if ch == '\'' && !prev_bs {
                in_sq = false;
            }
            prev_bs = ch == '\\' && !prev_bs;
            continue;
        }
        if in_dq {
            if ch == '"' && !prev_bs {
                in_dq = false;
            }
            prev_bs = ch == '\\' && !prev_bs;
            continue;
        }
        match ch {
            '\'' => in_sq = true,
            '"' => in_dq = true,
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    end = i;
                    break;
                }
            }
            _ => {}
        }
    }
    if end == 0 && depth > 0 {
        return None;
    }
    let body = &after[..end];
    let is_removed = body.contains("is_removed=True");
    let extract_kw_str = |kw: &str| -> Option<String> {
        let needle = format!("{kw}=");
        let pos = body.find(&needle)?;
        let rest = body[pos + needle.len()..].trim_start();
        let mut out = String::new();
        let mut cur = rest;
        if cur.starts_with('(') {
            let mut d = 0i32;
            let mut block_end = cur.len();
            for (j, ch) in cur.char_indices() {
                if ch == '(' {
                    d += 1;
                } else if ch == ')' {
                    d -= 1;
                    if d == 0 {
                        block_end = j;
                        break;
                    }
                }
            }
            cur = &cur[1..block_end];
        }
        let bytes = cur.as_bytes();
        let mut i = 0;
        let mut found_any = false;
        while i < bytes.len() {
            if bytes[i] == b'\'' || bytes[i] == b'"' {
                let q = bytes[i];
                i += 1;
                found_any = true;
                while i < bytes.len() {
                    if bytes[i] == b'\\' && i + 1 < bytes.len() {
                        match bytes[i + 1] {
                            b'n' => out.push('\n'),
                            b't' => out.push('\t'),
                            other => out.push(other as char),
                        }
                        i += 2;
                    } else if bytes[i] == q {
                        i += 1;
                        break;
                    } else {
                        let ch = cur[i..].chars().next().unwrap();
                        out.push(ch);
                        i += ch.len_utf8();
                    }
                }
            } else if bytes[i] == b',' && found_any {
                break;
            } else {
                i += 1;
            }
        }
        if found_any { Some(out) } else { None }
    };
    let warning = extract_kw_str("warning");
    let error = extract_kw_str("error");
    Some((is_removed, warning, error))
}

/// Returns true iff a Python surface module defines at least one `class` whose OWN decorator
/// block includes `@base.Hidden` (or `base.Hidden(`) AND either has no `@base.ReleaseTracks(...)`
/// decorator or includes `ReleaseTrack.GA`.
fn python_has_hidden_ga_class(src: &str) -> bool {
    if !src.contains("Hidden") {
        return false;
    }
    let mut decorators = String::new();
    let mut in_decorator = false;
    let mut paren_depth: i32 = 0;
    for line in src.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if !in_decorator && trimmed.starts_with('@') {
            in_decorator = true;
            decorators.push_str(trimmed);
            decorators.push('\n');
            for ch in trimmed.chars() {
                if ch == '(' {
                    paren_depth += 1;
                } else if ch == ')' {
                    paren_depth -= 1;
                }
            }
            if paren_depth <= 0 {
                in_decorator = false;
                paren_depth = 0;
            }
            continue;
        }
        if in_decorator {
            decorators.push_str(trimmed);
            decorators.push('\n');
            for ch in trimmed.chars() {
                if ch == '(' {
                    paren_depth += 1;
                } else if ch == ')' {
                    paren_depth -= 1;
                }
            }
            if paren_depth <= 0 {
                in_decorator = false;
                paren_depth = 0;
            }
            continue;
        }
        if trimmed.starts_with("class ") {
            if decorators.contains("@base.Hidden") || decorators.contains("base.Hidden(") {
                let tracks = extract_python_release_tracks(&decorators);
                let has_ga = tracks
                    .as_ref()
                    .is_none_or(|ts| ts.contains(&ReleaseTrack::Ga));
                if has_ga {
                    return true;
                }
            }
            decorators.clear();
        } else {
            decorators.clear();
        }
    }
    false
}

/// Parse `$SDK_ROOT/data/cli/gcloud_completions.py` (`STATIC_COMPLETION_CLI_TREE`)
/// to populate exact non-hidden subgroups and subcommands per release track on every `GroupEntry`.
fn parse_static_completion_cli_tree(
    sdk_root: &Path,
    hidden_ga_paths: &BTreeSet<String>,
    hidden_ga_groups: &BTreeSet<String>,
    regional_ep_groups: &BTreeSet<String>,
    not_regional_paths: &BTreeSet<String>,
    msg_types: &ApiMessageTypes,
    reg: &mut SdkRegistry,
) {
    let comp_path = sdk_root.join("data/cli/gcloud_completions.py");
    let Ok(text) = fs::read_to_string(&comp_path) else {
        return;
    };
    let marker = "STATIC_COMPLETION_CLI_TREE = ";
    let Some(idx) = text.find(marker) else {
        return;
    };
    let Ok(root_val) = serde_json::from_str::<serde_json::Value>(&text[idx + marker.len()..])
    else {
        return;
    };

    fn walk_track_node(
        track: ReleaseTrack,
        prefix: &str,
        node: &serde_json::Value,
        skip_root_tracks: bool,
        reg: &mut SdkRegistry,
    ) {
        let Some(cmds) = node.get("commands").and_then(|v| v.as_object()) else {
            return;
        };
        let mut subgroups = Vec::new();
        let mut subcommands = Vec::new();
        for (name, child) in cmds {
            if skip_root_tracks
                && prefix.is_empty()
                && matches!(name.as_str(), "alpha" | "beta" | "preview")
            {
                if track == ReleaseTrack::Ga {
                    subgroups.push(name.clone());
                }
                continue;
            }
            let child_cmds = child.get("commands").and_then(|v| v.as_object());
            let is_group = child_cmds.map(|m| !m.is_empty()).unwrap_or(false)
                || (prefix.is_empty() && matches!(name.as_str(), "alpha" | "beta" | "preview"));
            if is_group {
                subgroups.push(name.clone());
                if !matches!(name.as_str(), "alpha" | "beta" | "preview") {
                    let child_path = if prefix.is_empty() {
                        name.clone()
                    } else {
                        format!("{prefix} {name}")
                    };
                    walk_track_node(track, &child_path, child, skip_root_tracks, reg);
                }
            } else {
                subcommands.push(name.clone());
            }
        }
        subgroups.sort();
        subcommands.sort();

        let entry = reg
            .groups
            .entry(prefix.to_string())
            .or_insert_with(|| GroupEntry {
                path: prefix.to_string(),
                brief: String::new(),
                subcommands: subcommands.clone(),
                subgroups: subgroups.clone(),
                release_tracks: vec![track],
                public_ga_subgroups: Vec::new(),
                public_ga_subcommands: Vec::new(),
                public_track_subgroups: BTreeMap::new(),
                public_track_subcommands: BTreeMap::new(),
                public_tracks: Vec::new(),
            });
        entry
            .public_track_subgroups
            .insert(track, subgroups.clone());
        entry
            .public_track_subcommands
            .insert(track, subcommands.clone());
        if track == ReleaseTrack::Ga {
            entry.public_ga_subgroups = subgroups;
            entry.public_ga_subcommands = subcommands;
        }
    }

    for &(track, root_key) in &[
        (ReleaseTrack::Ga, None),
        (ReleaseTrack::Beta, Some("beta")),
        (ReleaseTrack::Alpha, Some("alpha")),
        (ReleaseTrack::Preview, Some("preview")),
    ] {
        let sub_node = match root_key {
            None => Some(&root_val),
            Some(k) => root_val.get("commands").and_then(|c| c.get(k)),
        };
        if let Some(node) = sub_node {
            walk_track_node(track, "", node, root_key.is_none(), reg);
        }
    }

    // Synchronize ALL 4 release tracks (GA, Beta, Alpha, Preview) against STATIC_COMPLETION_CLI_TREE
    // so every command and group has 100% exact upstream track membership!
    fn collect_tree_leaves(
        prefix: &str,
        node: &serde_json::Value,
        skip_root_tracks: bool,
        out: &mut BTreeSet<String>,
    ) {
        let Some(cmds) = node.get("commands").and_then(|v| v.as_object()) else {
            return;
        };
        for (name, child) in cmds {
            if skip_root_tracks
                && prefix.is_empty()
                && matches!(name.as_str(), "alpha" | "beta" | "preview")
            {
                continue;
            }
            let path = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix} {name}")
            };
            let has_children = child
                .get("commands")
                .and_then(|v| v.as_object())
                .map(|m| !m.is_empty())
                .unwrap_or(false);
            if has_children {
                collect_tree_leaves(&path, child, skip_root_tracks, out);
            } else {
                out.insert(path);
            }
        }
    }

    let mut track_trees: Vec<(ReleaseTrack, BTreeSet<String>, BTreeSet<String>)> = Vec::new();
    let track_specs: &[(ReleaseTrack, Option<&str>)] = &[
        (ReleaseTrack::Ga, None),
        (ReleaseTrack::Beta, Some("beta")),
        (ReleaseTrack::Alpha, Some("alpha")),
        (ReleaseTrack::Preview, Some("preview")),
    ];
    for &(track, root_key) in track_specs {
        let sub_node = match root_key {
            None => Some(&root_val),
            Some(k) => root_val.get("commands").and_then(|c| c.get(k)),
        };
        if let Some(node) = sub_node {
            let mut leaves = BTreeSet::new();
            collect_tree_leaves("", node, root_key.is_none(), &mut leaves);
            if !leaves.is_empty() {
                let mut groups = BTreeSet::new();
                groups.insert(String::new());
                for cmd_path in &leaves {
                    let parts: Vec<&str> = cmd_path.split(' ').collect();
                    for len in 1..parts.len() {
                        groups.insert(parts[..len].join(" "));
                    }
                }
                track_trees.push((track, leaves, groups));
            }
        }
    }

    let is_direct_hidden_ga =
        |p: &str| -> bool { p == "meta" || p.starts_with("meta ") || hidden_ga_paths.contains(p) };
    let is_under_hidden_ga_group = |p: &str| -> bool {
        hidden_ga_groups
            .iter()
            .any(|g| p == g || p.starts_with(&format!("{g} ")))
    };

    if !track_trees.is_empty() {
        for (cmd_path, entry) in &mut reg.commands {
            let had_ga_originally = entry.release_tracks.contains(&ReleaseTrack::Ga);
            let mut synced_tracks = Vec::new();
            for (track, leaves, _) in &track_trees {
                if leaves.contains(cmd_path) {
                    synced_tracks.push(*track);
                }
            }
            entry.public_tracks = synced_tracks.clone();
            let preserve_hidden_ga = is_direct_hidden_ga(cmd_path)
                || (had_ga_originally && is_under_hidden_ga_group(cmd_path));
            if !synced_tracks.is_empty() {
                entry.release_tracks = synced_tracks;
                // R18-S2-1: Even when public in Alpha/Beta, preserve hidden GA when directly
                // marked hidden GA or originally GA under a hidden GA parent group!
                if preserve_hidden_ga && !entry.release_tracks.contains(&ReleaseTrack::Ga) {
                    entry.release_tracks.push(ReleaseTrack::Ga);
                }
            } else if preserve_hidden_ga {
                if !entry.release_tracks.contains(&ReleaseTrack::Ga) {
                    entry.release_tracks.push(ReleaseTrack::Ga);
                }
            } else {
                entry.release_tracks.retain(|t| *t != ReleaseTrack::Ga);
                if entry.release_tracks.is_empty() {
                    entry.release_tracks.push(ReleaseTrack::Alpha);
                }
            }
        }
        for (grp_path, group) in &mut reg.groups {
            if grp_path.is_empty() {
                continue;
            }
            let had_ga_originally = group.release_tracks.contains(&ReleaseTrack::Ga);
            let mut synced_tracks = Vec::new();
            for (track, _, groups) in &track_trees {
                if groups.contains(grp_path) {
                    synced_tracks.push(*track);
                }
            }
            group.public_tracks = synced_tracks.clone();
            let preserve_hidden_ga = is_direct_hidden_ga(grp_path)
                || (had_ga_originally && is_under_hidden_ga_group(grp_path));
            if !synced_tracks.is_empty() {
                group.release_tracks = synced_tracks;
                if preserve_hidden_ga && !group.release_tracks.contains(&ReleaseTrack::Ga) {
                    group.release_tracks.push(ReleaseTrack::Ga);
                }
            } else if preserve_hidden_ga {
                if !group.release_tracks.contains(&ReleaseTrack::Ga) {
                    group.release_tracks.push(ReleaseTrack::Ga);
                }
            } else {
                group.release_tracks.retain(|t| *t != ReleaseTrack::Ga);
                if group.release_tracks.is_empty() {
                    group.release_tracks.push(ReleaseTrack::Alpha);
                }
            }
        }
    }

    // R17-S2-7 & R18-S2-3: Propagate `--endpoint-mode` from `@base.RegionalEndpointsSupported`/`Required`
    // groups, respecting `@base.RegionalEndpointsNotSupported` exclusions.
    if !regional_ep_groups.is_empty() {
        for (cmd_path, entry) in &mut reg.commands {
            let excluded = not_regional_paths
                .iter()
                .any(|nr| cmd_path == nr || cmd_path.starts_with(&format!("{nr} ")));
            if excluded {
                continue;
            }
            let under_regional = regional_ep_groups
                .iter()
                .any(|g| cmd_path == g || cmd_path.starts_with(&format!("{g} ")));
            if under_regional && let Some(ref mut spec) = entry.declarative {
                if spec.regional_endpoint_compatibility.is_none() {
                    spec.regional_endpoint_compatibility = Some("SUPPORTED".to_string());
                }
                if !spec.params.iter().any(|p| p.arg_name == "endpoint-mode") {
                    let mut ep_choices = BTreeMap::new();
                    for c in ["global", "regional", "regional-preferred"] {
                        ep_choices.insert(c.to_string(), c.to_string());
                    }
                    spec.params.push(DeclarativeParam {
                        arg_name: "endpoint-mode".to_string(),
                        api_field: String::new(),
                        help_text: "Endpoint mode for regional endpoints.".to_string(),
                        required: false,
                        repeated: false,
                        param_type: "str".to_string(),
                        is_positional: false,
                        default_value: None,
                        choices: ep_choices,
                        append: false,
                        release_tracks: Vec::new(),
                        hidden: false,
                        secondary_collection: None,
                        secondary_resource_method_param: None,
                        processor: None,
                        ..Default::default()
                    });
                }
            }
        }
    }

    // Collect exact argparse enum choice lists per (cmd_path, flag_name, track) across all tracks
    // from STATIC_COMPLETION_CLI_TREE so both YAML and synthesized Python commands validate
    // all 5,784+ upstream string & integer enum flags per-track with exit 2 BEFORE project lookup / auth.
    type TreeChoiceMap = BTreeMap<(String, String), BTreeMap<ReleaseTrack, BTreeSet<String>>>;
    fn collect_tree_choices(
        prefix: &str,
        node: &serde_json::Value,
        skip_root_tracks: bool,
        track: ReleaseTrack,
        out: &mut TreeChoiceMap,
    ) {
        let Some(cmds) = node.get("commands").and_then(|v| v.as_object()) else {
            return;
        };
        for (name, child) in cmds {
            if skip_root_tracks
                && prefix.is_empty()
                && matches!(name.as_str(), "alpha" | "beta" | "preview")
            {
                continue;
            }
            let path = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix} {name}")
            };
            let has_children = child
                .get("commands")
                .and_then(|v| v.as_object())
                .map(|m| !m.is_empty())
                .unwrap_or(false);
            if has_children {
                collect_tree_choices(&path, child, skip_root_tracks, track, out);
            } else if let Some(flags) = child.get("flags").and_then(|v| v.as_object()) {
                for (raw_flag, val) in flags {
                    let Some(arr) = val.as_array() else {
                        continue;
                    };
                    let Some(stripped) = raw_flag.strip_prefix("--") else {
                        continue;
                    };
                    let vals: Vec<String> = arr
                        .iter()
                        .filter_map(|v| {
                            v.as_str()
                                .map(|s| s.to_string())
                                .or_else(|| v.as_i64().map(|n| n.to_string()))
                                .or_else(|| v.as_u64().map(|n| n.to_string()))
                        })
                        .filter(|s| !s.is_empty())
                        .collect();
                    if vals.is_empty() {
                        continue;
                    }
                    let flag_key = stripped.replace('_', "-");
                    let entry = out
                        .entry((path.clone(), flag_key))
                        .or_default()
                        .entry(track)
                        .or_default();
                    for v in vals {
                        entry.insert(v);
                    }
                }
            }
        }
    }

    let mut tree_choices: TreeChoiceMap = BTreeMap::new();
    for &(track, root_key) in track_specs {
        let sub_node = match root_key {
            None => Some(&root_val),
            Some(k) => root_val.get("commands").and_then(|c| c.get(k)),
        };
        if let Some(node) = sub_node {
            collect_tree_choices("", node, root_key.is_none(), track, &mut tree_choices);
        }
    }
    for ((cmd_path, flag_name), per_track_choices) in tree_choices {
        if let Some(entry) = reg.commands.get_mut(&cmd_path)
            && let Some(ref mut decl) = entry.declarative
        {
            let cmd_tracks = entry.release_tracks.clone();
            // Group tracks that share identical choice sets so we keep params compact
            // while NEVER leaking Alpha/Beta choices into GA.
            let mut grouped: Vec<(BTreeSet<String>, Vec<ReleaseTrack>)> = Vec::new();
            for (t, cset) in per_track_choices {
                if let Some((_, tvec)) = grouped.iter_mut().find(|(s, _)| *s == cset) {
                    tvec.push(t);
                } else {
                    grouped.push((cset, vec![t]));
                }
            }
            let multiple_distinct = grouped.len() > 1;
            let mut to_add: Vec<DeclarativeParam> = Vec::new();
            let mut indices_to_remove: Vec<usize> = Vec::new();

            if multiple_distinct {
                // If an existing param with empty choices spans tracks that have DIFFERENT choice
                // sets, split it per grouped choice set so each track gets its exact choices.
                for (idx, p) in decl.params.iter().enumerate() {
                    if p.is_positional || p.arg_name.replace('_', "-") != flag_name {
                        continue;
                    }
                    if !p.choices.is_empty() {
                        continue;
                    }
                    let p_tracks: Vec<ReleaseTrack> = if p.release_tracks.is_empty() {
                        cmd_tracks.clone()
                    } else {
                        p.release_tracks.clone()
                    };
                    let matching_groups: Vec<&(BTreeSet<String>, Vec<ReleaseTrack>)> = grouped
                        .iter()
                        .filter(|(_, gtracks)| gtracks.iter().any(|t| p_tracks.contains(t)))
                        .collect();
                    if matching_groups.len() > 1 {
                        indices_to_remove.push(idx);
                        for (cset, gtracks) in matching_groups {
                            let intersect: Vec<ReleaseTrack> = p_tracks
                                .iter()
                                .copied()
                                .filter(|t| gtracks.contains(t))
                                .collect();
                            if !intersect.is_empty() {
                                let mut cloned = p.clone();
                                cloned.release_tracks = intersect;
                                for c in cset {
                                    let mapped = resolve_choice_enum_value(
                                        decl,
                                        &cloned.api_field,
                                        c,
                                        &reg.apis,
                                        msg_types,
                                    );
                                    cloned.choices.insert(c.clone(), mapped);
                                }
                                to_add.push(cloned);
                            }
                        }
                    }
                }
                for idx in indices_to_remove.into_iter().rev() {
                    decl.params.remove(idx);
                }
                decl.params.extend(to_add);
            }

            // Enrich ALL existing matching params for each track group, and push new params
            // for any tracks not yet covered.
            let decl_ref_snapshot = decl.clone();
            for (cset, gtracks) in grouped {
                let mut covered_tracks: Vec<ReleaseTrack> = Vec::new();
                for p in decl
                    .params
                    .iter_mut()
                    .filter(|p| !p.is_positional && p.arg_name.replace('_', "-") == flag_name)
                {
                    let p_tracks: Vec<ReleaseTrack> = if p.release_tracks.is_empty() {
                        cmd_tracks.clone()
                    } else {
                        p.release_tracks.clone()
                    };
                    let intersects = gtracks.iter().any(|t| p_tracks.contains(t));
                    if intersects {
                        for &t in &gtracks {
                            if p_tracks.contains(&t) && !covered_tracks.contains(&t) {
                                covered_tracks.push(t);
                            }
                        }
                        if p.choices.is_empty() {
                            let p_field = p.api_field.clone();
                            for c in &cset {
                                let mapped = resolve_choice_enum_value(
                                    &decl_ref_snapshot,
                                    &p_field,
                                    c,
                                    &reg.apis,
                                    msg_types,
                                );
                                p.choices.insert(c.clone(), mapped);
                            }
                        }
                    }
                }
                let uncovered: Vec<ReleaseTrack> = gtracks
                    .into_iter()
                    .filter(|t| !covered_tracks.contains(t))
                    .collect();
                if !uncovered.is_empty() {
                    let res_path_flags =
                        collect_resource_and_path_flags(decl, &reg.apis, &reg.resource_specs);
                    let api_field = if res_path_flags.contains(&flag_name) {
                        String::new()
                    } else {
                        to_camel_case(&flag_name)
                    };
                    let mut choices = BTreeMap::new();
                    for c in cset {
                        let mapped =
                            resolve_choice_enum_value(decl, &api_field, &c, &reg.apis, msg_types);
                        choices.insert(c, mapped);
                    }
                    decl.params.push(DeclarativeParam {
                        arg_name: flag_name.clone(),
                        api_field,
                        param_type: "string".to_string(),
                        required: false,
                        repeated: false,
                        append: false,
                        is_positional: false,
                        hidden: false,
                        secondary_collection: None,
                        secondary_resource_method_param: None,
                        processor: None,
                        default_value: None,
                        choices,
                        release_tracks: uncovered,
                        help_text: String::new(),
                        ..Default::default()
                    });
                }
            }
        }
    }

    // Backfill non-declarative track flags on mixed multi-doc YAML commands (e.g. ALPHA YAML +
    // BETA/GA `is_python_command: true`) directly from STATIC_COMPLETION_CLI_TREE so Python-backed
    // tracks accept their exact upstream flags (e.g. `--global`, `--region`, `--async`, `--description`).
    fn collect_tree_flags(
        prefix: &str,
        node: &serde_json::Value,
        skip_root_tracks: bool,
        track: ReleaseTrack,
        out: &mut BTreeMap<(String, ReleaseTrack), Vec<(String, bool)>>,
        uri_cmds: &mut BTreeSet<(String, ReleaseTrack)>,
    ) {
        let Some(cmds) = node.get("commands").and_then(|v| v.as_object()) else {
            return;
        };
        for (name, child) in cmds {
            if skip_root_tracks
                && prefix.is_empty()
                && matches!(name.as_str(), "alpha" | "beta" | "preview")
            {
                continue;
            }
            let path = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix} {name}")
            };
            let has_children = child
                .get("commands")
                .and_then(|v| v.as_object())
                .map(|m| !m.is_empty())
                .unwrap_or(false);
            if has_children {
                collect_tree_flags(&path, child, skip_root_tracks, track, out, uri_cmds);
            } else if let Some(flags) = child.get("flags").and_then(|v| v.as_object()) {
                if flags.contains_key("--uri") {
                    uri_cmds.insert((path.clone(), track));
                }
                let mut fvec = Vec::new();
                for (fname, fval) in flags {
                    let Some(stripped) = fname.strip_prefix("--") else {
                        continue;
                    };
                    if matches!(
                        stripped,
                        "help"
                            | "format"
                            | "flatten"
                            | "project"
                            | "account"
                            | "quiet"
                            | "verbosity"
                            | "configuration"
                            | "impersonate-service-account"
                            | "billing-project"
                            | "log-http"
                            | "user-output-enabled"
                            | "access-token-file"
                            | "flags-file"
                            | "trace-token"
                            | "universe-domain"
                    ) {
                        continue;
                    }
                    let is_bool = fval.as_str() == Some("bool");
                    fvec.push((stripped.to_string(), is_bool));
                }
                // Record even zero-flag commands so SynthesizedPython zero-flag commands set
                // `tree_flags_validated = true` and reject bogus flags with exit 2.
                out.insert((path, track), fvec);
            }
        }
    }

    let mut tree_flags: BTreeMap<(String, ReleaseTrack), Vec<(String, bool)>> = BTreeMap::new();
    let mut uri_cmds: BTreeSet<(String, ReleaseTrack)> = BTreeSet::new();
    for &(track, root_key) in track_specs {
        let sub_node = match root_key {
            None => Some(&root_val),
            Some(k) => root_val.get("commands").and_then(|c| c.get(k)),
        };
        if let Some(node) = sub_node {
            collect_tree_flags(
                "",
                node,
                root_key.is_none(),
                track,
                &mut tree_flags,
                &mut uri_cmds,
            );
        }
    }
    for (cmd_path, entry) in &mut reg.commands {
        let Some(ref mut decl) = entry.declarative else {
            continue;
        };
        if entry.kind == CommandKind::SynthesizedPython {
            // R19-S2-4: Backfill exact upstream CLI flags from STATIC_COMPLETION_CLI_TREE onto
            // SynthesizedPython commands so bogus flags fail with exit 2 instead of being ignored!
            let mut any_tree = false;
            let mut tree_allowed_by_name: BTreeMap<String, (bool, Vec<ReleaseTrack>)> =
                BTreeMap::new();
            for &t in &entry.release_tracks {
                if let Some(fvec) = tree_flags.get(&(cmd_path.clone(), t)) {
                    any_tree = true;
                    for (fname, is_bool) in fvec {
                        let ent = tree_allowed_by_name
                            .entry(fname.clone())
                            .or_insert((*is_bool, Vec::new()));
                        if !ent.1.contains(&t) {
                            ent.1.push(t);
                        }
                    }
                }
            }
            if decl.response_id_field.is_none()
                && entry
                    .release_tracks
                    .iter()
                    .any(|t| uri_cmds.contains(&(cmd_path.clone(), *t)))
            {
                decl.response_id_field = Some("name".to_string());
            }
            if any_tree {
                let res_path_flags =
                    collect_resource_and_path_flags(decl, &reg.apis, &reg.resource_specs);
                let is_standard_list = decl.is_list && !decl.disable_paging_flags;
                // Keep synthesized params only if they exist in the completion tree (or are
                // positional, or `--version` which STATIC_COMPLETION_CLI_TREE deduplicates out
                // because root also defines `--version`), and add all completion-tree flags with
                // exact bool/value arity and per-track visibility.
                decl.params.retain(|p| {
                    p.is_positional
                        || p.arg_name == "version"
                        || tree_allowed_by_name.contains_key(&p.arg_name.replace('_', "-"))
                });
                for (fname, (is_bool, tracks_for_flag)) in tree_allowed_by_name {
                    // For standard list commands, Calliope handles `--filter`, `--limit`,
                    // `--page-size`, `--sort-by`, and bool `--uri` globally; for non-list
                    // commands (or value-taking `--uri=<VAL>`), keep them as command params.
                    if is_standard_list
                        && (matches!(fname.as_str(), "filter" | "limit" | "page-size" | "sort-by")
                            || (fname == "uri" && is_bool))
                    {
                        continue;
                    }
                    if let Some(existing) = decl
                        .params
                        .iter_mut()
                        .find(|p| !p.is_positional && p.arg_name.replace('_', "-") == fname)
                    {
                        existing.release_tracks = tracks_for_flag;
                        if is_bool {
                            existing.param_type = "bool".to_string();
                        }
                        if existing.api_field.is_empty()
                            && !existing.choices.is_empty()
                            && !res_path_flags.contains(&fname)
                        {
                            existing.api_field = to_camel_case(&fname);
                        }
                    } else {
                        let (backfilled_api_field, bf_ptype, bf_rep, bf_app) = match fname.as_str()
                        {
                            "labels" if !is_bool && !decl.is_list => {
                                ("labels".to_string(), "dict".to_string(), false, false)
                            }
                            "set-env-vars"
                            | "update-env-vars"
                            | "set-user-env-vars"
                            | "update-user-env-vars"
                            | "update-annotations"
                                if !is_bool =>
                            {
                                (to_camel_case(&fname), "dict".to_string(), false, false)
                            }
                            "update-labels" => (
                                "__update_map__:labels".to_string(),
                                "dict".to_string(),
                                false,
                                true,
                            ),
                            "remove-labels" => (
                                "__remove_map__:labels".to_string(),
                                "str".to_string(),
                                true,
                                true,
                            ),
                            "clear-labels" => (
                                "__clear_map__:labels".to_string(),
                                "bool".to_string(),
                                false,
                                false,
                            ),
                            "location" | "zone" | "region" | "async" => (
                                String::new(),
                                if is_bool { "bool" } else { "str" }.to_string(),
                                false,
                                false,
                            ),
                            _ if res_path_flags.contains(&fname) => (
                                String::new(),
                                if is_bool { "bool" } else { "str" }.to_string(),
                                false,
                                false,
                            ),
                            _ => (
                                to_camel_case(&fname),
                                if is_bool { "bool" } else { "str" }.to_string(),
                                false,
                                false,
                            ),
                        };
                        decl.params.push(DeclarativeParam {
                            arg_name: fname.clone(),
                            api_field: backfilled_api_field,
                            required: false,
                            repeated: bf_rep,
                            append: bf_app,
                            param_type: bf_ptype,
                            default_value: None,
                            help_text: String::new(),
                            choices: BTreeMap::new(),
                            is_positional: false,
                            hidden: false,
                            secondary_collection: None,
                            secondary_resource_method_param: None,
                            processor: None,
                            release_tracks: tracks_for_flag,
                            ..Default::default()
                        });
                    }
                }
                decl.tree_flags_validated = true;
            }
            continue;
        }
        let backfill_all = decl.has_additional_arguments_hook;
        if decl.declarative_tracks.is_empty() && !backfill_all {
            continue;
        }
        let res_path_flags = collect_resource_and_path_flags(decl, &reg.apis, &reg.resource_specs);
        let is_standard_list = decl.is_list && !decl.disable_paging_flags;
        for &t in &entry.release_tracks {
            if !backfill_all && decl.declarative_tracks.contains(&t) {
                continue;
            }
            if let Some(fvec) = tree_flags.get(&(cmd_path.clone(), t)) {
                for (fname, is_bool) in fvec {
                    if is_standard_list
                        && (matches!(fname.as_str(), "filter" | "limit" | "page-size" | "sort-by")
                            || (fname == "uri" && *is_bool))
                    {
                        continue;
                    }
                    let already = decl.params.iter().any(|p| {
                        !p.is_positional
                            && p.arg_name.replace('_', "-") == *fname
                            && (p.release_tracks.is_empty() || p.release_tracks.contains(&t))
                    });
                    if !already {
                        let (backfilled_api_field, bf_ptype, bf_rep, bf_app) = match fname.as_str()
                        {
                            "labels" if !*is_bool && !decl.is_list => {
                                ("labels".to_string(), "dict".to_string(), false, false)
                            }
                            "set-env-vars"
                            | "update-env-vars"
                            | "set-user-env-vars"
                            | "update-user-env-vars"
                            | "update-annotations"
                                if !*is_bool =>
                            {
                                (to_camel_case(fname), "dict".to_string(), false, false)
                            }
                            "update-labels" => (
                                "__update_map__:labels".to_string(),
                                "dict".to_string(),
                                false,
                                true,
                            ),
                            "remove-labels" => (
                                "__remove_map__:labels".to_string(),
                                "str".to_string(),
                                true,
                                true,
                            ),
                            "clear-labels" => (
                                "__clear_map__:labels".to_string(),
                                "bool".to_string(),
                                false,
                                false,
                            ),
                            "location" | "zone" | "region" | "async" => (
                                String::new(),
                                if *is_bool { "bool" } else { "str" }.to_string(),
                                false,
                                false,
                            ),
                            _ if res_path_flags.contains(fname) => (
                                String::new(),
                                if *is_bool { "bool" } else { "str" }.to_string(),
                                false,
                                false,
                            ),
                            _ => (
                                to_camel_case(fname),
                                if *is_bool { "bool" } else { "str" }.to_string(),
                                false,
                                false,
                            ),
                        };
                        push_or_merge_param(
                            &mut decl.params,
                            DeclarativeParam {
                                arg_name: fname.clone(),
                                api_field: backfilled_api_field,
                                required: false,
                                repeated: bf_rep,
                                append: bf_app,
                                param_type: bf_ptype,
                                default_value: None,
                                help_text: String::new(),
                                choices: BTreeMap::new(),
                                is_positional: false,
                                hidden: false,
                                secondary_collection: None,
                                secondary_resource_method_param: None,
                                processor: None,
                                release_tracks: vec![t],
                                ..Default::default()
                            },
                        );
                    }
                }
            }
        }
    }
}

/// Generate exact upstream `--help` text for all GA groups & commands via parallel
/// `gcloud meta generate-help-docs --help-text-dir`, harvest exact upstream briefs
/// into `SdkRegistry`, and write `gcloud-help.sharded.bin`.
fn compile_help_archive(
    sdk_root: &Path,
    reg: &mut SdkRegistry,
    help_out: &Path,
) -> Result<(usize, u64)> {
    let gcloud_bin = {
        let candidate = sdk_root.join("bin/gcloud");
        if candidate.exists() {
            candidate
        } else {
            PathBuf::from("gcloud")
        }
    };

    let tmp_dir =
        std::env::temp_dir().join(format!("gcloud-rs-help-compile-{}", std::process::id()));
    if tmp_dir.exists() {
        let _ = fs::remove_dir_all(&tmp_dir);
    }
    fs::create_dir_all(&tmp_dir)?;

    let mut pages: BTreeMap<String, String> = BTreeMap::new();

    // 1. Capture root `--help`, bare `gcloud` stderr, and alpha/beta root `--help`
    // Force plain-text rendering (no ANSI color escapes) regardless of compiler TTY/TERM.
    if let Ok(out) = std::process::Command::new(&gcloud_bin)
        .env("CLOUDSDK_CORE_DISABLE_COLOR", "1")
        .env("TERM", "dumb")
        .arg("--help")
        .output()
        && out.status.success()
    {
        pages.insert(
            String::new(),
            String::from_utf8_lossy(&out.stdout).to_string(),
        );
    }
    if let Ok(out) = std::process::Command::new(&gcloud_bin)
        .env("CLOUDSDK_CORE_DISABLE_COLOR", "1")
        .env("TERM", "dumb")
        .output()
    {
        let stderr = String::from_utf8_lossy(&out.stderr).to_string();
        if !stderr.is_empty() {
            pages.insert("__bare__".to_string(), stderr);
        }
    }
    for track_name in ["alpha", "beta"] {
        if let Ok(out) = std::process::Command::new(&gcloud_bin)
            .env("CLOUDSDK_CORE_DISABLE_COLOR", "1")
            .env("TERM", "dumb")
            .args([track_name, "--help"])
            .output()
            && out.status.success()
        {
            pages.insert(
                track_name.to_string(),
                String::from_utf8_lossy(&out.stdout).to_string(),
            );
        }
    }

    // 2. Collect all GA top-level targets from public_ga_subgroups + public_ga_subcommands
    let mut targets: Vec<String> = Vec::new();
    if let Some(root) = reg.groups.get("") {
        for g in &root.public_ga_subgroups {
            if !matches!(g.as_str(), "alpha" | "beta" | "preview") {
                targets.push(format!("gcloud.{g}"));
            }
        }
        for c in &root.public_ga_subcommands {
            targets.push(format!("gcloud.{c}"));
        }
    }
    targets.sort();
    targets.dedup();

    // 3. Fan out across parallel chunks calling `gcloud meta generate-help-docs --help-text-dir`
    let chunk_size = 12;
    let chunks: Vec<Vec<String>> = targets.chunks(chunk_size).map(|c| c.to_vec()).collect();
    let workers = std::thread::available_parallelism()
        .map(|n| n.get().min(8))
        .unwrap_or(4);
    let next_idx = std::sync::atomic::AtomicUsize::new(0);

    std::thread::scope(|s| {
        for _ in 0..workers {
            let chunks = &chunks;
            let next_idx = &next_idx;
            let gcloud_bin = &gcloud_bin;
            let tmp_dir = &tmp_dir;
            s.spawn(move || {
                loop {
                    let i = next_idx.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if i >= chunks.len() {
                        break;
                    }
                    let chunk_dir = tmp_dir.join(format!("chunk-{i:04}"));
                    let _ = fs::create_dir_all(&chunk_dir);
                    let _ = std::process::Command::new(gcloud_bin)
                        .arg("meta")
                        .arg("generate-help-docs")
                        .arg(format!("--help-text-dir={}", chunk_dir.display()))
                        .args(&chunks[i])
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .status();
                }
            });
        }
    });

    // 4. Walk generated help text chunk directories in deterministic order and load pages + harvest exact upstream briefs
    for i in 0..chunks.len() {
        let chunk_dir = tmp_dir.join(format!("chunk-{i:04}"));
        if !chunk_dir.exists() {
            continue;
        }
        for entry in WalkDir::new(&chunk_dir)
            .sort_by_file_name()
            .into_iter()
            .filter_map(|e| e.ok())
        {
            if !entry.file_type().is_file() {
                continue;
            }
            let Ok(rel) = entry.path().strip_prefix(&chunk_dir) else {
                continue;
            };
            let parts: Vec<String> = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().to_string())
                .collect();
            if parts.is_empty() {
                continue;
            }
            let is_group = parts.last().map(|s| s.as_str()) == Some("GROUP");
            let key = if is_group {
                parts[..parts.len() - 1].join(" ")
            } else {
                parts.join(" ")
            };
            if let Ok(content) = fs::read_to_string(entry.path()) {
                if is_group {
                    harvest_briefs_from_group_help(&key, &content, reg);
                } else {
                    harvest_version_flag_from_cmd_help(&key, &content, reg);
                }
                pages.insert(key, content);
            }
        }
    }

    let _ = fs::remove_dir_all(&tmp_dir);
    save_sharded_help_to_file(&reg.sdk_version, &pages, help_out)?;
    let size = fs::metadata(help_out)?.len();
    Ok((pages.len(), size))
}

/// Extract exact 1-line upstream brief strings from a generated GROUP help page's
/// `GROUPS` and `COMMANDS` sections into `reg.groups` / `reg.commands`.
fn harvest_briefs_from_group_help(group_key: &str, help_text: &str, reg: &mut SdkRegistry) {
    let mut section = "";
    let mut current_item: Option<String> = None;
    let mut current_desc: Vec<String> = Vec::new();

    let flush =
        |sec: &str, item: &mut Option<String>, desc: &mut Vec<String>, reg: &mut SdkRegistry| {
            if let Some(name) = item.take() {
                let full = if group_key.is_empty() {
                    name
                } else {
                    format!("{group_key} {name}")
                };
                let joined = desc.join(" ").trim().to_string();
                desc.clear();
                if joined.is_empty() {
                    return;
                }
                if sec == "GROUPS" {
                    if let Some(g) = reg.groups.get_mut(&full) {
                        g.brief = joined;
                    }
                } else if sec == "COMMANDS"
                    && let Some(c) = reg.commands.get_mut(&full)
                {
                    c.brief = joined;
                }
            }
        };

    for line in help_text.lines() {
        if !line.starts_with(' ') && !line.is_empty() {
            flush(section, &mut current_item, &mut current_desc, reg);
            section = line.trim();
            continue;
        }
        if section != "GROUPS" && section != "COMMANDS" {
            continue;
        }
        if line.starts_with("     ") && !line.starts_with("      ") {
            let name = line.trim();
            if !name.is_empty() && !name.contains(' ') {
                flush(section, &mut current_item, &mut current_desc, reg);
                current_item = Some(name.to_string());
                continue;
            }
        }
        if current_item.is_some() {
            if line.starts_with("        ") {
                let text = line.trim();
                if !text.is_empty() {
                    current_desc.push(text.to_string());
                }
            } else if line.trim().is_empty() {
                flush(section, &mut current_item, &mut current_desc, reg);
            }
        }
    }
    flush(section, &mut current_item, &mut current_desc, reg);
}

/// Static Python Surface Synthesizer:
/// Extracts help text, `AddFormat(...)`, CLI flags, and resolves the exact GCP API method
/// from our 23,560 compiled API methods across all 210 APIs for any Python surface command.
fn synthesize_python_command(
    cmd_parts: &[String],
    py_src: &str,
    reg: &SdkRegistry,
) -> (
    String,
    Option<String>,
    Vec<DeclarativeParam>,
    Option<DeclarativeCommandSpec>,
) {
    // 1. Extract brief help text from detailed_help or docstring
    let brief_re = Regex::new(r#"['"]brief['"]\s*:\s*['"]([^'"]{4,200})['"]"#).unwrap();
    let brief = brief_re
        .captures(py_src)
        .map(|c| c[1].trim().to_string())
        .unwrap_or_default();

    // 2. Extract AddFormat(...) string (handles multi-line adjacent literals, triple quotes,
    //    embedded quotes, >300-char strings, and module-level constants)
    let output_format = extract_python_add_format(py_src);

    // 3. Extract --flag arguments (matches both AddArgument and argparse add_argument, incl. short+long)
    let arg_re =
        Regex::new(r#"(?:AddArgument|add_argument)\(\s*(?:['"]-[a-zA-Z0-9]['"]\s*,\s*)?['"]--([a-z0-9-]+)['"]"#)
            .unwrap();
    let mut params = Vec::new();
    let mut seen_flags = BTreeSet::new();
    for cap in arg_re.captures_iter(py_src) {
        let flag = cap[1].to_string();
        if seen_flags.insert(flag.clone()) {
            params.push(DeclarativeParam {
                arg_name: flag.clone(),
                api_field: to_camel_case(&flag),
                required: false,
                repeated: false,
                append: false,
                param_type: "str".into(),
                default_value: None,
                help_text: String::new(),
                choices: BTreeMap::new(),
                is_positional: false,
                hidden: false,
                secondary_collection: None,
                secondary_resource_method_param: None,
                processor: None,
                release_tracks: Vec::new(),
                ..Default::default()
            });
        }
    }

    if cmd_parts.is_empty() {
        return (brief, output_format, params, None);
    }

    // 4. Identify candidate API name and version
    let client_re =
        Regex::new(r#"GetClientInstance\(\s*['"]([a-z0-9_]+)['"]\s*,\s*['"]([a-z0-9_]+)['"]"#)
            .unwrap();
    let coll_re = Regex::new(r#"collection\s*=\s*['"]([a-z0-9_]+)\.([a-zA-Z0-9_.]+)['"]"#).unwrap();

    let (explicit_api, explicit_ver) = client_re
        .captures(py_src)
        .map(|c| (Some(c[1].to_string()), Some(c[2].to_string())))
        .unwrap_or((None, None));
    let explicit_coll = coll_re
        .captures(py_src)
        .map(|c| (c[1].to_string(), c[2].to_string()));

    let top = cmd_parts[0].as_str();
    let leaf = cmd_parts.last().map(|s| s.as_str()).unwrap_or("");
    let middle: Vec<String> = if cmd_parts.len() > 2 {
        cmd_parts[1..cmd_parts.len() - 1]
            .iter()
            .map(|s| s.replace('-', "").to_ascii_lowercase())
            .collect()
    } else {
        vec![]
    };

    let candidate_apis = resolve_candidate_apis(
        top,
        explicit_api.as_deref(),
        explicit_coll.as_ref().map(|x| x.0.as_str()),
        reg,
    );

    let target_methods = map_leaf_to_api_methods(leaf);

    // 5. Score every method across candidate APIs to find the exact API method
    let mut best: Option<(i32, String, String, String, String)> = None; // (score, api_name, ver, collection, method_leaf)

    for api_name in &candidate_apis {
        let ver = explicit_ver
            .as_deref()
            .filter(|v| reg.apis.contains_key(&format!("{api_name}/{v}")))
            .or_else(|| reg.default_api_versions.get(api_name).map(|s| s.as_str()));
        let Some(ver) = ver else { continue };
        let Some(api_spec) = reg.apis.get(&format!("{api_name}/{ver}")) else {
            continue;
        };

        for m in api_spec.methods.values() {
            let Some((coll_full, m_leaf)) = m.method_id.rsplit_once('.') else {
                continue;
            };
            let m_leaf_lower = m_leaf.to_ascii_lowercase();
            let method_match_bonus = target_methods
                .iter()
                .position(|t| t == &m_leaf_lower)
                .map(|idx| 100 - (idx as i32 * 10));
            let Some(mut score) = method_match_bonus else {
                continue;
            };

            let coll_lower = coll_full.to_ascii_lowercase();
            // Boost explicit collection match from .py source
            if let Some((ref ec_api, ref ec_rest)) = explicit_coll
                && ec_api == api_name
                && coll_lower.ends_with(&ec_rest.to_ascii_lowercase())
            {
                score += 250;
            }

            // Score subresource segment matches (e.g. `spanner instances backups list`)
            let coll_segs: Vec<String> = coll_full
                .split('.')
                .map(|s| s.to_ascii_lowercase())
                .collect();
            let mut matched_segs = 0;
            for seg in &middle {
                if coll_segs.iter().any(|cs| cs == seg) {
                    score += 90;
                    matched_segs += 1;
                } else if coll_segs
                    .iter()
                    .any(|cs| cs.ends_with(seg) || seg.ends_with(cs.as_str()))
                {
                    score += 40;
                    matched_segs += 1;
                }
            }
            if !middle.is_empty() && matched_segs == 0 {
                // Penalize completely unrelated collections when subresource was specified
                score -= 80;
            }
            // Prefer exact last collection segment matching last middle token over suffix/prefix match
            if let (Some(last_mid), Some(last_coll)) = (middle.last(), coll_segs.last()) {
                if last_coll == last_mid {
                    score += 200;
                } else if last_coll.ends_with(last_mid) || last_mid.ends_with(last_coll.as_str()) {
                    score += 80;
                }
            }
            // Prefer `projects.*` collections over `publishers.*` unless the command itself names `publishers`
            if coll_segs.iter().any(|cs| cs == "projects")
                && !middle.iter().any(|m| m.contains("publisher"))
            {
                score += 20;
            }
            // Prefer shorter/canonical paths (e.g. projects.locations.* over deeply nested)
            score -= coll_segs.len() as i32 * 2;

            if score >= 80 && best.as_ref().map(|b| score > b.0).unwrap_or(true) {
                best = Some((
                    score,
                    api_name.clone(),
                    ver.to_string(),
                    coll_full.to_string(),
                    m_leaf.to_string(),
                ));
            }
        }
    }

    let decl = best.map(|(_, _api, ver, coll, method)| {
        let is_list = method == "list"
            || method == "aggregatedList"
            || method == "search"
            || method.starts_with("list");
        let is_set_iam = leaf == "set-iam-policy" || method.eq_ignore_ascii_case("setIamPolicy");
        let mut synth_params = params.clone();
        if is_set_iam
            && !synth_params
                .iter()
                .any(|p| p.api_field == "__policy_file__")
        {
            synth_params.push(DeclarativeParam {
                arg_name: "policy-file".to_string(),
                api_field: "__policy_file__".to_string(),
                required: true,
                repeated: false,
                append: false,
                param_type: "str".to_string(),
                default_value: None,
                help_text: String::new(),
                choices: BTreeMap::new(),
                is_positional: true,
                hidden: false,
                secondary_collection: None,
                secondary_resource_method_param: None,
                processor: None,
                release_tracks: Vec::new(),
                ..Default::default()
            });
        }
        let is_prompted_delete = leaf == "delete"
            && method.eq_ignore_ascii_case("delete")
            && !matches!(
                cmd_parts.first().map(|s| s.as_str()),
                Some("pubsub" | "storage")
            );
        let is_get_iam = leaf == "get-iam-policy" || method.eq_ignore_ascii_case("getIamPolicy");
        let is_ops_wait = leaf == "wait"
            && (coll.contains("operations") || cmd_parts.iter().any(|p| p == "operations"));
        let async_coll_wait = if is_ops_wait {
            Some(coll.clone())
        } else {
            None
        };
        DeclarativeCommandSpec {
            api_version: Some(ver),
            track_api_versions: BTreeMap::new(),
            collection: coll,
            alt_collections: Vec::new(),
            track_collections: BTreeMap::new(),
            track_resource_refs: BTreeMap::new(),
            track_resource_inlines: BTreeMap::new(),
            track_async_collections: BTreeMap::new(),
            method,
            static_fields: BTreeMap::new(),
            track_static_fields: BTreeMap::new(),
            declarative_tracks: Vec::new(),
            resource_ref: None,
            resource_inline: None,
            resource_is_positional: !is_list,
            params: synth_params,
            output_format: output_format.clone(),
            track_output_formats: BTreeMap::new(),
            response_id_field: None,
            response_result_attribute: None,
            async_collection: async_coll_wait,
            async_extract_resource_result: !is_ops_wait,
            iam_policy_version: None,
            track_iam_policy_versions: BTreeMap::new(),
            iam_get_policy_version_path: None,
            iam_set_policy_request_path: None,
            update_read_modify_update: false,
            update_disable_auto_field_mask: false,
            has_additional_arguments_hook: false,
            removed_flags: Vec::new(),
            is_list,
            request_id_field: None,
            disable_paging_flags: false,
            command_type: if is_set_iam {
                Some("SET_IAM_POLICY".to_string())
            } else if is_get_iam {
                Some("GET_IAM_POLICY".to_string())
            } else if leaf == "add-iam-policy-binding" {
                Some("ADD_IAM_POLICY_BINDING".to_string())
            } else if leaf == "remove-iam-policy-binding" {
                Some("REMOVE_IAM_POLICY_BINDING".to_string())
            } else if is_prompted_delete {
                Some("DELETE".to_string())
            } else if is_ops_wait {
                Some("WAIT".to_string())
            } else {
                None
            },
            groups: Vec::new(),
            resource_method_params: BTreeMap::new(),
            set_iam_policy_has_update_mask: false,
            body_name_mode: None,
            excluded_flags: Vec::new(),
            confirmation_prompt: if is_prompted_delete {
                Some("You are about to delete {resource} [{__name__}]".to_string())
            } else {
                None
            },
            default_continue: true,
            output_flatten: Vec::new(),
            async_result_attribute: None,
            async_method: None,
            async_api_version: None,
            async_request_issued_message: None,
            disable_pagination: false,
            disable_resource_check: false,
            display_resource_type: None,
            deprecate_is_removed: false,
            deprecate_warning: None,
            deprecate_error: None,
            response_error_field: None,
            response_error_code_field: None,
            response_error_message_field: None,
            regional_endpoint_compatibility: None,
            repeated_message_paths: Vec::new(),
            arg_dict_specs: BTreeMap::new(),
            arg_object_schemas: BTreeMap::new(),
            tree_flags_validated: false,
            update_mask_path: None,
            import_abort_if_equivalent: false,
            import_create_if_not_exists: false,
            import_create_method: None,
            import_create_collection: None,
            import_required_fields: Vec::new(),
            export_schema_fields: Vec::new(),
        }
    });

    (brief, output_format, params, decl)
}

fn to_camel_case(kebab: &str) -> String {
    let mut out = String::new();
    let mut upper = false;
    for ch in kebab.chars() {
        if ch == '-' || ch == '_' {
            upper = true;
        } else if upper {
            out.push(ch.to_ascii_uppercase());
            upper = false;
        } else {
            out.push(ch);
        }
    }
    out
}

fn map_leaf_to_api_methods(leaf: &str) -> Vec<String> {
    let mut out: Vec<String> = match leaf {
        "list" => vec!["list", "aggregatedlist", "search", "query"],
        "describe" | "get" | "show" => vec!["get", "describe"],
        "create" => vec!["create", "insert"],
        "delete" | "remove" => vec!["delete", "remove"],
        "update" | "edit" | "modify" => vec!["patch", "update"],
        "get-iam-policy" => vec!["getiampolicy"],
        "set-iam-policy" => vec!["setiampolicy"],
        // Never blindly synthesize add/remove-iam-policy-binding onto setIamPolicy/patch:
        // read-modify-write IAM mutations must be implemented natively to avoid wiping policies.
        "add-iam-policy-binding" | "remove-iam-policy-binding" => return vec![],
        "test-iam-permissions" => vec!["testiampermissions"],
        "cancel" => vec!["cancel"],
        "wait" => vec!["wait", "get"],
        "enable" => vec!["enable"],
        "disable" => vec!["disable"],
        "pause" => vec!["pause"],
        "resume" => vec!["resume"],
        "start" => vec!["start"],
        "stop" => vec!["stop"],
        "reset" => vec!["reset"],
        "restart" => vec!["restart"],
        "run" => vec!["run", "execute"],
        "export" => vec!["export", "exportdata"],
        "import" => vec!["import", "importdata"],
        "restore" => vec!["restore"],
        "clone" => vec!["clone"],
        "promote" => vec!["promote"],
        "deploy" => vec!["deploy", "create"],
        "undelete" => vec!["undelete"],
        "rollback" => vec!["rollback"],
        "publish" => vec!["publish"],
        "pull" => vec!["pull"],
        "ack" => vec!["acknowledge"],
        "access" => vec!["access"],
        "destroy" => vec!["destroy"],
        "sign" => vec!["asymmetricsign", "sign"],
        "encrypt" => vec!["encrypt"],
        "decrypt" => vec!["decrypt"],
        _ => vec![],
    }
    .into_iter()
    .map(|s| s.to_string())
    .collect();

    // Always include direct normalized leaf name (e.g. `attach-disk` -> `attachdisk`, `set-labels` -> `setlabels`)
    let norm = leaf.replace('-', "").to_ascii_lowercase();
    if !norm.is_empty() && !out.contains(&norm) {
        out.push(norm);
    }
    // Also support prefix verbs like `list-*`, `get-*`, `set-*`, `add-*`, `remove-*`, `create-*`, `delete-*`
    if let Some((prefix, _)) = leaf.split_once('-') {
        let fallback = match prefix {
            "list" => Some("list"),
            "get" => Some("get"),
            "set" => Some("patch"),
            "add" | "remove" | "update" => Some("patch"),
            "create" => Some("create"),
            "delete" => Some("delete"),
            _ => None,
        };
        if let Some(fb) = fallback
            && !out.iter().any(|x| x == fb)
        {
            out.push(fb.to_string());
        }
    }
    out
}

fn resolve_candidate_apis(
    top: &str,
    explicit_api: Option<&str>,
    explicit_coll_api: Option<&str>,
    reg: &SdkRegistry,
) -> Vec<String> {
    let mut out = Vec::new();
    let mut push_if = |name: &str| {
        if reg.default_api_versions.contains_key(name) && !out.iter().any(|x| x == name) {
            out.push(name.to_string());
        }
    };

    if let Some(a) = explicit_api {
        push_if(a);
    }
    if let Some(a) = explicit_coll_api {
        push_if(a);
    }

    // Direct match and normalized match (remove hyphens/underscores)
    let stripped = top.replace('-', "");
    push_if(top);
    push_if(&stripped);
    push_if(&format!("cloud{stripped}"));

    // Explicit surface-group -> GCP API mappings for groups whose names differ from API IDs
    let aliases: &[&str] = match top {
        "ai" => &["aiplatform"],
        "ai-platform" => &["ml", "aiplatform"],
        "active-directory" => &["managedidentities"],
        "app" => &["appengine"],
        "artifacts" => &["artifactregistry"],
        "asset" => &["cloudasset"],
        "assured" => &["assuredworkloads"],
        "bigtable" => &["bigtableadmin"],
        "billing" => &["cloudbilling"],
        "bms" => &["baremetalsolution"],
        "builds" => &["cloudbuild"],
        "database-migration" => &["datamigration"],
        "deploy" => &["clouddeploy"],
        "deployment-manager" => &["deploymentmanager"],
        "domains" => &["domains"],
        "endpoints" => &["servicemanagement", "servicecontrol"],
        "error-reporting" => &["clouderrorreporting"],
        "filestore" => &["file"],
        "functions" => &["cloudfunctions"],
        "identity" => &["cloudidentity"],
        "infra-manager" => &["config"],
        "kms" => &["cloudkms"],
        "logging" => &["logging"],
        "media" => &["livestream", "video"],
        "ml" => &["vision", "language", "speech", "videointelligence"],
        "monitoring" => &["monitoring"],
        "org-policies" => &["orgpolicy"],
        "organizations" | "projects" | "resource-manager" => &["cloudresourcemanager"],
        "pam" => &["privilegedaccessmanager"],
        "privateca" => &["privateca"],
        "quotas" => &["cloudquotas"],
        "recaptcha" => &["recaptchaenterprise"],
        "resource-config" => &["krmapihosting"],
        "scc" => &["securitycenter"],
        "scheduler" => &["cloudscheduler"],
        "secrets" => &["secretmanager"],
        "services" => &["serviceusage"],
        "source" => &["sourcerepo"],
        "source-manager" => &["securesourcemanager"],
        "sql" => &["sqladmin"],
        "tasks" => &["cloudtasks"],
        "trace" => &["cloudtrace"],
        "transfer" => &["storagetransfer"],
        "vmware" => &["vmwareengine"],
        _ => &[],
    };
    for &a in aliases {
        push_if(a);
    }
    out
}

#[derive(Debug, Clone)]
enum MsgFieldKind {
    Bool,
    Int32,
    Int64,
    Float,
    Enum(Vec<String>),
    Other,
    Message(String),
}

#[derive(Debug, Clone)]
struct MsgFieldInfo {
    kind: MsgFieldKind,
    repeated: bool,
}

type ApiMessageTypes = BTreeMap<(String, String), BTreeMap<String, BTreeMap<String, MsgFieldInfo>>>;

fn parse_all_message_types(apis_dir: &Path) -> ApiMessageTypes {
    let mut out: ApiMessageTypes = BTreeMap::new();
    let class_re = Regex::new(r"^(\s*)class\s+([A-Za-z0-9_]+)\(_messages\.Message\):").unwrap();
    let enum_class_re = Regex::new(r"^(\s*)class\s+([A-Za-z0-9_]+)\(_messages\.Enum\):").unwrap();
    let enum_val_re = Regex::new(r"^\s+([A-Za-z][A-Za-z0-9_]*)\s*=\s*\d+").unwrap();
    let enum_field_re = Regex::new(
        r#"^\s+([A-Za-z0-9_]+)\s*=\s*_messages\.EnumField\(\s*['"]([A-Za-z0-9_.]+)['"]"#,
    )
    .unwrap();
    let scalar_re = Regex::new(
        r"^\s+([A-Za-z0-9_]+)\s*=\s*_messages\.(BooleanField|IntegerField|FloatField|StringField|BytesField)\(",
    )
    .unwrap();
    let msg_re = Regex::new(
        r#"^\s+([A-Za-z0-9_]+)\s*=\s*_messages\.MessageField\(\s*['"]([A-Za-z0-9_.]+)['"]"#,
    )
    .unwrap();

    let Ok(api_entries) = fs::read_dir(apis_dir) else {
        return out;
    };
    for api_entry in api_entries.flatten() {
        if !api_entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            continue;
        }
        let api_name = api_entry.file_name().to_string_lossy().to_string();
        if api_name.starts_with('_') {
            continue;
        }
        let Ok(ver_entries) = fs::read_dir(api_entry.path()) else {
            continue;
        };
        for ver_entry in ver_entries.flatten() {
            if !ver_entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                continue;
            }
            let ver_name = ver_entry.file_name().to_string_lossy().to_string();
            if ver_name.starts_with('_') {
                continue;
            }
            let msg_path = ver_entry
                .path()
                .join(format!("{api_name}_{ver_name}_messages.py"));
            let Ok(src) = fs::read_to_string(&msg_path) else {
                continue;
            };
            let mut api_msgs: BTreeMap<String, BTreeMap<String, MsgFieldInfo>> = BTreeMap::new();
            // Collect enum definitions keyed by `(enclosing_msg_class_or_empty, enum_name)` and bare `enum_name`
            let mut api_enums: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
            let mut class_stack: Vec<(usize, String, bool)> = Vec::new(); // (indent, name, is_enum)
            let mut pending_field: Option<(String, String, i32)> = None;
            let mut pending_enum_refs: Vec<(String, String, String, bool)> = Vec::new();
            for line in src.lines() {
                if let Some((ref cls, ref fld, ref mut paren_bal)) = pending_field {
                    if let Some(info) = api_msgs.get_mut(cls).and_then(|m| m.get_mut(fld)) {
                        if line.contains("repeated=True") {
                            info.repeated = true;
                        }
                        if matches!(info.kind, MsgFieldKind::Int64)
                            && (line.contains("Variant.INT32")
                                || line.contains("Variant.UINT32")
                                || line.contains("Variant.SINT32")
                                || line.contains("Variant.FIXED32")
                                || line.contains("Variant.SFIXED32"))
                        {
                            info.kind = MsgFieldKind::Int32;
                        }
                    }
                    *paren_bal += line.bytes().filter(|&b| b == b'(').count() as i32
                        - line.bytes().filter(|&b| b == b')').count() as i32;
                    if *paren_bal <= 0 {
                        pending_field = None;
                    }
                    continue;
                }
                if let Some(cap) = class_re.captures(line) {
                    let indent = cap[1].len();
                    let name = cap[2].to_string();
                    while class_stack.last().is_some_and(|(ci, _, _)| *ci >= indent) {
                        class_stack.pop();
                    }
                    class_stack.push((indent, name, false));
                    continue;
                }
                if let Some(cap) = enum_class_re.captures(line) {
                    let indent = cap[1].len();
                    let name = cap[2].to_string();
                    while class_stack.last().is_some_and(|(ci, _, _)| *ci >= indent) {
                        class_stack.pop();
                    }
                    class_stack.push((indent, name, true));
                    continue;
                }
                let trimmed = line.trim();
                if trimmed.is_empty() || trimmed.starts_with('#') {
                    continue;
                }
                let line_indent = line.len() - line.trim_start().len();
                while class_stack
                    .last()
                    .is_some_and(|(ci, _, _)| *ci >= line_indent)
                {
                    class_stack.pop();
                }
                let Some((_, cur_class, is_enum)) = class_stack.last() else {
                    continue;
                };
                let qual_class: String = class_stack
                    .iter()
                    .filter(|(_, _, ie)| !*ie)
                    .map(|(_, n, _)| n.as_str())
                    .collect::<Vec<_>>()
                    .join(".");
                if *is_enum {
                    if let Some(cap) = enum_val_re.captures(line) {
                        let variant = cap[1].to_string();
                        api_enums
                            .entry((qual_class.clone(), cur_class.clone()))
                            .or_default()
                            .push(variant.clone());
                        api_enums
                            .entry((String::new(), cur_class.clone()))
                            .or_default()
                            .push(variant);
                    }
                    continue;
                }
                let repeated = line.contains("repeated=True");
                let paren_bal = line.bytes().filter(|&b| b == b'(').count() as i32
                    - line.bytes().filter(|&b| b == b')').count() as i32;
                if let Some(cap) = enum_field_re.captures(line) {
                    let field_name = cap[1].to_string();
                    let enum_ref = cap[2].rsplit('.').next().unwrap_or(&cap[2]).to_string();
                    api_msgs.entry(qual_class.clone()).or_default().insert(
                        field_name.clone(),
                        MsgFieldInfo {
                            kind: MsgFieldKind::Other,
                            repeated,
                        },
                    );
                    pending_enum_refs.push((
                        qual_class.clone(),
                        field_name.clone(),
                        enum_ref,
                        repeated,
                    ));
                    if paren_bal > 0 {
                        pending_field = Some((qual_class.clone(), field_name, paren_bal));
                    }
                } else if let Some(cap) = scalar_re.captures(line) {
                    let field_name = cap[1].to_string();
                    let kind = match &cap[2] {
                        "BooleanField" => MsgFieldKind::Bool,
                        "IntegerField" => {
                            // Upstream apitools default `IntegerField` variant is INT64 (Proto3 JSON string!).
                            if line.contains("Variant.INT32")
                                || line.contains("Variant.UINT32")
                                || line.contains("Variant.SINT32")
                                || line.contains("Variant.FIXED32")
                                || line.contains("Variant.SFIXED32")
                            {
                                MsgFieldKind::Int32
                            } else {
                                MsgFieldKind::Int64
                            }
                        }
                        "FloatField" => MsgFieldKind::Float,
                        _ => MsgFieldKind::Other,
                    };
                    api_msgs
                        .entry(qual_class.clone())
                        .or_default()
                        .insert(field_name.clone(), MsgFieldInfo { kind, repeated });
                    if paren_bal > 0 {
                        pending_field = Some((qual_class.clone(), field_name, paren_bal));
                    }
                } else if let Some(cap) = msg_re.captures(line) {
                    let field_name = cap[1].to_string();
                    let raw_target = cap[2].to_string();
                    api_msgs.entry(qual_class.clone()).or_default().insert(
                        field_name.clone(),
                        MsgFieldInfo {
                            kind: MsgFieldKind::Message(raw_target),
                            repeated,
                        },
                    );
                    if paren_bal > 0 {
                        pending_field = Some((qual_class.clone(), field_name, paren_bal));
                    }
                }
            }
            // Resolve nested message class targets (e.g. `ActionSettingsValue` -> `Parent.ActionSettingsValue`,
            // `AdditionalProperty` -> `Parent.ActionSettingsValue.AdditionalProperty`) before storing.
            let known_classes: BTreeSet<String> = api_msgs.keys().cloned().collect();
            for (cls, fields) in &mut api_msgs {
                for fi in fields.values_mut() {
                    if let MsgFieldKind::Message(ref mut target) = fi.kind {
                        let nested = format!("{cls}.{target}");
                        if known_classes.contains(&nested) {
                            *target = nested;
                        } else if !known_classes.contains(target.as_str()) {
                            // Try walking enclosing scopes (sibling nested class) or short leaf name
                            let mut resolved = None;
                            let mut scope = cls.as_str();
                            while let Some((parent, _)) = scope.rsplit_once('.') {
                                let cand = format!("{parent}.{target}");
                                if known_classes.contains(&cand) {
                                    resolved = Some(cand);
                                    break;
                                }
                                scope = parent;
                            }
                            if let Some(r) = resolved {
                                *target = r;
                            } else if let Some(leaf) = target.rsplit('.').next()
                                && known_classes.contains(leaf)
                            {
                                *target = leaf.to_string();
                            }
                        }
                    }
                }
            }
            for (cls, fld, enum_name, _) in pending_enum_refs {
                if let Some(variants) = api_enums
                    .get(&(cls.clone(), enum_name.clone()))
                    .or_else(|| api_enums.get(&(String::new(), enum_name)))
                    && let Some(info) = api_msgs.get_mut(&cls).and_then(|m| m.get_mut(&fld))
                {
                    info.kind = MsgFieldKind::Enum(variants.clone());
                }
            }
            if !api_msgs.is_empty() {
                out.insert((api_name.clone(), ver_name), api_msgs);
            }
        }
    }
    out
}

fn infer_implicit_param_types(
    reg: &mut SdkRegistry,
    msg_types: &ApiMessageTypes,
    explicit_no_repeat: &BTreeSet<(String, String)>,
    sdk_root: &Path,
) {
    for (cmd_path, entry) in reg.commands.iter_mut() {
        let Some(ref mut spec) = entry.declarative else {
            continue;
        };
        let Some((api_name, _)) = spec.collection.split_once('.') else {
            continue;
        };
        let resolved_api_name = match api_name {
            "sql" => "sqladmin",
            "transfer" => "storagetransfer",
            other => other,
        };
        let default_ver = spec
            .api_version
            .clone()
            .or_else(|| reg.default_api_versions.get(resolved_api_name).cloned());
        let method_id = format!("{}.{}", spec.collection, spec.method);
        // R25-S2-13: Load upstream JSON-Schema YAML (`$SDK_ROOT/lib/googlecloudsdk/schemas/<api>/<ver>/<Msg>.yaml`)
        // for declarative `IMPORT` & `EXPORT` commands so `IMPORT` validates required fields and
        // `EXPORT` strips output-only fields (e.g. `createTime`, `updateTime`, `etag`).
        if matches!(spec.command_type.as_deref(), Some("IMPORT" | "EXPORT"))
            && let Some(ref ver) = default_ver
            && let Some(api) = reg.apis.get(&format!("{resolved_api_name}/{ver}"))
            && let Some(method) = api.methods.get(&method_id)
        {
            let target_msg_name: Option<String> = if spec.command_type.as_deref() == Some("EXPORT")
            {
                method.response_type_name.clone()
            } else if let Some(req_type) = method.request_type_name.as_deref()
                && let Some(rf) = method.request_field.as_deref()
                && let Some(api_msgs) = msg_types.get(&(resolved_api_name.to_string(), ver.clone()))
                && let Some(MsgFieldKind::Message(m)) = api_msgs
                    .get(req_type)
                    .and_then(|mm| mm.get(rf))
                    .map(|fi| &fi.kind)
            {
                Some(m.clone())
            } else {
                method.response_type_name.clone()
            };
            if let Some(msg_name) = target_msg_name {
                let schema_path = sdk_root
                    .join("lib/googlecloudsdk/schemas")
                    .join(resolved_api_name)
                    .join(ver)
                    .join(format!("{msg_name}.yaml"));
                if let Ok(raw_schema) = fs::read_to_string(&schema_path)
                    && let Ok(doc) = serde_yaml_ng::from_str::<serde_yaml_ng::Value>(&raw_schema)
                    && let Some(smap) = doc.as_mapping()
                {
                    if let Some(req_seq) = smap.get("required").and_then(|v| v.as_sequence()) {
                        spec.import_required_fields = req_seq
                            .iter()
                            .filter_map(|v| v.as_str().map(|s| s.to_string()))
                            .collect();
                    }
                    if let Some(props_map) = smap.get("properties").and_then(|v| v.as_mapping()) {
                        spec.export_schema_fields = props_map
                            .keys()
                            .filter_map(|k| k.as_str())
                            .filter(|k| !matches!(*k, "COMMENT" | "UNKNOWN"))
                            .map(|k| k.to_string())
                            .collect();
                    }
                }
            }
        }
        // R18-S2-12: Infer whether `SET_IAM_POLICY`'s SetIamPolicyRequest message has `updateMask`
        if spec.command_type.as_deref() == Some("SET_IAM_POLICY")
            && let Some(ref ver) = default_ver
            && let Some(api) = reg.apis.get(&format!("{resolved_api_name}/{ver}"))
            && let Some(method) = api.methods.get(&method_id)
            && let Some(req_type) = method.request_type_name.as_deref()
            && let Some(api_msgs) = msg_types.get(&(resolved_api_name.to_string(), ver.clone()))
        {
            let target_msg = method
                .request_field
                .as_deref()
                .and_then(|rf| api_msgs.get(req_type).and_then(|m| m.get(rf)))
                .and_then(|fi| match &fi.kind {
                    MsgFieldKind::Message(m) => Some(m.as_str()),
                    _ => None,
                })
                .unwrap_or(req_type);
            if api_msgs
                .get(target_msg)
                .is_some_and(|m| m.contains_key("updateMask"))
            {
                spec.set_iam_policy_has_update_mask = true;
            }
        }
        // R20-S2-2: Detect exact `updateMask`/`fieldMask` path (top-level query/request field
        // or body-nested `<request_field>.updateMask` / `<request_field>.fieldMask`).
        if !spec.update_disable_auto_field_mask
            && spec.update_mask_path.is_none()
            && (spec.command_type.as_deref() == Some("UPDATE") || spec.method == "patch")
            && let Some(ref ver) = default_ver
            && let Some(api) = reg.apis.get(&format!("{resolved_api_name}/{ver}"))
            && let Some(method) = api.methods.get(&method_id)
        {
            if method.query_params.iter().any(|q| q == "updateMask") {
                spec.update_mask_path = Some("updateMask".to_string());
            } else if method.query_params.iter().any(|q| q == "fieldMask") {
                spec.update_mask_path = Some("fieldMask".to_string());
            } else if let Some(req_type) = method.request_type_name.as_deref()
                && let Some(api_msgs) = msg_types.get(&(resolved_api_name.to_string(), ver.clone()))
            {
                if api_msgs
                    .get(req_type)
                    .is_some_and(|m| m.contains_key("updateMask"))
                {
                    spec.update_mask_path = Some("updateMask".to_string());
                } else if api_msgs
                    .get(req_type)
                    .is_some_and(|m| m.contains_key("fieldMask"))
                {
                    spec.update_mask_path = Some("fieldMask".to_string());
                } else if let Some(rf) = method.request_field.as_deref()
                    && let Some(rf_msg) =
                        api_msgs
                            .get(req_type)
                            .and_then(|m| m.get(rf))
                            .and_then(|fi| match &fi.kind {
                                MsgFieldKind::Message(m) => Some(m.as_str()),
                                _ => None,
                            })
                {
                    if api_msgs
                        .get(rf_msg)
                        .is_some_and(|m| m.contains_key("updateMask"))
                    {
                        spec.update_mask_path = Some(format!("{rf}.updateMask"));
                    } else if api_msgs
                        .get(rf_msg)
                        .is_some_and(|m| m.contains_key("fieldMask"))
                    {
                        spec.update_mask_path = Some(format!("{rf}.fieldMask"));
                    }
                }
            }
        }
        // R19-S2-6 + R21-S2-13 + R27-S2-12: Mark paginated `command_type: GENERIC` commands as
        // `is_list = true` ONLY when their API method accepts `pageToken` AND its response message
        // has EXACTLY ONE repeated MessageField (matching upstream `registry.py:269-274`).
        if !spec.disable_paging_flags
            && !spec.is_list
            && spec.command_type.as_deref() == Some("GENERIC")
            && let Some(ref ver) = default_ver
            && let Some(api) = reg.apis.get(&format!("{resolved_api_name}/{ver}"))
            && let Some(method) = api.methods.get(&method_id)
            && method.query_params.iter().any(|q| q == "pageToken")
            && let Some(resp_type) = method.response_type_name.as_deref()
            && let Some(api_msgs) = msg_types.get(&(resolved_api_name.to_string(), ver.clone()))
            && api_msgs.get(resp_type).is_some_and(|m| {
                m.values()
                    .filter(|fi| fi.repeated && matches!(fi.kind, MsgFieldKind::Message(_)))
                    .count()
                    == 1
            })
        {
            spec.is_list = true;
        }
        // R21-S2-6: Distinguish repeated key/value message lists from protobuf maps on
        // `clearable: true` params: if `<base_field>` is directly a repeated MessageField
        // (not a protobuf `additionalProperties` map wrapper), rename `--update-<name>` to
        // `--add-<name>` (`__add_list__:<base_field>`).
        if let Some(ref ver) = default_ver
            && let Some(api) = reg.apis.get(&format!("{resolved_api_name}/{ver}"))
            && let Some(method) = api.methods.get(&method_id)
            && let Some(req_type) = method.request_type_name.as_deref()
            && let Some(api_msgs) = msg_types.get(&(resolved_api_name.to_string(), ver.clone()))
        {
            let mut repeated_kv_bases: BTreeSet<String> = BTreeSet::new();
            for p in &spec.params {
                if let Some(base_field) = p.api_field.strip_prefix("__update_map__:") {
                    let mut cur_msg = req_type;
                    let segs: Vec<&str> = base_field.split('.').collect();
                    for (idx, &seg) in segs.iter().enumerate() {
                        let Some(fields) = api_msgs.get(cur_msg) else {
                            break;
                        };
                        let Some(fi) = fields.get(seg) else {
                            break;
                        };
                        if idx + 1 == segs.len() {
                            if fi.repeated
                                && matches!(fi.kind, MsgFieldKind::Message(_))
                                && seg != "additionalProperties"
                            {
                                repeated_kv_bases.insert(base_field.to_string());
                            }
                        } else if let MsgFieldKind::Message(ref next_msg) = fi.kind {
                            cur_msg = next_msg.as_str();
                        } else {
                            break;
                        }
                    }
                }
            }
            if !repeated_kv_bases.is_empty() {
                let mut renamed_update_to_add: Vec<(String, String)> = Vec::new();
                for p in &mut spec.params {
                    if let Some(bf) = p.api_field.strip_prefix("__update_map__:")
                        && repeated_kv_bases.contains(bf)
                        && let Some(rest) = p.arg_name.strip_prefix("update-").map(str::to_string)
                    {
                        let old_name = p.arg_name.clone();
                        let new_name = format!("add-{rest}");
                        p.arg_name = new_name.clone();
                        p.api_field = format!("__add_list__:{bf}");
                        p.repeated = true;
                        renamed_update_to_add.push((old_name, new_name));
                    } else if let Some(bf) = p.api_field.strip_prefix("__remove_map__:")
                        && repeated_kv_bases.contains(bf)
                    {
                        p.api_field = format!("__remove_list__:{bf}");
                        p.repeated = true;
                    } else if let Some(bf) = p.api_field.strip_prefix("__clear_map__:")
                        && repeated_kv_bases.contains(bf)
                    {
                        p.api_field = format!("__clear_list__:{bf}");
                    }
                }
                // Update mutex group references (`update-<rest>` -> `add-<rest>`) AND clone
                // `arg_dict_specs` from `<rest>` onto `add-<rest>` and `remove-<rest>`.
                for (old_name, new_name) in &renamed_update_to_add {
                    for grp in &mut spec.groups {
                        for branch in &mut grp.branches {
                            for f in branch.iter_mut() {
                                if f == old_name {
                                    *f = new_name.clone();
                                }
                            }
                        }
                    }
                    if let Some(rest) = new_name.strip_prefix("add-") {
                        if let Some(base_spec) = spec.arg_dict_specs.get(rest).cloned() {
                            spec.arg_dict_specs
                                .insert(format!("add-{rest}"), base_spec.clone());
                            spec.arg_dict_specs
                                .insert(format!("remove-{rest}"), base_spec);
                        }
                        if let Some(base_obj) = spec.arg_object_schemas.get(rest).cloned() {
                            spec.arg_object_schemas
                                .insert(format!("add-{rest}"), base_obj.clone());
                            spec.arg_object_schemas
                                .insert(format!("remove-{rest}"), base_obj);
                        }
                    }
                }
            }
            // R23-S2-8 + R24-S2-1/4/5/6: Compile & merge recursive protobuf + YAML `spec:` schemas
            // for `arg_object` params and `arg_dict_specs` using per-track API versions!
            fn build_arg_obj_schema(
                api_msgs: &BTreeMap<String, BTreeMap<String, MsgFieldInfo>>,
                msg_name: &str,
                depth: usize,
            ) -> Vec<ArgObjectFieldSchema> {
                if depth == 0 {
                    return Vec::new();
                }
                let Some(fields) = api_msgs.get(msg_name) else {
                    return Vec::new();
                };
                if fields.is_empty() || matches!(msg_name, "JsonValue" | "ExtraField" | "Struct") {
                    return Vec::new();
                }
                // Protobuf map wrapper (`additionalProperties` -> entry message with `key` + `value`):
                // emit a single `is_map_values: true` wildcard entry so runtime merges repeated
                // flags into a JSON Object and coerces every map value against its protobuf type.
                if fields.len() == 1
                    && let Some(ap) = fields.get("additionalProperties")
                {
                    if let MsgFieldKind::Message(ref entry_msg) = ap.kind
                        && let Some(val_fi) = api_msgs.get(entry_msg).and_then(|m| m.get("value"))
                    {
                        let (kind, choices, subfields) = match &val_fi.kind {
                            MsgFieldKind::Bool => ("bool".to_string(), BTreeMap::new(), Vec::new()),
                            MsgFieldKind::Int32 => {
                                ("int32".to_string(), BTreeMap::new(), Vec::new())
                            }
                            MsgFieldKind::Int64 => {
                                ("int64".to_string(), BTreeMap::new(), Vec::new())
                            }
                            MsgFieldKind::Float => {
                                ("float".to_string(), BTreeMap::new(), Vec::new())
                            }
                            MsgFieldKind::Enum(variants) => {
                                let mut cm = BTreeMap::new();
                                for v in variants {
                                    cm.insert(v.to_ascii_lowercase().replace('_', "-"), v.clone());
                                }
                                ("enum".to_string(), cm, Vec::new())
                            }
                            MsgFieldKind::Other => ("str".to_string(), BTreeMap::new(), Vec::new()),
                            MsgFieldKind::Message(val_msg) => {
                                let subs = build_arg_obj_schema(api_msgs, val_msg, depth - 1);
                                let k = if subs.is_empty() {
                                    "any".to_string()
                                } else {
                                    "message".to_string()
                                };
                                (k, BTreeMap::new(), subs)
                            }
                        };
                        return vec![ArgObjectFieldSchema {
                            name: "*".to_string(),
                            api_field: "*".to_string(),
                            kind,
                            repeated: false,
                            required: false,
                            default_value: None,
                            is_map_values: true,
                            choices,
                            subfields,
                        }];
                    }
                    return vec![ArgObjectFieldSchema {
                        name: "*".to_string(),
                        api_field: "*".to_string(),
                        kind: "any".to_string(),
                        repeated: false,
                        required: false,
                        default_value: None,
                        is_map_values: true,
                        choices: BTreeMap::new(),
                        subfields: Vec::new(),
                    }];
                }
                let mut out = Vec::new();
                for (fname, fi) in fields {
                    let (kind, choices, subfields) = match &fi.kind {
                        MsgFieldKind::Bool => ("bool".to_string(), BTreeMap::new(), Vec::new()),
                        MsgFieldKind::Int32 => ("int32".to_string(), BTreeMap::new(), Vec::new()),
                        MsgFieldKind::Int64 => ("int64".to_string(), BTreeMap::new(), Vec::new()),
                        MsgFieldKind::Float => ("float".to_string(), BTreeMap::new(), Vec::new()),
                        MsgFieldKind::Enum(variants) => {
                            let mut cm = BTreeMap::new();
                            for v in variants {
                                cm.insert(v.to_ascii_lowercase().replace('_', "-"), v.clone());
                            }
                            ("enum".to_string(), cm, Vec::new())
                        }
                        MsgFieldKind::Other => ("str".to_string(), BTreeMap::new(), Vec::new()),
                        MsgFieldKind::Message(sub_msg) => {
                            let subs = build_arg_obj_schema(api_msgs, sub_msg, depth - 1);
                            ("message".to_string(), BTreeMap::new(), subs)
                        }
                    };
                    out.push(ArgObjectFieldSchema {
                        name: fname.clone(),
                        api_field: fname.clone(),
                        kind,
                        repeated: fi.repeated,
                        required: false,
                        default_value: None,
                        is_map_values: false,
                        choices,
                        subfields,
                    });
                }
                out
            }

            fn enrich_yaml_arg_obj_schema(
                yaml_fields: &mut [ArgObjectFieldSchema],
                api_msgs: &BTreeMap<String, BTreeMap<String, MsgFieldInfo>>,
                cur_msg: &str,
                depth: usize,
            ) {
                if depth == 0 {
                    return;
                }
                for yf in yaml_fields.iter_mut() {
                    let mut m_cur = cur_msg;
                    let segs: Vec<&str> = yf.api_field.split('.').collect();
                    let mut leaf_fi: Option<&MsgFieldInfo> = None;
                    for (idx, &seg) in segs.iter().enumerate() {
                        let Some(fi) = api_msgs.get(m_cur).and_then(|m| m.get(seg)) else {
                            break;
                        };
                        if idx + 1 == segs.len() {
                            leaf_fi = Some(fi);
                        } else if let MsgFieldKind::Message(ref next_m) = fi.kind {
                            m_cur = next_m.as_str();
                        } else {
                            break;
                        }
                    }
                    if let Some(fi) = leaf_fi {
                        yf.repeated |= fi.repeated;
                        match &fi.kind {
                            MsgFieldKind::Bool if yf.kind.is_empty() => {
                                yf.kind = "bool".to_string();
                            }
                            MsgFieldKind::Int32
                                if yf.kind.is_empty()
                                    || matches!(yf.kind.as_str(), "int" | "long") =>
                            {
                                yf.kind = "int32".to_string();
                            }
                            MsgFieldKind::Int64 => {
                                yf.kind = "int64".to_string();
                            }
                            MsgFieldKind::Float if yf.kind.is_empty() => {
                                yf.kind = "float".to_string();
                            }
                            MsgFieldKind::Enum(variants) => {
                                yf.kind = "enum".to_string();
                                if yf.choices.is_empty() {
                                    for v in variants {
                                        yf.choices.insert(
                                            v.to_ascii_lowercase().replace('_', "-"),
                                            v.clone(),
                                        );
                                    }
                                }
                            }
                            MsgFieldKind::Message(sub_msg) => {
                                yf.kind = "message".to_string();
                                if yf.subfields.is_empty() {
                                    yf.subfields =
                                        build_arg_obj_schema(api_msgs, sub_msg, depth - 1);
                                } else {
                                    enrich_yaml_arg_obj_schema(
                                        &mut yf.subfields,
                                        api_msgs,
                                        sub_msg,
                                        depth - 1,
                                    );
                                }
                            }
                            MsgFieldKind::Other if yf.kind.is_empty() => {
                                yf.kind = "str".to_string();
                            }
                            _ => {}
                        }
                    }
                    if yf.kind.is_empty() {
                        yf.kind = if yf.subfields.is_empty() {
                            "str".to_string()
                        } else {
                            "message".to_string()
                        };
                    }
                }
            }

            let param_info_map: BTreeMap<String, (String, Vec<ReleaseTrack>)> = spec
                .params
                .iter()
                .map(|p| {
                    let stripped = p
                        .api_field
                        .strip_prefix("__add_list__:")
                        .or_else(|| p.api_field.strip_prefix("__remove_list__:"))
                        .or_else(|| p.api_field.strip_prefix("__update_map__:"))
                        .or_else(|| p.api_field.strip_prefix("__remove_map__:"))
                        .unwrap_or(&p.api_field);
                    let clean = stripped
                        .strip_suffix(".additionalProperties")
                        .unwrap_or(stripped);
                    (
                        p.arg_name.clone(),
                        (clean.to_string(), p.release_tracks.clone()),
                    )
                })
                .collect();

            type ApiMsgMap = BTreeMap<String, BTreeMap<String, MsgFieldInfo>>;
            let resolve_elem_msg =
                |base_field: &str, tracks: &[ReleaseTrack]| -> Option<(String, &ApiMsgMap)> {
                    let mut candidate_vers: Vec<String> = tracks
                        .iter()
                        .filter_map(|t| spec.track_api_versions.get(t).cloned())
                        .collect();
                    if let Some(ref dv) = default_ver
                        && !candidate_vers.contains(dv)
                    {
                        candidate_vers.push(dv.clone());
                    }
                    for v in spec.track_api_versions.values() {
                        if !candidate_vers.contains(v) {
                            candidate_vers.push(v.clone());
                        }
                    }
                    for v in candidate_vers {
                        if let Some(api) = reg.apis.get(&format!("{resolved_api_name}/{v}"))
                            && let Some(m) = api.methods.get(&method_id)
                            && let Some(rt) = m.request_type_name.as_deref()
                            && let Some(am) = msg_types.get(&(resolved_api_name.to_string(), v))
                        {
                            let mut cur_msg = Some(rt);
                            for seg in base_field.split('.') {
                                let Some(cm) = cur_msg else {
                                    break;
                                };
                                if let Some(fi) = am.get(cm).and_then(|mm| mm.get(seg))
                                    && let MsgFieldKind::Message(ref next_m) = fi.kind
                                {
                                    cur_msg = Some(next_m.as_str());
                                } else {
                                    cur_msg = None;
                                    break;
                                }
                            }
                            if let Some(em) = cur_msg {
                                return Some((em.to_string(), am));
                            }
                        }
                    }
                    None
                };

            for p in &spec.params {
                let pt_low = p.param_type.to_ascii_lowercase();
                if !(pt_low == "arg_object" || pt_low.contains("argobject")) {
                    continue;
                }
                let Some((base_field, p_tracks)) = param_info_map
                    .get(&p.arg_name)
                    .filter(|(s, _)| !s.is_empty())
                else {
                    continue;
                };
                if let Some((elem_msg, am)) = resolve_elem_msg(base_field, p_tracks) {
                    if let Some(existing_yaml) = spec.arg_object_schemas.get_mut(&p.arg_name) {
                        if existing_yaml.len() == 1 && existing_yaml[0].is_map_values {
                            let val_msg_opt = am
                                .get(&elem_msg)
                                .and_then(|m| m.get("additionalProperties"))
                                .and_then(|ap| match &ap.kind {
                                    MsgFieldKind::Message(entry_m) => am
                                        .get(entry_m)
                                        .and_then(|em| em.get("value"))
                                        .and_then(|vfi| match &vfi.kind {
                                            MsgFieldKind::Message(vm) => Some(vm.clone()),
                                            _ => None,
                                        }),
                                    _ => None,
                                });
                            if let Some(vm) = val_msg_opt {
                                if existing_yaml[0].subfields.is_empty() {
                                    existing_yaml[0].subfields = build_arg_obj_schema(am, &vm, 5);
                                } else {
                                    enrich_yaml_arg_obj_schema(
                                        &mut existing_yaml[0].subfields,
                                        am,
                                        &vm,
                                        5,
                                    );
                                }
                            }
                        } else {
                            enrich_yaml_arg_obj_schema(existing_yaml, am, &elem_msg, 5);
                        }
                    } else {
                        let schema = build_arg_obj_schema(am, &elem_msg, 5);
                        if !schema.is_empty() {
                            spec.arg_object_schemas.insert(p.arg_name.clone(), schema);
                        }
                    }
                } else if let Some(existing_yaml) = spec.arg_object_schemas.get_mut(&p.arg_name) {
                    fn fill_default_kinds(fs: &mut [ArgObjectFieldSchema]) {
                        for f in fs {
                            if f.kind.is_empty() {
                                f.kind = if f.subfields.is_empty() {
                                    "str".to_string()
                                } else {
                                    "message".to_string()
                                };
                            }
                            fill_default_kinds(&mut f.subfields);
                        }
                    }
                    fill_default_kinds(existing_yaml);
                }
            }
            // R22-S2-12 + R24-S2-5/6: Infer protobuf scalar, repeated, & enum subfield types on
            // `spec.arg_dict_specs` across ALL track API versions (including `v1alpha1`/`v1beta1`).
            for (arg_name, sfields) in &mut spec.arg_dict_specs {
                let Some((base_field, p_tracks)) =
                    param_info_map.get(arg_name).filter(|(s, _)| !s.is_empty())
                else {
                    continue;
                };
                let Some((elem_msg, am)) = resolve_elem_msg(base_field, p_tracks) else {
                    continue;
                };
                for sf in sfields.iter_mut() {
                    let mut m_cur = elem_msg.as_str();
                    let sub_segs: Vec<&str> = sf.api_field.split('.').collect();
                    for (idx, &seg) in sub_segs.iter().enumerate() {
                        let Some(fi) = am.get(m_cur).and_then(|m| m.get(seg)) else {
                            break;
                        };
                        if idx + 1 == sub_segs.len() {
                            if fi.repeated {
                                sf.repeated = true;
                            }
                            match &fi.kind {
                                MsgFieldKind::Bool if sf.param_type == "str" => {
                                    sf.param_type = "bool".to_string();
                                }
                                MsgFieldKind::Int32
                                    if matches!(sf.param_type.as_str(), "str" | "long") =>
                                {
                                    sf.param_type = "int32".to_string();
                                }
                                MsgFieldKind::Int64
                                    if matches!(sf.param_type.as_str(), "str" | "int" | "long") =>
                                {
                                    sf.param_type = "int64".to_string();
                                }
                                MsgFieldKind::Float if sf.param_type == "str" => {
                                    sf.param_type = "float".to_string();
                                }
                                MsgFieldKind::Enum(variants) if sf.choices.is_empty() => {
                                    for v in variants {
                                        let kebab = v.to_ascii_lowercase().replace('_', "-");
                                        sf.choices.insert(kebab, v.clone());
                                    }
                                }
                                _ => {}
                            }
                        } else if let MsgFieldKind::Message(ref nm) = fi.kind {
                            m_cur = nm.as_str();
                        } else {
                            break;
                        }
                    }
                }
            }
        }
        // R19-S2-13: Record intermediate repeated `MessageField` prefixes (e.g. `requests`,
        // `requests.features`) for both `params` and `static_fields` so `insert_dotted_json`
        // wraps them in JSON arrays `[{}]` instead of plain objects `{}`.
        let mut repeated_msg_set: BTreeSet<String> = BTreeSet::new();
        if let Some(ref ver) = default_ver
            && let Some(api) = reg.apis.get(&format!("{resolved_api_name}/{ver}"))
            && let Some(method) = api.methods.get(&method_id)
            && let Some(req_type) = method.request_type_name.as_deref()
            && let Some(api_msgs) = msg_types.get(&(resolved_api_name.to_string(), ver.clone()))
        {
            let mut all_dotted: Vec<String> = spec
                .params
                .iter()
                .filter(|p| !p.api_field.is_empty() && !p.api_field.starts_with("__"))
                .map(|p| p.api_field.clone())
                .collect();
            for sf_key in spec.static_fields.keys() {
                all_dotted.push(sf_key.clone());
            }
            for dotted in all_dotted {
                let segs: Vec<&str> = dotted.split('.').collect();
                if segs.len() < 2 {
                    continue;
                }
                let mut cur_msg = req_type;
                let mut prefix = String::new();
                for &seg in &segs[..segs.len() - 1] {
                    if !prefix.is_empty() {
                        prefix.push('.');
                    }
                    prefix.push_str(seg);
                    let Some(fields) = api_msgs.get(cur_msg) else {
                        break;
                    };
                    let Some(fi) = fields.get(seg) else {
                        break;
                    };
                    if let MsgFieldKind::Message(ref next_msg) = fi.kind {
                        if fi.repeated {
                            repeated_msg_set.insert(prefix.clone());
                        }
                        cur_msg = next_msg.as_str();
                    } else {
                        break;
                    }
                }
            }
        }
        if !repeated_msg_set.is_empty() {
            spec.repeated_message_paths = repeated_msg_set.into_iter().collect();
        }
        for param in &mut spec.params {
            let param_ver = param
                .release_tracks
                .iter()
                .find_map(|t| spec.track_api_versions.get(t).cloned())
                .or_else(|| default_ver.clone());
            let Some(ver) = param_ver else {
                continue;
            };
            let api_key = format!("{resolved_api_name}/{ver}");
            let Some(api) = reg.apis.get(&api_key) else {
                continue;
            };
            let Some(method) = api.methods.get(&method_id) else {
                continue;
            };
            let mut resolved_non_bool_proto_field = false;
            if !param.api_field.is_empty()
                && !param.api_field.starts_with("__")
                && let Some(req_type) = method.request_type_name.as_deref()
                && let Some(api_msgs) = msg_types.get(&(resolved_api_name.to_string(), ver))
            {
                let mut cur_msg = req_type;
                let segs: Vec<&str> = param.api_field.split('.').collect();
                let mut resolved_type: Option<&'static str> = None;
                let mut resolved_repeated = false;
                for (idx, &seg) in segs.iter().enumerate() {
                    let Some(fields) = api_msgs.get(cur_msg) else {
                        break;
                    };
                    let Some(fi) = fields.get(seg) else {
                        break;
                    };
                    if idx + 1 == segs.len() {
                        resolved_repeated = fi.repeated;
                        if let MsgFieldKind::Enum(ref variants) = fi.kind {
                            for ev in param.choices.values_mut() {
                                let norm_ev = ev.replace('-', "_");
                                if let Some(matched) =
                                    variants.iter().find(|v| v.eq_ignore_ascii_case(&norm_ev))
                                {
                                    *ev = matched.clone();
                                }
                            }
                        }
                        resolved_type = match fi.kind {
                            MsgFieldKind::Bool => Some("bool"),
                            MsgFieldKind::Int32 => {
                                resolved_non_bool_proto_field = true;
                                Some("int")
                            }
                            MsgFieldKind::Int64 => {
                                resolved_non_bool_proto_field = true;
                                Some("int64")
                            }
                            MsgFieldKind::Float => {
                                resolved_non_bool_proto_field = true;
                                Some("float")
                            }
                            MsgFieldKind::Other
                            | MsgFieldKind::Message(_)
                            | MsgFieldKind::Enum(_) => {
                                resolved_non_bool_proto_field = true;
                                None
                            }
                        };
                    } else if let MsgFieldKind::Message(ref next_msg) = fi.kind {
                        cur_msg = next_msg.as_str();
                    } else {
                        break;
                    }
                }
                if param.choices.is_empty()
                    && let Some(ty) = resolved_type
                    && (param.param_type == "str"
                        || (ty == "int64" && matches!(param.param_type.as_str(), "int" | "long"))
                        || (ty == "int" && param.param_type == "long"))
                {
                    param.param_type = ty.to_string();
                }
                if resolved_repeated
                    && !param.repeated
                    && param.param_type != "dict"
                    && param.param_type != "arg_object_map"
                    && !explicit_no_repeat.contains(&(cmd_path.clone(), param.arg_name.clone()))
                {
                    param.repeated = true;
                }
            }
            if param.default_value.as_deref() == Some("__explicit_null__") {
                param.default_value = None;
            } else if param.param_type == "bool"
                && param.default_value.is_none()
                && param.processor.is_none()
                && !resolved_non_bool_proto_field
                && entry.kind == CommandKind::DeclarativeYaml
                && !param.api_field.is_empty()
                && !param.api_field.starts_with("__")
                && (method.query_params.iter().any(|q| q == &param.api_field)
                    || matches!(method.http_method.as_str(), "POST" | "PUT" | "PATCH"))
            {
                // Upstream `arg_utils.GenerateFlagType` gives `store_true` / `bool` YAML params
                // without explicit `default: null` (and without custom processor / non-Bool proto field)
                // an argparse default of `False`.
                param.default_value = Some("False".to_string());
            }
        }
    }
    // Strip any leftover sentinel on commands whose API method was not resolved
    for entry in reg.commands.values_mut() {
        if let Some(ref mut spec) = entry.declarative {
            for param in &mut spec.params {
                if param.default_value.as_deref() == Some("__explicit_null__") {
                    param.default_value = None;
                }
            }
        }
    }
}

/// R27-S2-6: Collect flag names (kebab-case and compact lowercase) that correspond to resource
/// concept attributes or API path placeholders, so backfilled completion-tree flags never get
/// assigned body `api_field` values or pollute `updateMask`.
fn collect_resource_and_path_flags(
    decl: &DeclarativeCommandSpec,
    apis: &BTreeMap<String, ApiSpec>,
    resource_specs: &BTreeMap<String, ResourceSpec>,
) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for fixed in ["location", "zone", "region", "async", "project"] {
        out.insert(fixed.to_string());
    }
    let mut add_attr_variants = |raw: &str| {
        let base = raw.strip_suffix("Id").unwrap_or(raw);
        let singular = if let Some(stem) = base.strip_suffix("ies") {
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
        for cand in [base.to_string(), singular] {
            if cand.is_empty() {
                continue;
            }
            let mut kebab = String::new();
            for (idx, ch) in cand.chars().enumerate() {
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
            let compact = kebab.replace('-', "");
            out.insert(kebab);
            if !compact.is_empty() {
                out.insert(compact);
            }
        }
    };
    let mut add_rs = |rs: &ResourceSpec| {
        for attr in &rs.attributes {
            add_attr_variants(&attr.attribute_name);
            add_attr_variants(&attr.parameter_name);
        }
    };
    if let Some(ref rs) = decl.resource_inline {
        add_rs(rs);
    }
    if let Some(ref rref) = decl.resource_ref
        && let Some(rs) = resource_specs.get(rref)
    {
        add_rs(rs);
    }
    for rs in decl.track_resource_inlines.values() {
        add_rs(rs);
    }
    for rref in decl.track_resource_refs.values() {
        if let Some(rs) = resource_specs.get(rref) {
            add_rs(rs);
        }
    }
    let mut colls: Vec<&str> = vec![decl.collection.as_str()];
    for c in decl.track_collections.values() {
        colls.push(c.as_str());
    }
    for coll in colls {
        let Some((raw_api, _)) = coll.split_once('.') else {
            continue;
        };
        let api_name = match raw_api {
            "sql" => "sqladmin",
            "transfer" => "storagetransfer",
            other => other,
        };
        let method_id = format!("{coll}.{}", decl.method);
        let ver = decl.api_version.clone().or_else(|| {
            apis.keys()
                .filter_map(|k| k.strip_prefix(&format!("{api_name}/")))
                .find(|v| {
                    apis.get(&format!("{api_name}/{v}"))
                        .is_some_and(|a| a.methods.contains_key(&method_id))
                })
                .map(|s| s.to_string())
        });
        if let Some(v) = ver
            && let Some(api) = apis.get(&format!("{api_name}/{v}"))
            && let Some(m) = api.methods.get(&method_id)
        {
            for path_tpl in m.flat_path.iter().chain(std::iter::once(&m.relative_path)) {
                let mut rest_tpl = path_tpl.as_str();
                while let Some(open) = rest_tpl.find('{') {
                    let after = &rest_tpl[open + 1..];
                    if let Some(close) = after.find('}') {
                        let ph = after[..close].trim_start_matches('+');
                        add_attr_variants(ph);
                        rest_tpl = &after[close + 1..];
                    } else {
                        break;
                    }
                }
            }
        }
    }
    out
}

/// R27-S2-10: Map completion-tree choice values using the protobuf message schema when known so
/// lowercase enum values (e.g. DNS `visibility: private`) and plain string fields keep exact wire casing.
fn resolve_choice_enum_value(
    decl: &DeclarativeCommandSpec,
    api_field: &str,
    choice: &str,
    apis: &BTreeMap<String, ApiSpec>,
    msg_types: &ApiMessageTypes,
) -> String {
    if !api_field.is_empty()
        && let Some((raw_api, _)) = decl.collection.split_once('.')
    {
        let api_name = match raw_api {
            "sql" => "sqladmin",
            "transfer" => "storagetransfer",
            other => other,
        };
        let method_id = format!("{}.{}", decl.collection, decl.method);
        let ver = decl.api_version.clone().or_else(|| {
            apis.keys()
                .filter_map(|k| k.strip_prefix(&format!("{api_name}/")))
                .find(|v| {
                    apis.get(&format!("{api_name}/{v}"))
                        .is_some_and(|a| a.methods.contains_key(&method_id))
                })
                .map(|s| s.to_string())
        });
        if let Some(v) = ver
            && let Some(api) = apis.get(&format!("{api_name}/{v}"))
            && let Some(method) = api.methods.get(&method_id)
            && let Some(req_type) = method.request_type_name.as_deref()
            && let Some(api_msgs) = msg_types.get(&(api_name.to_string(), v))
        {
            let target_msg = method
                .request_field
                .as_deref()
                .and_then(|rf| api_msgs.get(req_type).and_then(|m| m.get(rf)))
                .and_then(|fi| match &fi.kind {
                    MsgFieldKind::Message(m) => Some(m.as_str()),
                    _ => None,
                })
                .unwrap_or(req_type);
            let resolve_dotted = |root_msg: &str, path: &str| -> Option<&MsgFieldInfo> {
                let mut cur_msg = root_msg;
                let parts: Vec<&str> = path.split('.').collect();
                for (idx, part) in parts.iter().enumerate() {
                    let fi = api_msgs.get(cur_msg)?.get(*part)?;
                    if idx + 1 == parts.len() {
                        return Some(fi);
                    }
                    match &fi.kind {
                        MsgFieldKind::Message(next_m) => cur_msg = next_m.as_str(),
                        _ => return None,
                    }
                }
                None
            };
            let field_info = resolve_dotted(target_msg, api_field)
                .or_else(|| resolve_dotted(req_type, api_field));
            if let Some(fi) = field_info {
                match &fi.kind {
                    MsgFieldKind::Enum(variants) => {
                        let norm = choice.to_ascii_uppercase().replace('-', "_");
                        if let Some(exact) =
                            variants.iter().find(|var| var.to_ascii_uppercase() == norm)
                        {
                            return exact.clone();
                        }
                        return norm;
                    }
                    MsgFieldKind::Other => return choice.to_string(),
                    _ => {}
                }
            }
            // If `api_field` did not directly match (e.g. Python flag `--quota-unit` -> `quotaTimeUnit`),
            // only uppercase if an enum field in `target_msg` actually defines that uppercase variant;
            // otherwise preserve the choice's original casing (string fields like `"hour"` / `"on"`).
            let norm = choice.to_ascii_uppercase().replace('-', "_");
            if let Some(fields) = api_msgs.get(target_msg) {
                for fi in fields.values() {
                    if let MsgFieldKind::Enum(variants) = &fi.kind
                        && let Some(exact) =
                            variants.iter().find(|var| var.to_ascii_uppercase() == norm)
                    {
                        return exact.clone();
                    }
                }
            }
            return choice.to_string();
        }
    }
    choice.to_string()
}

/// R25-S2-17 + R27-S2-8: Run AFTER `parse_static_completion_cli_tree` has populated all
/// `SynthesizedPython` flags (including helper-defined `--region`/`--location`/`--zone`) so
/// `locationsId = "global"` is ONLY attached when the command genuinely exposes no location flag.
fn infer_synthesized_global_location_defaults(reg: &mut SdkRegistry) {
    let apis = reg.apis.clone();
    for entry in reg.commands.values_mut() {
        if entry.kind != CommandKind::SynthesizedPython {
            continue;
        }
        let Some(ref mut spec) = entry.declarative else {
            continue;
        };
        if spec.resource_inline.is_some() || spec.resource_ref.is_some() {
            continue;
        }
        let Some((raw_api, _)) = spec.collection.split_once('.') else {
            continue;
        };
        let api_name = match raw_api {
            "sql" => "sqladmin",
            "transfer" => "storagetransfer",
            other => other,
        };
        let method_id = format!("{}.{}", spec.collection, spec.method);
        let default_ver = spec
            .api_version
            .clone()
            .or_else(|| reg.default_api_versions.get(api_name).cloned())
            .or_else(|| {
                apis.keys()
                    .filter_map(|k| k.strip_prefix(&format!("{api_name}/")))
                    .find(|v| {
                        apis.get(&format!("{api_name}/{v}"))
                            .is_some_and(|a| a.methods.contains_key(&method_id))
                    })
                    .map(|s| s.to_string())
            });
        let Some(ver) = default_ver else {
            continue;
        };
        let Some(api) = apis.get(&format!("{api_name}/{ver}")) else {
            continue;
        };
        let Some(method) = api.methods.get(&method_id) else {
            continue;
        };
        let path_tpl = method.flat_path.as_deref().unwrap_or(&method.relative_path);
        let has_loc_param = spec.params.iter().any(|p| {
            matches!(
                p.arg_name.as_str(),
                "location" | "locations" | "region" | "regions" | "zone" | "zones"
            )
        });
        if path_tpl.contains("{locationsId}") && !has_loc_param {
            let mut attrs = vec![ResourceAttribute {
                parameter_name: "locationsId".to_string(),
                attribute_name: "location".to_string(),
                property: None,
                help: None,
                default_value: Some("global".to_string()),
                fallthrough_properties: Vec::new(),
            }];
            if let Some(last_ph) = path_tpl
                .rsplit('{')
                .next()
                .and_then(|s| s.split('}').next())
                .map(|s| s.trim_start_matches('+'))
                && !last_ph.is_empty()
                && last_ph != "locationsId"
                && last_ph != "projectsId"
            {
                let attr_name = last_ph
                    .strip_suffix("Id")
                    .unwrap_or(last_ph)
                    .trim_end_matches('s')
                    .to_ascii_lowercase();
                attrs.push(ResourceAttribute {
                    parameter_name: last_ph.to_string(),
                    attribute_name: attr_name,
                    property: None,
                    help: None,
                    default_value: None,
                    fallthrough_properties: Vec::new(),
                });
            }
            spec.resource_inline = Some(ResourceSpec {
                name: "operation".to_string(),
                collection: spec.collection.clone(),
                attributes: attrs,
                request_id_field: None,
                leaf_attribute: None,
            });
        }
    }
}

/// R27-S2-11: `STATIC_COMPLETION_CLI_TREE` deduplicates root `--version` out of leaf command flag
/// tables. Inspect each leaf command's exact upstream help SYNOPSIS so commands declaring their
/// own `--version` flag (e.g. `app instances list`, `app deploy`, `app browse`, `app logs read`)
/// retain `--version` in `decl.params`.
fn harvest_version_flag_from_cmd_help(cmd_key: &str, help_text: &str, reg: &mut SdkRegistry) {
    let syn_start = help_text.find("SYNOPSIS\n").unwrap_or(0);
    let syn_rest = &help_text[syn_start..];
    let syn_end = syn_rest
        .find("\n\nDESCRIPTION\n")
        .or_else(|| syn_rest.find("\n\nPOSITIONAL ARGUMENTS\n"))
        .or_else(|| syn_rest.find("\n\nFLAGS\n"))
        .or_else(|| syn_rest.find("\n\nREQUIRED FLAGS\n"))
        .unwrap_or(syn_rest.len().min(2048));
    let synopsis = &syn_rest[..syn_end];
    let has_version_value = synopsis.contains("--version=");
    let has_version_bool = !has_version_value
        && (synopsis.contains("[--version]")
            || synopsis.contains("--version |")
            || synopsis.contains("--version,")
            || synopsis.contains("--version\n"));
    if !has_version_value && !has_version_bool {
        return;
    }
    let Some(entry) = reg.commands.get_mut(cmd_key) else {
        return;
    };
    let Some(ref mut decl) = entry.declarative else {
        return;
    };
    if decl.params.iter().any(|p| p.arg_name == "version") {
        return;
    }
    decl.params.push(DeclarativeParam {
        arg_name: "version".to_string(),
        api_field: "version".to_string(),
        required: false,
        repeated: false,
        append: false,
        param_type: if has_version_bool { "bool" } else { "str" }.to_string(),
        default_value: None,
        help_text: String::new(),
        choices: BTreeMap::new(),
        is_positional: false,
        hidden: false,
        secondary_collection: None,
        secondary_resource_method_param: None,
        processor: None,
        release_tracks: Vec::new(),
        ..Default::default()
    });
}

/// R27-S2-7: Parse Python `AddFormat(...)` arguments including multi-line adjacent string
/// literals, triple-quoted strings, embedded opposite quotes, >300-char format strings, and
/// module-level string constants.
fn extract_python_add_format(py_src: &str) -> Option<String> {
    fn parse_py_string_concat(src: &str) -> Option<String> {
        let bytes = src.as_bytes();
        let mut i = 0usize;
        let mut out = String::new();
        let mut found_any = false;
        while i < bytes.len() {
            while i < bytes.len()
                && matches!(
                    bytes[i],
                    b' ' | b'\t' | b'\r' | b'\n' | b'\\' | b'(' | b')' | b'+'
                )
            {
                i += 1;
            }
            if i >= bytes.len() {
                break;
            }
            if bytes[i] == b'#' {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            // Optional string prefix: r, u, b, f, etc.
            let mut raw_str = false;
            let prefix_start = i;
            while i < bytes.len() && matches!(bytes[i], b'r' | b'R' | b'u' | b'U') {
                if matches!(bytes[i], b'r' | b'R') {
                    raw_str = true;
                }
                i += 1;
            }
            if i >= bytes.len() || !matches!(bytes[i], b'\'' | b'"') {
                if found_any {
                    break;
                }
                let _ = prefix_start;
                return None;
            }
            let quote = bytes[i];
            let triple = i + 2 < bytes.len() && bytes[i + 1] == quote && bytes[i + 2] == quote;
            i += if triple { 3 } else { 1 };
            found_any = true;
            while i < bytes.len() {
                if triple {
                    if i + 2 < bytes.len()
                        && bytes[i] == quote
                        && bytes[i + 1] == quote
                        && bytes[i + 2] == quote
                    {
                        i += 3;
                        break;
                    }
                } else if bytes[i] == quote {
                    i += 1;
                    break;
                }
                if !raw_str && bytes[i] == b'\\' && i + 1 < bytes.len() {
                    i += 1;
                    match bytes[i] {
                        b'n' => out.push('\n'),
                        b't' => out.push('\t'),
                        b'r' => out.push('\r'),
                        b'\\' => out.push('\\'),
                        b'\'' => out.push('\''),
                        b'"' => out.push('"'),
                        b'\n' => {}
                        other => {
                            out.push('\\');
                            out.push(other as char);
                        }
                    }
                    i += 1;
                } else {
                    let ch = src[i..].chars().next()?;
                    out.push(ch);
                    i += ch.len_utf8();
                }
            }
        }
        let trimmed = out.trim().to_string();
        if found_any && trimmed.len() >= 3 {
            Some(trimmed)
        } else {
            None
        }
    }

    let call_idx = py_src.find("AddFormat(")?;
    let arg_start = call_idx + "AddFormat(".len();
    let rest = &py_src[arg_start..];
    // Find matching closing `)` outside quotes/comments
    let bytes = rest.as_bytes();
    let mut i = 0usize;
    let mut depth = 1i32;
    let mut quote: Option<(u8, bool)> = None;
    let mut arg_end = rest.len();
    while i < bytes.len() {
        if let Some((q, triple)) = quote {
            if bytes[i] == b'\\' && !triple {
                i += 2;
                continue;
            }
            if triple {
                if i + 2 < bytes.len() && bytes[i] == q && bytes[i + 1] == q && bytes[i + 2] == q {
                    quote = None;
                    i += 3;
                    continue;
                }
            } else if bytes[i] == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match bytes[i] {
            b'#' => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'\'' | b'"' => {
                let q = bytes[i];
                let triple = i + 2 < bytes.len() && bytes[i + 1] == q && bytes[i + 2] == q;
                quote = Some((q, triple));
                i += if triple { 3 } else { 1 };
                continue;
            }
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    arg_end = i;
                    break;
                }
            }
            _ => {}
        }
        i += 1;
    }
    let arg_expr = rest[..arg_end].trim();
    if let Some(s) = parse_py_string_concat(arg_expr) {
        return Some(s);
    }
    // Check module-level constant identifier (e.g. `AddFormat(LIST_FORMAT)` or `AddFormat(_FORMAT)`)
    let ident = arg_expr.split('.').next_back().unwrap_or(arg_expr).trim();
    if !ident.is_empty()
        && ident.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && let Ok(re) = Regex::new(&format!(r"(?m)^{}\s*=\s*", regex::escape(ident)))
        && let Some(m) = re.find(py_src)
    {
        let rhs = &py_src[m.end()..];
        let rhs_slice = &rhs[..rhs.len().min(4096)];
        return parse_py_string_concat(rhs_slice);
    }
    None
}
