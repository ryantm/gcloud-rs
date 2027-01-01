use crate::{
    CommandOutput, api_get, api_list_paginated, api_list_paginated_eager,
    api_list_paginated_eager_with_headers, api_mutate, format_list_output, format_list_with_opts,
    make_display_options,
};
use base64::Engine;
use gcloud_core::{GcloudError, Result, RuntimeContext};
use gcloud_declarative::ParsedCmdArgs;
use gcloud_format::{format_list, format_single};
use serde_json::json;

const RUN_V1: &str = "https://run.googleapis.com/";
const CONTAINER_V1: &str = "https://container.googleapis.com/";
const PUBSUB_V1: &str = "https://pubsub.googleapis.com/";
const SECRETS_V1: &str = "https://secretmanager.googleapis.com/";
const LOGGING_V2: &str = "https://logging.googleapis.com/";
const DNS_V1: &str = "https://dns.googleapis.com/";
const KMS_V1: &str = "https://cloudkms.googleapis.com/";
const SQL_V1: &str = "https://sqladmin.googleapis.com/";
const AR_V1: &str = "https://artifactregistry.googleapis.com/";
const BUILD_V1: &str = "https://cloudbuild.googleapis.com/";
const FUNC_V2: &str = "https://cloudfunctions.googleapis.com/";

pub fn dispatch_run(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    match sub {
        ["services", "list"] => {
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let region = args.flag("region").map(|s| s.to_string());
            let (base, path, is_global) = match region.as_deref() {
                Some(r) if !r.is_empty() && r != "-" => {
                    crate::validate_region_label(&ctx.command_dot_path, "--region", r)?;
                    (
                        format!("https://{r}-run.googleapis.com/"),
                        format!("apis/serving.knative.dev/v1/namespaces/{project}/services"),
                        false,
                    )
                }
                _ => (
                    RUN_V1.to_string(),
                    format!("v1/projects/{project}/locations/-/services"),
                    true,
                ),
            };
            let mut items = api_list_paginated_eager(
                ctx,
                "run",
                &base,
                &path,
                &[("alt", "json")],
                "items",
                "continue",
            )?;
            if crate::uses_default_table_format(ctx) {
                for item in &mut items {
                    let conds = item
                        .pointer("/status/conditions")
                        .and_then(|v| v.as_array());
                    let ready = conds.and_then(|arr| {
                        arr.iter()
                            .find(|c| c.get("type").and_then(|t| t.as_str()) == Some("Ready"))
                            .or_else(|| arr.first())
                    });
                    let sym = match ready.and_then(|c| c.get("status").and_then(|s| s.as_str())) {
                        Some("True") => "✔",
                        Some("False") => {
                            let has_ready_rev = item
                                .pointer("/status/latestReadyRevisionName")
                                .and_then(|v| v.as_str())
                                .is_some_and(|s| !s.is_empty());
                            if has_ready_rev { "!" } else { "X" }
                        }
                        _ => "…",
                    };
                    let last_at = ready
                        .and_then(|c| c.get("lastTransitionTime").and_then(|s| s.as_str()))
                        .unwrap_or("")
                        .to_string();
                    if let Some(obj) = item.as_object_mut() {
                        obj.insert("__ready_sym".into(), json!(sym));
                        obj.insert("__last_deployed_at".into(), json!(last_at));
                    }
                }
            }
            if ctx.flags.uri {
                let resolved_base = ctx.resolve_api_base_url("run", &base);
                for item in &mut items {
                    let has_uri = item.get("uri").is_some();
                    let sl_opt = item
                        .pointer("/metadata/selfLink")
                        .and_then(|v| v.as_str())
                        .map(str::to_string);
                    let loc = item
                        .pointer("/metadata/labels/cloud.googleapis.com~1location")
                        .and_then(|v| v.as_str())
                        .map(str::to_string);
                    if !has_uri
                        && let Some(sl) = sl_opt
                        && let Some(obj) = item.as_object_mut()
                    {
                        let sl_slash = if sl.starts_with('/') {
                            sl
                        } else {
                            format!("/{sl}")
                        };
                        let synth_uri = if let Some((scheme, after_scheme)) =
                            resolved_base.split_once("://")
                        {
                            let authority = after_scheme.split('/').next().unwrap_or(after_scheme);
                            let reg_authority = if let Some(ref r) = loc
                                && !authority.starts_with(&format!("{r}-"))
                            {
                                format!("{r}-{authority}")
                            } else {
                                authority.to_string()
                            };
                            format!("{scheme}://{reg_authority}{sl_slash}")
                        } else {
                            format!("{}{sl_slash}", resolved_base.trim_end_matches('/'))
                        };
                        obj.insert("uri".into(), json!(synth_uri));
                    }
                }
            }
            let default_fmt = if is_global {
                "table(__ready_sym:label='', metadata.name:label=SERVICE, metadata.labels.'cloud.googleapis.com/location':label=REGION, status.url:label=URL, metadata.annotations.'serving.knative.dev/lastModifier':label='LAST DEPLOYED BY', __last_deployed_at:label='LAST DEPLOYED AT')"
            } else {
                "table(__ready_sym:label='', metadata.name:label=SERVICE, status.url:label=URL, metadata.annotations.'serving.knative.dev/lastModifier':label='LAST DEPLOYED BY', __last_deployed_at:label='LAST DEPLOYED AT')"
            };
            let opts = make_display_options(ctx, default_fmt);
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        ["services", "describe"] => {
            let name_raw = req_pos(ctx, args, "SERVICE")?;
            let (project, region, name) = crate::parse_regional_resource(
                ctx,
                args,
                name_raw,
                "services",
                "locations",
                "--region",
                Some(("run", "region")),
            )?;
            crate::validate_region_label(&ctx.command_dot_path, "--region", &region)?;
            let base = format!("https://{region}-run.googleapis.com/");
            let val = api_get(
                ctx,
                "run",
                &base,
                &format!("apis/serving.knative.dev/v1/namespaces/{project}/services/{name}"),
                &[("alt", "json")],
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(CommandOutput::ok(format_single(&val, &opts))))
        }
        ["jobs", "list"] => {
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let region = args.flag("region").map(|s| s.to_string());
            let (base, path) = match region.as_deref() {
                Some(r) if !r.is_empty() && r != "-" => {
                    crate::validate_region_label(&ctx.command_dot_path, "--region", r)?;
                    (
                        format!("https://{r}-run.googleapis.com/"),
                        format!("apis/run.googleapis.com/v1/namespaces/{project}/jobs"),
                    )
                }
                _ => (
                    RUN_V1.to_string(),
                    format!("apis/run.googleapis.com/v1/namespaces/{project}/jobs"),
                ),
            };
            let mut items = api_list_paginated_eager(
                ctx,
                "run",
                &base,
                &path,
                &[("alt", "json")],
                "items",
                "continue",
            )?;
            if crate::uses_default_table_format(ctx) {
                let fmt_run_ts = |raw: &str| -> String {
                    chrono::DateTime::parse_from_rfc3339(raw)
                        .map(|dt| {
                            dt.with_timezone(&chrono::Utc)
                                .format("%Y-%m-%d %H:%M:%S UTC")
                                .to_string()
                        })
                        .unwrap_or_else(|_| raw.to_string())
                };
                for item in &mut items {
                    let conds = item
                        .pointer("/status/conditions")
                        .and_then(|v| v.as_array());
                    let ready = conds.and_then(|arr| {
                        arr.iter()
                            .find(|c| c.get("type").and_then(|t| t.as_str()) == Some("Ready"))
                            .or_else(|| arr.first())
                    });
                    let sym = match ready.and_then(|c| c.get("status").and_then(|s| s.as_str())) {
                        Some("True") => "✔",
                        Some("False") => "X",
                        _ => "…",
                    };
                    let last_run = item
                        .pointer("/status/latestCreatedExecution/creationTimestamp")
                        .and_then(|v| v.as_str())
                        .map(fmt_run_ts)
                        .unwrap_or_default();
                    let created_at = item
                        .pointer("/metadata/creationTimestamp")
                        .and_then(|v| v.as_str())
                        .map(fmt_run_ts)
                        .unwrap_or_default();
                    if let Some(obj) = item.as_object_mut() {
                        obj.insert("__ready_sym".into(), json!(sym));
                        obj.insert("__last_run_at".into(), json!(last_run));
                        obj.insert("__created_at".into(), json!(created_at));
                    }
                }
            }
            let opts = make_display_options(
                ctx,
                "table(__ready_sym:label='', metadata.name:label=JOB, metadata.labels.'cloud.googleapis.com/location':label=REGION, __last_run_at:label='LAST RUN AT', __created_at:label=CREATED, metadata.annotations.'run.googleapis.com/creator':label='CREATED BY')",
            );
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        _ => Ok(None),
    }
}

pub fn dispatch_container(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    let api_ver = crate::api_version_for_track(ctx, "v1", "v1beta1", "v1alpha1");
    match sub {
        ["clusters", "list"] => {
            crate::reject_mutex_flags(
                ctx,
                &[
                    ("--zone", args.flag("zone").is_some()),
                    ("--region", args.flag("region").is_some()),
                    ("--location", args.flag("location").is_some()),
                ],
            )?;
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let loc = args
                .flag("zone")
                .or_else(|| args.flag("region"))
                .or_else(|| args.flag("location"))
                .unwrap_or("-");
            if loc != "-" {
                crate::validate_resource_id(loc, "location")?;
            }
            let val = api_get(
                ctx,
                "container",
                CONTAINER_V1,
                &format!("{api_ver}/projects/{project}/locations/{loc}/clusters"),
                &[("alt", "json")],
            )?;
            let mut items = val
                .get("clusters")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            if crate::uses_default_table_format(ctx) {
                for item in &mut items {
                    let machine_type = item
                        .pointer("/nodePools/0/config/machineType")
                        .or_else(|| item.pointer("/nodeConfig/machineType"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let num_nodes = item
                        .get("currentNodeCount")
                        .or_else(|| item.get("initialNodeCount"))
                        .and_then(|v| v.as_i64())
                        .unwrap_or(0);
                    let stack_type = item
                        .pointer("/ipAllocationPolicy/stackType")
                        .or_else(|| item.pointer("/networkConfig/stackType"))
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                        .unwrap_or("IPV4")
                        .to_string();
                    if let Some(obj) = item.as_object_mut() {
                        obj.insert("__machine_type".into(), json!(machine_type));
                        obj.insert("__num_nodes".into(), json!(num_nodes));
                        obj.insert("__stack_type".into(), json!(stack_type));
                    }
                }
            }
            let opts = make_display_options(
                ctx,
                "table(name:sort=2, zone:label=LOCATION:sort=1, currentMasterVersion:label=MASTER_VERSION, endpoint:label=MASTER_IP, __machine_type:label=MACHINE_TYPE, currentNodeVersion:label=NODE_VERSION, __num_nodes:label=NUM_NODES, status, __stack_type:label=STACK_TYPE)",
            );
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        ["clusters", "describe"] => {
            crate::reject_mutex_flags(
                ctx,
                &[
                    ("--zone", args.flag("zone").is_some()),
                    ("--region", args.flag("region").is_some()),
                    ("--location", args.flag("location").is_some()),
                ],
            )?;
            let name_raw = req_pos(ctx, args, "NAME")?;
            let (project, loc, name) = if name_raw.starts_with("projects/") {
                crate::parse_regional_resource(
                    ctx,
                    args,
                    name_raw,
                    "clusters",
                    "locations",
                    "--location",
                    None,
                )?
            } else {
                let loc = args
                    .flag("zone")
                    .or_else(|| args.flag("region"))
                    .or_else(|| args.flag("location"))
                    .map(|s| s.to_string())
                    .or_else(|| ctx.config.get_property("compute", "zone", &ctx.flags))
                    .or_else(|| ctx.config.get_property("compute", "region", &ctx.flags))
                    .ok_or_else(|| GcloudError::InvalidArgument {
                        command: ctx.command_dot_path.clone(),
                        flag: "--zone / --region / --location".into(),
                        message: "One of (--zone | --region | --location) must be specified (or set compute/zone or compute/region).".into(),
                    })?;
                crate::validate_resource_id(&loc, "location")?;
                crate::validate_resource_id(name_raw, "NAME")?;
                let project = ctx.require_project()?;
                gcloud_http::validate_path_segment(&project, "project")?;
                (project, loc, name_raw.to_string())
            };
            let val = api_get(
                ctx,
                "container",
                CONTAINER_V1,
                &format!("{api_ver}/projects/{project}/locations/{loc}/clusters/{name}"),
                &[("alt", "json")],
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(CommandOutput::ok(format_single(&val, &opts))))
        }
        ["clusters", "get-credentials"] => {
            crate::reject_mutex_flags(
                ctx,
                &[
                    ("--zone", args.flag("zone").is_some()),
                    ("--region", args.flag("region").is_some()),
                    ("--location", args.flag("location").is_some()),
                ],
            )?;
            let name = req_pos(ctx, args, "NAME")?;
            let loc = args
                .flag("zone")
                .or_else(|| args.flag("region"))
                .or_else(|| args.flag("location"))
                .map(|s| s.to_string())
                .or_else(|| ctx.config.get_property("compute", "zone", &ctx.flags))
                .or_else(|| ctx.config.get_property("compute", "region", &ctx.flags))
                .ok_or_else(|| GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: "--zone / --region / --location".into(),
                    message: "One of (--zone | --region | --location) must be specified (or set compute/zone or compute/region).".into(),
                })?;
            crate::validate_resource_id(&loc, "location")?;
            crate::validate_resource_id(name, "NAME")?;
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let val = api_get(
                ctx,
                "container",
                CONTAINER_V1,
                &format!("{api_ver}/projects/{project}/locations/{loc}/clusters/{name}"),
                &[("alt", "json")],
            )?;
            let use_dns_endpoint = args.bool_flag("dns-endpoint");
            let endpoint = if use_dns_endpoint {
                val.pointer("/controlPlaneEndpointsConfig/dnsEndpointConfig/endpoint")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| GcloudError::CommandError {
                        command: ctx.command_dot_path.clone(),
                        message: format!(
                            "Cluster [{name}] does not have a DNS endpoint for --dns-endpoint."
                        ),
                    })?
            } else if args.bool_flag("internal-ip") {
                val.get("privateClusterConfig")
                    .and_then(|p| p.get("privateEndpoint"))
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| GcloudError::CommandError {
                        command: ctx.command_dot_path.clone(),
                        message: format!(
                            "Cluster [{name}] does not have a private endpoint for --internal-ip."
                        ),
                    })?
            } else {
                val.get("endpoint")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| GcloudError::CommandError {
                        command: ctx.command_dot_path.clone(),
                        message: format!("Cluster [{name}] response missing endpoint."),
                    })?
            };
            let ca = val
                .get("masterAuth")
                .and_then(|m| m.get("clusterCaCertificate"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let ctx_name = args
                .flag("kubecontext-override")
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .unwrap_or_else(|| format!("gke_{project}_{loc}_{name}"));
            let kubeconfig_path = std::env::var("KUBECONFIG")
                .ok()
                .and_then(|s| {
                    s.split(':')
                        .find(|p| !p.trim().is_empty())
                        .map(|p| std::path::PathBuf::from(p.trim()))
                })
                .or_else(|| {
                    std::env::var("HOME")
                        .ok()
                        .map(|h| std::path::PathBuf::from(h).join(".kube").join("config"))
                })
                .unwrap_or_else(|| std::path::PathBuf::from(".kube/config"));
            if let Some(p) = kubeconfig_path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
            {
                std::fs::create_dir_all(p)?;
            }
            // Non-destructively merge into existing kubeconfig YAML if present (W17);
            // refuse to overwrite a corrupt or non-mapping existing kubeconfig file.
            let mut kube_doc: serde_json::Value = if kubeconfig_path.exists() {
                let raw_kc = std::fs::read_to_string(&kubeconfig_path)?;
                if raw_kc.trim().is_empty() {
                    json!({
                        "apiVersion": "v1",
                        "kind": "Config",
                        "preferences": {},
                        "clusters": [],
                        "contexts": [],
                        "users": [],
                    })
                } else {
                    let parsed = serde_yaml_ng::from_str::<serde_json::Value>(&raw_kc).map_err(
                        |e| GcloudError::CommandError {
                            command: ctx.command_dot_path.clone(),
                            message: format!(
                                "Failed to parse existing kubeconfig [{}]: {e}. Refusing to overwrite.",
                                kubeconfig_path.display()
                            ),
                        },
                    )?;
                    if !parsed.is_object() {
                        return Err(GcloudError::CommandError {
                            command: ctx.command_dot_path.clone(),
                            message: format!(
                                "Existing kubeconfig [{}] is not a valid YAML mapping. Refusing to overwrite.",
                                kubeconfig_path.display()
                            ),
                        });
                    }
                    parsed
                }
            } else {
                json!({
                    "apiVersion": "v1",
                    "kind": "Config",
                    "preferences": {},
                    "clusters": [],
                    "contexts": [],
                    "users": [],
                })
            };
            let new_cluster = if use_dns_endpoint {
                json!({
                    "name": ctx_name,
                    "cluster": {
                        "server": format!("https://{endpoint}"),
                    }
                })
            } else {
                json!({
                    "name": ctx_name,
                    "cluster": {
                        "certificate-authority-data": ca,
                        "server": format!("https://{endpoint}"),
                    }
                })
            };
            let new_context = json!({
                "name": ctx_name,
                "context": {
                    "cluster": ctx_name,
                    "user": ctx_name,
                }
            });
            let use_adc = ctx.config.get_validated_bool(
                "container",
                "use_application_default_credentials",
                &ctx.flags,
                false,
            )?;
            let mut exec_args: Vec<String> = Vec::new();
            if use_adc {
                exec_args.push("--use_application_default_credentials".to_string());
            }
            if let Some(imp_sa) = ctx
                .config
                .get_explicit_property("auth", "impersonate_service_account", &ctx.flags)
                .filter(|s| !s.is_empty())
            {
                exec_args.push(format!("--impersonate_service_account={imp_sa}"));
            }
            let mut exec_obj = serde_json::Map::new();
            exec_obj.insert(
                "apiVersion".into(),
                json!("client.authentication.k8s.io/v1beta1"),
            );
            if !exec_args.is_empty() {
                exec_obj.insert("args".into(), json!(exec_args));
            }
            exec_obj.insert("command".into(), json!("gke-gcloud-auth-plugin"));
            exec_obj.insert(
                "installHint".into(),
                json!("Install gke-gcloud-auth-plugin for use with kubectl"),
            );
            exec_obj.insert("interactiveMode".into(), json!("IfAvailable"));
            exec_obj.insert("provideClusterInfo".into(), json!(true));
            let new_user = json!({
                "name": ctx_name,
                "user": {
                    "exec": serde_json::Value::Object(exec_obj)
                }
            });
            if let Some(root) = kube_doc.as_object_mut() {
                root.entry("apiVersion".to_string())
                    .or_insert_with(|| json!("v1"));
                root.entry("kind".to_string())
                    .or_insert_with(|| json!("Config"));
                root.insert("current-context".into(), json!(ctx_name));
                for (section, entry) in [
                    ("clusters", new_cluster),
                    ("contexts", new_context),
                    ("users", new_user),
                ] {
                    // Replace `null` or non-array sections (valid YAML for empty lists) with `[]`
                    let slot = root.entry(section.to_string()).or_insert_with(|| json!([]));
                    if !slot.is_array() {
                        *slot = json!([]);
                    }
                    if let Some(arr) = slot.as_array_mut() {
                        if let Some(existing) = arr
                            .iter_mut()
                            .find(|e| e.get("name").and_then(|n| n.as_str()) == Some(&ctx_name))
                        {
                            *existing = entry;
                        } else {
                            arr.push(entry);
                        }
                    }
                }
            }
            let kube_yaml =
                serde_yaml_ng::to_string(&kube_doc).map_err(|e| GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: format!("Failed to serialize kubeconfig YAML: {e}"),
                })?;
            let kc_file_name = kubeconfig_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("config");
            let tmp_kc = kubeconfig_path.with_file_name(format!(
                ".{kc_file_name}.tmp.{}.{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            ));
            let write_res: Result<()> = (|| {
                use std::io::Write;
                #[cfg(unix)]
                let mut f = {
                    use std::os::unix::fs::OpenOptionsExt;
                    std::fs::OpenOptions::new()
                        .create_new(true)
                        .write(true)
                        .mode(0o600)
                        .open(&tmp_kc)?
                };
                #[cfg(not(unix))]
                let mut f = std::fs::OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(&tmp_kc)?;
                f.write_all(kube_yaml.as_bytes())?;
                f.sync_all()?;
                std::fs::rename(&tmp_kc, &kubeconfig_path)?;
                Ok(())
            })();
            if write_res.is_err() {
                let _ = std::fs::remove_file(&tmp_kc);
            }
            write_res?;
            let stderr = if ctx.user_output_enabled() {
                format!(
                    "Fetching cluster endpoint and auth data.\nkubeconfig entry generated for {name}.\n"
                )
            } else {
                String::new()
            };
            Ok(Some(CommandOutput::with_stderr(String::new(), stderr)))
        }
        _ => Ok(None),
    }
}

pub fn dispatch_pubsub(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    match sub {
        ["topics", "list"] => {
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let items = api_list_paginated(
                ctx,
                "pubsub",
                PUBSUB_V1,
                &format!("v1/projects/{project}/topics"),
                &[("alt", "json")],
                "topics",
                "pageToken",
            )?;
            Ok(Some(format_list_output(ctx, items, "yaml")))
        }
        ["topics", "describe"] => {
            let topic = req_pos(ctx, args, "TOPIC")?;
            let full = if topic.starts_with("projects/") {
                full_resource(ctx, "projects/_/topics", topic)?
            } else {
                let project = ctx.require_project()?;
                full_resource(ctx, &format!("projects/{project}/topics"), topic)?
            };
            let val = api_get(
                ctx,
                "pubsub",
                PUBSUB_V1,
                &format!("v1/{full}"),
                &[("alt", "json")],
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(CommandOutput::ok(format_single(&val, &opts))))
        }
        ["topics", "create"] => {
            if args.positionals.is_empty() {
                let _ = req_pos(ctx, args, "TOPIC")?;
            }
            let parsed_labels = if let Some(raw_labels) = args.flag("labels") {
                crate::parse_dict_flag(ctx, "--labels", raw_labels)?
            } else {
                Vec::new()
            };
            let parsed_retention = if let Some(dur) = args.flag("message-retention-duration") {
                Some(parse_duration_to_proto_seconds_bounded(
                    ctx,
                    "--message-retention-duration",
                    dur,
                    600,
                    31 * 86_400,
                    "10m",
                    "31d",
                )?)
            } else {
                None
            };
            let kms_key = args.flag("topic-encryption-key");
            let schema_raw = args.flag("schema");
            let msg_encoding = args.flag("message-encoding");
            if let Some(enc) = msg_encoding
                && !matches!(enc.to_ascii_lowercase().as_str(), "json" | "binary")
            {
                return Err(GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: "--message-encoding".into(),
                    message: format!("{enc} must be one of [json, binary]"),
                });
            }
            if schema_raw.is_some() && msg_encoding.is_none() {
                return Err(GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: "(--schema : --schema-project)".into(),
                    message: "--message-encoding must be specified.".into(),
                });
            }
            if msg_encoding.is_some() && schema_raw.is_none() {
                return Err(GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: "--message-encoding".into(),
                    message: "(--schema : --schema-project) must be specified.".into(),
                });
            }
            let allowed_regions: Vec<String> = args
                .flag_values("message-storage-policy-allowed-regions")
                .iter()
                .flat_map(|v| v.split(','))
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            let enforce_in_transit = args.bool_flag("message-storage-policy-enforce-in-transit");
            let mut cached_proj: Option<String> = None;
            let mut get_proj = || -> Result<String> {
                if let Some(ref p) = cached_proj {
                    return Ok(p.clone());
                }
                let p = ctx.require_project()?;
                cached_proj = Some(p.clone());
                Ok(p)
            };
            let mut created = Vec::new();
            let mut stderr = String::new();
            for topic in &args.positionals {
                let full = if topic.starts_with("projects/") {
                    full_resource(ctx, "projects/_/topics", topic)?
                } else {
                    let project = get_proj()?;
                    full_resource(ctx, &format!("projects/{project}/topics"), topic)?
                };
                let mut body = serde_json::Map::new();
                body.insert("name".into(), json!(full));
                if !parsed_labels.is_empty() {
                    let mut lmap = serde_json::Map::new();
                    for (k, v) in &parsed_labels {
                        lmap.insert(k.clone(), json!(v));
                    }
                    body.insert("labels".into(), serde_json::Value::Object(lmap));
                }
                if let Some(ref ret) = parsed_retention {
                    body.insert("messageRetentionDuration".into(), json!(ret));
                }
                if let Some(kms) = kms_key {
                    body.insert("kmsKeyName".into(), json!(kms));
                }
                if let Some(sch) = schema_raw {
                    let full_schema = if sch.starts_with("projects/") {
                        sch.to_string()
                    } else {
                        let sp = match args.flag("schema-project") {
                            Some(p) => p.to_string(),
                            None => get_proj()?,
                        };
                        format!("projects/{sp}/schemas/{sch}")
                    };
                    let mut ss = serde_json::Map::new();
                    ss.insert("schema".into(), json!(full_schema));
                    if let Some(enc) = msg_encoding {
                        ss.insert("encoding".into(), json!(enc.to_ascii_uppercase()));
                    }
                    body.insert("schemaSettings".into(), serde_json::Value::Object(ss));
                }
                if !allowed_regions.is_empty() || enforce_in_transit {
                    let mut msp = serde_json::Map::new();
                    if !allowed_regions.is_empty() {
                        msp.insert("allowedPersistenceRegions".into(), json!(allowed_regions));
                    }
                    if enforce_in_transit {
                        msp.insert("enforceInTransit".into(), json!(true));
                    }
                    body.insert(
                        "messageStoragePolicy".into(),
                        serde_json::Value::Object(msp),
                    );
                }
                let val = api_mutate(
                    ctx,
                    "PUT",
                    "pubsub",
                    PUBSUB_V1,
                    &format!("v1/{full}"),
                    &[("alt", "json")],
                    Some(&serde_json::Value::Object(body)),
                )?;
                if ctx.user_output_enabled() {
                    stderr.push_str(&format!("Created topic [{full}].\n"));
                }
                created.push(val);
            }
            let stdout = if ctx
                .flags
                .format
                .as_deref()
                .map(|s| s.trim())
                .is_some_and(|s| !s.is_empty())
            {
                let opts = make_display_options(ctx, "yaml");
                format_list_with_opts(ctx, created, &opts).stdout
            } else {
                String::new()
            };
            Ok(Some(CommandOutput::with_stderr(stdout, stderr)))
        }
        ["topics", "delete"] => {
            if args.positionals.is_empty() {
                let _ = req_pos(ctx, args, "TOPIC")?;
            }
            let mut cached_proj: Option<String> = None;
            let mut stderr = String::new();
            for topic in &args.positionals {
                let full = if topic.starts_with("projects/") {
                    full_resource(ctx, "projects/_/topics", topic)?
                } else {
                    let project = match cached_proj {
                        Some(ref p) => p.clone(),
                        None => {
                            let p = ctx.require_project()?;
                            cached_proj = Some(p.clone());
                            p
                        }
                    };
                    full_resource(ctx, &format!("projects/{project}/topics"), topic)?
                };
                let _ = api_mutate(
                    ctx,
                    "DELETE",
                    "pubsub",
                    PUBSUB_V1,
                    &format!("v1/{full}"),
                    &[("alt", "json")],
                    None,
                )?;
                if ctx.user_output_enabled() {
                    stderr.push_str(&format!("Deleted topic [{full}].\n"));
                }
            }
            Ok(Some(CommandOutput::with_stderr(String::new(), stderr)))
        }
        ["topics", "publish"] => {
            let topic = req_pos(ctx, args, "TOPIC")?;
            let mut attrs = serde_json::Map::new();
            for raw_attr in args.flag_values("attribute") {
                for (k, v) in crate::parse_dict_flag(ctx, "--attribute", &raw_attr)? {
                    attrs.insert(k, json!(v));
                }
            }
            if args.flag("message").is_none() && attrs.is_empty() {
                return Err(GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: "You cannot send an empty message. You must specify either a MESSAGE, one or more ATTRIBUTE, or both.".into(),
                });
            }
            let full = if topic.starts_with("projects/") {
                full_resource(ctx, "projects/_/topics", topic)?
            } else {
                let project = ctx.require_project()?;
                full_resource(ctx, &format!("projects/{project}/topics"), topic)?
            };
            let mut msg_obj = serde_json::Map::new();
            msg_obj.insert("attributes".into(), serde_json::Value::Object(attrs));
            if let Some(msg) = args.flag("message") {
                let b64 = base64::engine::general_purpose::STANDARD.encode(msg.as_bytes());
                msg_obj.insert("data".into(), json!(b64));
            }
            if let Some(ok) = args.flag("ordering-key") {
                msg_obj.insert("orderingKey".into(), json!(ok));
            }
            let val = api_mutate(
                ctx,
                "POST",
                "pubsub",
                PUBSUB_V1,
                &format!("v1/{full}:publish"),
                &[("alt", "json")],
                Some(&json!({"messages": [serde_json::Value::Object(msg_obj)]})),
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(CommandOutput::ok(format_single(&val, &opts))))
        }
        ["subscriptions", "list"] => {
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let items = api_list_paginated(
                ctx,
                "pubsub",
                PUBSUB_V1,
                &format!("v1/projects/{project}/subscriptions"),
                &[("alt", "json")],
                "subscriptions",
                "pageToken",
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        ["subscriptions", "describe"] => {
            let sub_name = req_pos(ctx, args, "SUBSCRIPTION")?;
            let full = if sub_name.starts_with("projects/") {
                full_resource(ctx, "projects/_/subscriptions", sub_name)?
            } else {
                let project = ctx.require_project()?;
                full_resource(ctx, &format!("projects/{project}/subscriptions"), sub_name)?
            };
            let val = api_get(
                ctx,
                "pubsub",
                PUBSUB_V1,
                &format!("v1/{full}"),
                &[("alt", "json")],
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(CommandOutput::ok(format_single(&val, &opts))))
        }
        ["subscriptions", "create"] => {
            let topic = args
                .flag("topic")
                .ok_or_else(|| GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: "--topic".into(),
                    message: "Must be specified.".into(),
                })?;
            if args.positionals.is_empty() {
                let _ = req_pos(ctx, args, "SUBSCRIPTION")?;
            }
            let parsed_ack = if let Some(raw_ack) = args.flag("ack-deadline") {
                Some(
                    raw_ack
                        .parse::<i64>()
                        .map_err(|_| GcloudError::InvalidArgument {
                            command: ctx.command_dot_path.clone(),
                            flag: "--ack-deadline".into(),
                            message: format!("Invalid integer value: '{raw_ack}'."),
                        })?,
                )
            } else {
                None
            };
            let parsed_retention = if let Some(dur) = args.flag("message-retention-duration") {
                Some(parse_duration_to_proto_seconds_bounded(
                    ctx,
                    "--message-retention-duration",
                    dur,
                    600,
                    31 * 86_400,
                    "10m",
                    "31d",
                )?)
            } else {
                None
            };
            let parsed_expiration = if let Some(exp) = args.flag("expiration-period") {
                if exp == "never" {
                    Some(None)
                } else {
                    Some(Some(parse_duration_to_proto_seconds_checked(
                        ctx,
                        "--expiration-period",
                        exp,
                    )?))
                }
            } else {
                None
            };
            let parsed_labels = if let Some(raw_labels) = args.flag("labels") {
                crate::parse_dict_flag(ctx, "--labels", raw_labels)?
            } else {
                Vec::new()
            };
            let mut cached_proj: Option<String> = None;
            let mut get_proj = || -> Result<String> {
                if let Some(ref p) = cached_proj {
                    return Ok(p.clone());
                }
                let p = ctx.require_project()?;
                cached_proj = Some(p.clone());
                Ok(p)
            };
            let full_topic = if topic.starts_with("projects/") {
                full_resource(ctx, "projects/_/topics", topic)?
            } else {
                let topic_proj = match args.flag("topic-project") {
                    Some(p) => p.to_string(),
                    None => get_proj()?,
                };
                full_resource(ctx, &format!("projects/{topic_proj}/topics"), topic)?
            };
            let mut created = Vec::new();
            let mut stderr = String::new();
            for sub_name in &args.positionals {
                let full = if sub_name.starts_with("projects/") {
                    full_resource(ctx, "projects/_/subscriptions", sub_name)?
                } else {
                    let project = get_proj()?;
                    full_resource(ctx, &format!("projects/{project}/subscriptions"), sub_name)?
                };
                let mut body = serde_json::Map::new();
                body.insert("name".into(), json!(full));
                body.insert("topic".into(), json!(full_topic));
                if let Some(ack) = parsed_ack {
                    body.insert("ackDeadlineSeconds".into(), json!(ack));
                }
                if let Some(ep) = args.flag("push-endpoint") {
                    body.insert("pushConfig".into(), json!({"pushEndpoint": ep}));
                }
                if args.bool_flag("enable-message-ordering") {
                    body.insert("enableMessageOrdering".into(), json!(true));
                }
                if args.bool_flag("retain-acked-messages") {
                    body.insert("retainAckedMessages".into(), json!(true));
                }
                if let Some(ref ret) = parsed_retention {
                    body.insert("messageRetentionDuration".into(), json!(ret));
                }
                if let Some(ref exp_opt) = parsed_expiration {
                    if let Some(ttl) = exp_opt {
                        body.insert("expirationPolicy".into(), json!({"ttl": ttl}));
                    } else {
                        body.insert("expirationPolicy".into(), json!({}));
                    }
                }
                if !parsed_labels.is_empty() {
                    let mut lmap = serde_json::Map::new();
                    for (k, v) in &parsed_labels {
                        lmap.insert(k.clone(), json!(v));
                    }
                    body.insert("labels".into(), serde_json::Value::Object(lmap));
                }
                let val = api_mutate(
                    ctx,
                    "PUT",
                    "pubsub",
                    PUBSUB_V1,
                    &format!("v1/{full}"),
                    &[("alt", "json")],
                    Some(&serde_json::Value::Object(body)),
                )?;
                if ctx.user_output_enabled() {
                    stderr.push_str(&format!("Created subscription [{full}].\n"));
                }
                created.push(val);
            }
            let stdout = if ctx.flags.format.is_some() {
                let opts = make_display_options(ctx, "yaml");
                format_list_with_opts(ctx, created, &opts).stdout
            } else {
                String::new()
            };
            Ok(Some(CommandOutput::with_stderr(stdout, stderr)))
        }
        ["subscriptions", "delete"] => {
            if args.positionals.is_empty() {
                let _ = req_pos(ctx, args, "SUBSCRIPTION")?;
            }
            let mut cached_proj: Option<String> = None;
            let mut stderr = String::new();
            for sub_name in &args.positionals {
                let full = if sub_name.starts_with("projects/") {
                    full_resource(ctx, "projects/_/subscriptions", sub_name)?
                } else {
                    let project = match cached_proj {
                        Some(ref p) => p.clone(),
                        None => {
                            let p = ctx.require_project()?;
                            cached_proj = Some(p.clone());
                            p
                        }
                    };
                    full_resource(ctx, &format!("projects/{project}/subscriptions"), sub_name)?
                };
                let _ = api_mutate(
                    ctx,
                    "DELETE",
                    "pubsub",
                    PUBSUB_V1,
                    &format!("v1/{full}"),
                    &[("alt", "json")],
                    None,
                )?;
                if ctx.user_output_enabled() {
                    stderr.push_str(&format!("Deleted subscription [{full}].\n"));
                }
            }
            Ok(Some(CommandOutput::with_stderr(String::new(), stderr)))
        }
        ["subscriptions", "pull"] => {
            let sub_name = req_pos(ctx, args, "SUBSCRIPTION")?;
            let parsed_mm = if let Some(raw_mm) = args.flag("max-messages") {
                let n = raw_mm
                    .parse::<usize>()
                    .map_err(|_| GcloudError::InvalidArgument {
                        command: ctx.command_dot_path.clone(),
                        flag: "--max-messages".into(),
                        message: format!("Invalid positive integer value: '{raw_mm}'."),
                    })?;
                if n == 0 {
                    return Err(GcloudError::InvalidArgument {
                        command: ctx.command_dot_path.clone(),
                        flag: "--max-messages".into(),
                        message: "Value must be greater than or equal to 1; received: 0".into(),
                    });
                }
                Some(n)
            } else {
                None
            };
            let full = if sub_name.starts_with("projects/") {
                full_resource(ctx, "projects/_/subscriptions", sub_name)?
            } else {
                let project = ctx.require_project()?;
                full_resource(ctx, &format!("projects/{project}/subscriptions"), sub_name)?
            };
            if parsed_mm.is_some() {
                eprintln!("WARNING: `--max-messages` is deprecated. Please use --limit instead.");
            }
            if ctx.flags.limit.is_some() && parsed_mm.is_some() {
                return Err(GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: "arguments not allowed simultaneously: --max-messages, --limit".into(),
                });
            }
            let max_messages = match (ctx.flags.limit, parsed_mm) {
                (Some(lim), None) => lim,
                (None, Some(mm)) => mm,
                _ => 1,
            };
            let auto_ack = args.bool_flag("auto-ack");
            let val = api_mutate(
                ctx,
                "POST",
                "pubsub",
                PUBSUB_V1,
                &format!("v1/{full}:pull"),
                &[("alt", "json")],
                Some(&json!({"maxMessages": max_messages})),
            )?;
            let mut msgs = val
                .get("receivedMessages")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            if auto_ack && !msgs.is_empty() {
                let ack_ids: Vec<&str> = msgs
                    .iter()
                    .filter_map(|m| m.get("ackId").and_then(|v| v.as_str()))
                    .collect();
                if !ack_ids.is_empty() {
                    let _ = api_mutate(
                        ctx,
                        "POST",
                        "pubsub",
                        PUBSUB_V1,
                        &format!("v1/{full}:acknowledge"),
                        &[("alt", "json")],
                        Some(&json!({"ackIds": ack_ids})),
                    )?;
                }
                for m in &mut msgs {
                    if let Some(obj) = m.as_object_mut() {
                        obj.insert("ackStatus".into(), json!("SUCCESS"));
                    }
                }
            }
            let default_fmt = if auto_ack {
                "table[box](message.data.decode(base64), message.messageId, message.orderingKey, message.attributes.list(separator='\n'), deliveryAttempt, ackStatus)"
            } else {
                "table[box](message.data.decode(base64), message.messageId, message.orderingKey, message.attributes.list(separator='\n'), deliveryAttempt, ackId)"
            };
            let opts = make_display_options(ctx, default_fmt);
            Ok(Some(format_list_with_opts(ctx, msgs, &opts)))
        }
        _ => Ok(None),
    }
}

pub fn dispatch_secrets(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    let api_ver = crate::api_version_for_track(ctx, "v1", "v1beta2", "v1beta2");
    match sub {
        ["list"] => {
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let loc_opt = args.flag("location").filter(|l| !l.is_empty());
            let (base_url, rel_path) = if let Some(loc) = loc_opt {
                if loc != "global" {
                    crate::validate_region_label(&ctx.command_dot_path, "--location", loc)
                        .map_err(|e| match e {
                            GcloudError::InvalidArgument { flag, message, .. } => {
                                GcloudError::CommandError {
                                    command: ctx.command_dot_path.clone(),
                                    message: format!("argument {flag}: {message}"),
                                }
                            }
                            other => other,
                        })?;
                    (
                        format!("https://secretmanager.{loc}.rep.googleapis.com/"),
                        format!("{api_ver}/projects/{project}/locations/{loc}/secrets"),
                    )
                } else {
                    (
                        SECRETS_V1.to_string(),
                        format!("{api_ver}/projects/{project}/locations/global/secrets"),
                    )
                }
            } else {
                (
                    SECRETS_V1.to_string(),
                    format!("{api_ver}/projects/{project}/secrets"),
                )
            };
            let items = api_list_paginated(
                ctx,
                "secretmanager",
                &base_url,
                &rel_path,
                &[("alt", "json"), ("pageSize", "100")],
                "secrets",
                "pageToken",
            )?;
            // Upstream `surface/secrets/list.py`: regional listing shows 2 columns (NAME, CREATED);
            // global listing uses `user_managed` (underscore, not hyphen).
            let table_fmt = if loc_opt.is_some() {
                "table(name.basename():label=NAME, createTime.date():label=CREATED)"
            } else {
                "table(name.basename():label=NAME, createTime.date():label=CREATED, replication.userManaged.yesno(yes=user_managed, no=automatic):label=REPLICATION_POLICY, replication.userManaged.replicas.location.list(undefined='-'):label=LOCATIONS)"
            };
            Ok(Some(format_list_output(ctx, items, table_fmt)))
        }
        ["describe"] => {
            let name = req_pos(ctx, args, "SECRET")?;
            let (secret_path, regional_loc) =
                parse_secret_resource_path_with_loc(ctx, name, args.flag("location"))?;
            let base_url = match regional_loc {
                Some(ref loc) => format!("https://secretmanager.{loc}.rep.googleapis.com/"),
                None => SECRETS_V1.to_string(),
            };
            let val = api_get(
                ctx,
                "secretmanager",
                &base_url,
                &format!("{api_ver}/{secret_path}"),
                &[("alt", "json")],
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(CommandOutput::ok(format_single(&val, &opts))))
        }
        ["versions", "list"] => {
            let secret = req_pos(ctx, args, "SECRET")?;
            let (secret_path, regional_loc) =
                parse_secret_resource_path_with_loc(ctx, secret, args.flag("location"))?;
            let base_url = match regional_loc {
                Some(ref loc) => format!("https://secretmanager.{loc}.rep.googleapis.com/"),
                None => SECRETS_V1.to_string(),
            };
            let items = api_list_paginated(
                ctx,
                "secretmanager",
                &base_url,
                &format!("{api_ver}/{secret_path}/versions"),
                &[("alt", "json"), ("pageSize", "0")],
                "versions",
                "pageToken",
            )?;
            let opts = make_display_options(
                ctx,
                "table(name.basename():label=NAME, state.lower():label=STATE, createTime.date():label=CREATED, destroyTime.date(undefined='-'):label=DESTROYED)",
            );
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        ["versions", "access"] => {
            let ver = req_pos(ctx, args, "VERSION")?;
            let loc_flag = args.flag("location").filter(|l| !l.is_empty());
            if let Some(loc) = loc_flag
                && loc != "global"
            {
                crate::validate_region_label(&ctx.command_dot_path, "--location", loc)?;
            }
            let mut regional_loc: Option<String> =
                loc_flag.filter(|l| *l != "global").map(|s| s.to_string());
            let path = if ver.starts_with("projects/") {
                let parts: Vec<&str> = ver.split('/').collect();
                if parts.len() == 6
                    && parts[0] == "projects"
                    && parts[2] == "secrets"
                    && parts[4] == "versions"
                {
                    gcloud_http::validate_path_segment(parts[1], "project")?;
                    crate::validate_resource_id(parts[3], "secret")?;
                    crate::validate_resource_id(parts[5], "VERSION")?;
                    format!("{api_ver}/{ver}:access")
                } else if parts.len() == 8
                    && parts[0] == "projects"
                    && parts[2] == "locations"
                    && parts[4] == "secrets"
                    && parts[6] == "versions"
                {
                    gcloud_http::validate_path_segment(parts[1], "project")?;
                    if parts[3] != "global" {
                        crate::validate_region_label(&ctx.command_dot_path, "location", parts[3])?;
                        regional_loc = Some(parts[3].to_string());
                    } else {
                        regional_loc = None;
                    }
                    crate::validate_resource_id(parts[5], "secret")?;
                    crate::validate_resource_id(parts[7], "VERSION")?;
                    format!("{api_ver}/{ver}:access")
                } else {
                    return Err(GcloudError::InvalidArgument {
                        command: ctx.command_dot_path.clone(),
                        flag: "VERSION".into(),
                        message: format!(
                            "Invalid secret version resource [{ver}]: expected projects/<project>/[locations/<loc>/]secrets/<secret>/versions/<version>."
                        ),
                    });
                }
            } else {
                crate::validate_resource_id(ver, "VERSION")?;
                let secret = args
                    .flag("secret")
                    .ok_or_else(|| GcloudError::InvalidArgument {
                        command: ctx.command_dot_path.clone(),
                        flag: "--secret".into(),
                        message: "Must be specified.".into(),
                    })?;
                let secret_path = if secret.starts_with("projects/") {
                    let parts: Vec<&str> = secret.split('/').collect();
                    if parts.len() == 4 && parts[0] == "projects" && parts[2] == "secrets" {
                        gcloud_http::validate_path_segment(parts[1], "project")?;
                        crate::validate_resource_id(parts[3], "--secret")?;
                        secret.to_string()
                    } else if parts.len() == 6
                        && parts[0] == "projects"
                        && parts[2] == "locations"
                        && parts[4] == "secrets"
                    {
                        gcloud_http::validate_path_segment(parts[1], "project")?;
                        if parts[3] != "global" {
                            crate::validate_region_label(
                                &ctx.command_dot_path,
                                "location",
                                parts[3],
                            )?;
                            regional_loc = Some(parts[3].to_string());
                        } else {
                            regional_loc = None;
                        }
                        crate::validate_resource_id(parts[5], "--secret")?;
                        secret.to_string()
                    } else {
                        return Err(GcloudError::InvalidArgument {
                            command: ctx.command_dot_path.clone(),
                            flag: "--secret".into(),
                            message: format!(
                                "Invalid secret resource [{secret}]: expected projects/<project>/[locations/<loc>/]secrets/<secret>."
                            ),
                        });
                    }
                } else {
                    let project = ctx.require_project()?;
                    gcloud_http::validate_path_segment(&project, "project")?;
                    crate::validate_resource_id(secret, "--secret")?;
                    if let Some(loc) = loc_flag {
                        format!("projects/{project}/locations/{loc}/secrets/{secret}")
                    } else {
                        format!("projects/{project}/secrets/{secret}")
                    }
                };
                format!("{api_ver}/{secret_path}/versions/{ver}:access")
            };
            let secrets_base = if let Some(ref loc) = regional_loc {
                format!("https://secretmanager.{loc}.rep.googleapis.com/")
            } else {
                SECRETS_V1.to_string()
            };
            let val = api_get(
                ctx,
                "secretmanager",
                &secrets_base,
                &path,
                &[("alt", "json")],
            )?;
            let b64 = val
                .get("payload")
                .and_then(|p| p.get("data"))
                .and_then(|d| d.as_str())
                .unwrap_or("");
            let decoded = base64::engine::general_purpose::STANDARD
                .decode(b64)
                .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(b64))
                .map_err(|e| GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: format!("Failed to base64-decode secret payload: {e}"),
                })?;
            // Upstream `secrets versions access`: verify `payload.dataCrc32c` integrity checksum!
            if let Some(expected_crc) = val.pointer("/payload/dataCrc32c").and_then(|v| {
                v.as_i64()
                    .or_else(|| v.as_str().and_then(|s| s.parse::<i64>().ok()))
            }) {
                let actual_crc = gcloud_plugins::crc32c::crc32c(&decoded) as i64;
                if actual_crc != expected_crc {
                    return Err(GcloudError::CommandError {
                        command: ctx.command_dot_path.clone(),
                        message: format!(
                            "Data corruption detected: payload CRC32C [{actual_crc}] does not match expected [{expected_crc}]."
                        ),
                    });
                }
            }
            if let Some(out_file) = args.flag("out-file") {
                if out_file == "-" {
                    return Ok(Some(CommandOutput::ok_bytes(decoded)));
                }
                let out_path = std::path::Path::new(out_file);
                if out_path.is_dir() {
                    return Err(GcloudError::CommandError {
                        command: ctx.command_dot_path.clone(),
                        message: format!("--out-file [{out_file}] is a directory."),
                    });
                }
                let fname = out_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("secret");
                let tmp_path = out_path.with_file_name(format!(
                    ".{fname}.tmp.{}.{}",
                    std::process::id(),
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_nanos())
                        .unwrap_or(0)
                ));
                let write_res: Result<()> = (|| {
                    use std::io::Write;
                    #[cfg(unix)]
                    let mut f = {
                        use std::os::unix::fs::OpenOptionsExt;
                        std::fs::OpenOptions::new()
                            .create_new(true)
                            .write(true)
                            .mode(0o600)
                            .open(&tmp_path)?
                    };
                    #[cfg(not(unix))]
                    let mut f = std::fs::OpenOptions::new()
                        .create_new(true)
                        .write(true)
                        .open(&tmp_path)?;
                    f.write_all(&decoded)?;
                    f.sync_all()?;
                    std::fs::rename(&tmp_path, out_path)?;
                    Ok(())
                })();
                if write_res.is_err() {
                    let _ = std::fs::remove_file(&tmp_path);
                }
                write_res?;
                return Ok(Some(CommandOutput::ok(String::new())));
            }
            if ctx
                .flags
                .format
                .as_deref()
                .is_some_and(|f| !f.trim().is_empty())
            {
                let opts = make_display_options(ctx, "yaml");
                return Ok(Some(CommandOutput::ok(format_single(&val, &opts))));
            }
            Ok(Some(CommandOutput::ok_bytes(decoded)))
        }
        _ => Ok(None),
    }
}

pub fn dispatch_logging(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    match sub {
        ["logs", "list"] => {
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let items = api_list_paginated(
                ctx,
                "logging",
                LOGGING_V2,
                &format!("v2/projects/{project}/logs"),
                &[("alt", "json")],
                "logNames",
                "pageToken",
            )?;
            let opts = make_display_options(ctx, "table(.:label=NAME)");
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        ["read"] => {
            let user_filter = args.positionals.first().map(|s| s.as_str()).unwrap_or("");
            let order = match args
                .flag("order")
                .unwrap_or("desc")
                .to_ascii_lowercase()
                .as_str()
            {
                "asc" => "timestamp asc",
                "desc" => "timestamp desc",
                other => {
                    return Err(GcloudError::InvalidArgument {
                        command: ctx.command_dot_path.clone(),
                        flag: "--order".into(),
                        message: format!("Invalid choice: '{other}'. Expected one of: asc, desc."),
                    });
                }
            };
            crate::reject_mutex_flags(
                ctx,
                &[
                    ("--billing-account", args.flag("billing-account").is_some()),
                    ("--folder", args.flag("folder").is_some()),
                    ("--organization", args.flag("organization").is_some()),
                    (
                        "--project",
                        args.flag("project").is_some() || ctx.flags.project.is_some(),
                    ),
                ],
            )?;
            let has_loc = args.flag("location").is_some();
            let has_bucket = args.flag("bucket").is_some();
            let has_view = args.flag("view").is_some();
            let any_view_flag = has_loc || has_bucket || has_view;
            if args.flag("resource-names").is_some() && any_view_flag {
                return Err(GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: "--resource-names".into(),
                    message: "argument --resource-names: At most one of --resource-names | (--bucket --location --view) may be specified.".into(),
                });
            }
            if any_view_flag && !(has_loc && has_bucket && has_view) {
                return Err(GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: "--location / --bucket / --view".into(),
                    message: "All of (--location, --bucket, --view) must be specified together."
                        .into(),
                });
            }
            let mut filter_parts: Vec<String> = Vec::new();
            // Validate `--freshness` BEFORE `require_project()` so invalid durations fail with exit 2 locally.
            let effective_freshness = args.flag("freshness").or_else(|| {
                if order == "timestamp desc" && !user_filter.contains("timestamp") {
                    Some("1d")
                } else {
                    None
                }
            });
            if let Some(freshness) = effective_freshness {
                let secs = parse_duration_secs(freshness)
                    .filter(|&s| s >= 0)
                    .ok_or_else(|| GcloudError::InvalidArgument {
                        command: ctx.command_dot_path.clone(),
                        flag: "--freshness".into(),
                        message: format!("Invalid duration: '{freshness}'."),
                    })?;
                if order == "timestamp desc" && !user_filter.contains("timestamp") {
                    let delta = chrono::TimeDelta::try_seconds(secs).ok_or_else(|| {
                        GcloudError::InvalidArgument {
                            command: ctx.command_dot_path.clone(),
                            flag: "--freshness".into(),
                            message: format!("Duration out of range: '{freshness}'."),
                        }
                    })?;
                    let since_dt =
                        chrono::Utc::now()
                            .checked_sub_signed(delta)
                            .ok_or_else(|| GcloudError::InvalidArgument {
                                command: ctx.command_dot_path.clone(),
                                flag: "--freshness".into(),
                                message: format!("Duration out of range: '{freshness}'."),
                            })?;
                    let since = since_dt.format("%Y-%m-%dT%H:%M:%SZ").to_string();
                    filter_parts.push(format!("timestamp>=\"{since}\""));
                }
            }
            if !user_filter.is_empty() {
                filter_parts.push(user_filter.to_string());
            }
            let combined_filter = filter_parts.join(" AND ");

            let resource_names: Vec<String> = if let Some(raw_rns) = args.flag("resource-names") {
                raw_rns
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            } else {
                let parent = if let Some(ba) = args.flag("billing-account") {
                    format!(
                        "billingAccounts/{}",
                        ba.trim_start_matches("billingAccounts/")
                    )
                } else if let Some(org) = args.flag("organization") {
                    format!("organizations/{}", org.trim_start_matches("organizations/"))
                } else if let Some(folder) = args.flag("folder") {
                    format!("folders/{}", folder.trim_start_matches("folders/"))
                } else {
                    let project = ctx.require_project()?;
                    format!("projects/{project}")
                };
                if any_view_flag {
                    let loc = args.flag("location").unwrap();
                    let bucket = args.flag("bucket").unwrap();
                    let view = args.flag("view").unwrap();
                    vec![format!(
                        "{parent}/locations/{loc}/buckets/{bucket}/views/{view}"
                    )]
                } else {
                    vec![parent]
                }
            };

            let limit = ctx.flags.limit;
            let can_early_stop = ctx.flags.filter.is_none() && ctx.flags.flatten.is_empty();
            let req_page_size = ctx
                .flags
                .page_size
                .or(if can_early_stop { limit } else { None })
                .unwrap_or(1000)
                .clamp(1, 1000);
            const MAX_LIST_PAGES: usize = 10_000;
            let mut items: Vec<serde_json::Value> = Vec::new();
            let mut page_token: Option<String> = None;
            let mut seen_tokens: std::collections::HashSet<String> =
                std::collections::HashSet::new();
            for _page in 0..MAX_LIST_PAGES {
                let mut body = serde_json::Map::new();
                body.insert("orderBy".into(), json!(order));
                body.insert("pageSize".into(), json!(req_page_size));
                body.insert("resourceNames".into(), json!(resource_names));
                if !combined_filter.is_empty() {
                    body.insert("filter".into(), json!(combined_filter));
                }
                if let Some(ref pt) = page_token {
                    body.insert("pageToken".into(), json!(pt));
                }
                let val = api_mutate(
                    ctx,
                    "POST",
                    "logging",
                    LOGGING_V2,
                    "v2/entries:list",
                    &[("alt", "json")],
                    Some(&serde_json::Value::Object(body)),
                )?;
                if let Some(entries) = val.get("entries").and_then(|v| v.as_array()) {
                    items.extend(entries.iter().cloned());
                }
                if can_early_stop
                    && let Some(lim) = limit
                    && items.len() >= lim
                {
                    break;
                }
                if let Some(next) = val
                    .get("nextPageToken")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    && seen_tokens.insert(next.to_string())
                {
                    page_token = Some(next.to_string());
                } else {
                    break;
                }
            }
            let opts = make_display_options(ctx, "yaml");
            // Upstream `logging read` inherits from `base.Command` (not `base.ListCommand`),
            // so empty results do NOT emit `Listed 0 items.` on stderr.
            Ok(Some(CommandOutput::ok(format_list(items, &opts))))
        }
        ["sinks", "list"] => {
            crate::reject_mutex_flags(
                ctx,
                &[
                    ("--billing-account", args.flag("billing-account").is_some()),
                    ("--folder", args.flag("folder").is_some()),
                    ("--organization", args.flag("organization").is_some()),
                    ("--project", ctx.flags.project.is_some()),
                ],
            )?;
            let parent = if let Some(raw_org) = args.flag("organization") {
                let org = raw_org.strip_prefix("organizations/").unwrap_or(raw_org);
                gcloud_http::validate_path_segment(org, "--organization")?;
                format!("organizations/{org}")
            } else if let Some(raw_folder) = args.flag("folder") {
                let folder = raw_folder.strip_prefix("folders/").unwrap_or(raw_folder);
                gcloud_http::validate_path_segment(folder, "--folder")?;
                format!("folders/{folder}")
            } else if let Some(raw_ba) = args.flag("billing-account") {
                let ba = raw_ba.strip_prefix("billingAccounts/").unwrap_or(raw_ba);
                gcloud_http::validate_path_segment(ba, "--billing-account")?;
                format!("billingAccounts/{ba}")
            } else {
                let project = ctx.require_project()?;
                gcloud_http::validate_path_segment(&project, "project")?;
                format!("projects/{project}")
            };
            let mut q = vec![("alt", "json")];
            if let Some(sf) = args.flag("sink-filter").filter(|s| !s.is_empty()) {
                q.push(("filter", sf));
            }
            let mut items = api_list_paginated(
                ctx,
                "logging",
                LOGGING_V2,
                &format!("v2/{parent}/sinks"),
                &q,
                "sinks",
                "pageToken",
            )?;
            // Upstream `surface/logging/sinks/list.py:70-71`: default missing/empty `filter` to `"(empty filter)"`.
            for item in &mut items {
                if let Some(obj) = item.as_object_mut() {
                    let is_empty_filter = obj
                        .get("filter")
                        .and_then(|v| v.as_str())
                        .is_none_or(|s| s.is_empty());
                    if is_empty_filter {
                        obj.insert("filter".into(), json!("(empty filter)"));
                    }
                }
            }
            let opts = make_display_options(ctx, "table(name, destination, filter)");
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        _ => Ok(None),
    }
}

pub fn dispatch_dns(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    let dns_ver = crate::api_version_for_track(ctx, "dns/v1", "dns/v1beta2", "dns/v1beta2");
    match sub {
        ["managed-zones", "list"] => {
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let mut items = api_list_paginated(
                ctx,
                "dns",
                DNS_V1,
                &format!("{dns_ver}/projects/{project}/managedZones"),
                &[("alt", "json"), ("maxResults", "100")],
                "managedZones",
                "pageToken",
            )?;
            if ctx.flags.uri {
                let uri_base = ctx.resolve_api_base_url("dns", &format!("{DNS_V1}{dns_ver}/"));
                for item in &mut items {
                    if let Some(obj) = item.as_object_mut()
                        && !obj.contains_key("uri")
                        && let Some(zname) = obj.get("name").and_then(|v| v.as_str())
                        && !zname.is_empty()
                    {
                        obj.insert(
                            "uri".into(),
                            json!(format!("{uri_base}projects/{project}/managedZones/{zname}")),
                        );
                    }
                }
            }
            let opts = make_display_options(ctx, "table(name, dnsName, description, visibility)");
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        ["managed-zones", "describe"] => {
            let zone = req_pos(ctx, args, "ZONE_NAME")?;
            crate::validate_resource_id(zone, "ZONE_NAME")?;
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let val = api_get(
                ctx,
                "dns",
                DNS_V1,
                &format!("{dns_ver}/projects/{project}/managedZones/{zone}"),
                &[("alt", "json")],
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(CommandOutput::ok(format_single(&val, &opts))))
        }
        ["record-sets", "list"] => {
            let zone = args
                .flag("zone")
                .ok_or_else(|| GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: "--zone".into(),
                    message: "Must be specified.".into(),
                })?;
            if args.flag("type").is_some() && args.flag("name").is_none() {
                return Err(GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: "--type".into(),
                    message: "--name must be specified.".into(),
                });
            }
            crate::validate_resource_id(zone, "zone")?;
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let max_res_str = ctx.flags.page_size.unwrap_or(100).to_string();
            let mut q = vec![("alt", "json"), ("maxResults", max_res_str.as_str())];
            let norm_name = args.flag("name").map(|n| {
                if n.ends_with('.') {
                    n.to_string()
                } else {
                    format!("{n}.")
                }
            });
            if let Some(ref name) = norm_name {
                q.push(("name", name.as_str()));
            }
            if let Some(rtype) = args.flag("type") {
                q.push(("type", rtype));
            }
            let items = api_list_paginated(
                ctx,
                "dns",
                DNS_V1,
                &format!("{dns_ver}/projects/{project}/managedZones/{zone}/rrsets"),
                &q,
                "rrsets",
                "pageToken",
            )?;
            let opts =
                make_display_options(ctx, "table(name, type, ttl, rrdatas.list():label=DATA)");
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        _ => Ok(None),
    }
}

pub fn dispatch_kms(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    match sub {
        ["keyrings", "list"] => {
            let loc = args
                .flag("location")
                .ok_or_else(|| GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: "--location".into(),
                    message: "Must be specified.".into(),
                })?;
            crate::validate_resource_id(loc, "location")?;
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let items = api_list_paginated(
                ctx,
                "cloudkms",
                KMS_V1,
                &format!("v1/projects/{project}/locations/{loc}/keyRings"),
                &[("alt", "json"), ("pageSize", "100")],
                "keyRings",
                "pageToken",
            )?;
            let opts = make_display_options(ctx, "table(name)");
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        ["keys", "list"] => {
            let kr_raw = args
                .flag("keyring")
                .ok_or_else(|| GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: "--keyring".into(),
                    message: "Must be specified.".into(),
                })?;
            let (project, loc, kr) = if kr_raw.starts_with("projects/") {
                let segs: Vec<&str> = kr_raw.split('/').collect();
                if segs.len() == 6
                    && segs[0] == "projects"
                    && segs[2] == "locations"
                    && segs[4] == "keyRings"
                {
                    (
                        segs[1].to_string(),
                        segs[3].to_string(),
                        segs[5].to_string(),
                    )
                } else {
                    return Err(GcloudError::InvalidArgument {
                        command: ctx.command_dot_path.clone(),
                        flag: "--keyring".into(),
                        message: format!("Invalid keyring resource name: '{kr_raw}'."),
                    });
                }
            } else {
                let loc = args
                    .flag("location")
                    .ok_or_else(|| GcloudError::InvalidArgument {
                        command: ctx.command_dot_path.clone(),
                        flag: "--location".into(),
                        message: "Must be specified.".into(),
                    })?;
                (ctx.require_project()?, loc.to_string(), kr_raw.to_string())
            };
            gcloud_http::validate_path_segment(&project, "project")?;
            crate::validate_resource_id(&loc, "location")?;
            crate::validate_resource_id(&kr, "keyring")?;
            let items = api_list_paginated(
                ctx,
                "cloudkms",
                KMS_V1,
                &format!("v1/projects/{project}/locations/{loc}/keyRings/{kr}/cryptoKeys"),
                &[("alt", "json"), ("pageSize", "100")],
                "cryptoKeys",
                "pageToken",
            )?;
            let opts = make_display_options(
                ctx,
                "table(name, purpose, versionTemplate.algorithm:label=ALGORITHM, versionTemplate.protectionLevel:label=PROTECTION_LEVEL, labels, primary.name.basename():label=PRIMARY_ID, primary.state:label=PRIMARY_STATE)",
            );
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        _ => Ok(None),
    }
}

pub fn dispatch_sql(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    match sub {
        ["instances", "list"] => {
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            // Python gcloud attaches X-Goog-User-Project for user OAuth credentials (`cred-type/u`)
            // so GCP enforces whether sqladmin.googleapis.com is enabled on the target project.
            let is_token_file = ctx
                .config
                .get_property("auth", "access_token_file", &ctx.flags)
                .is_some()
                || std::env::var("CLOUDSDK_AUTH_ACCESS_TOKEN").is_ok();
            let mut extra_hdrs = indexmap::IndexMap::new();
            if !is_token_file {
                extra_hdrs.insert("X-Goog-User-Project".to_string(), project.clone());
            }
            let mut items = api_list_paginated_eager_with_headers(
                ctx,
                "sql",
                SQL_V1,
                &format!("sql/v1beta4/projects/{project}/instances"),
                &[("alt", "json"), ("maxResults", "1000")],
                "items",
                "pageToken",
                if extra_hdrs.is_empty() {
                    None
                } else {
                    Some(&extra_hdrs)
                },
            )?;
            if crate::uses_default_table_format(ctx) {
                for item in &mut items {
                    let ips = item.get("ipAddresses").and_then(|v| v.as_array());
                    let find_ip = |ty: &str| -> String {
                        ips.and_then(|arr| {
                            arr.iter().find_map(|entry| {
                                if entry.get("type").and_then(|v| v.as_str()) == Some(ty) {
                                    entry
                                        .get("ipAddress")
                                        .and_then(|v| v.as_str())
                                        .map(str::to_string)
                                } else {
                                    None
                                }
                            })
                        })
                        .unwrap_or_else(|| "-".to_string())
                    };
                    let primary = find_ip("PRIMARY");
                    let private = find_ip("PRIVATE");
                    if let Some(obj) = item.as_object_mut() {
                        obj.insert("__primary_ip".into(), json!(primary));
                        obj.insert("__private_ip".into(), json!(private));
                    }
                }
            }
            let opts = make_display_options(
                ctx,
                "table(name, databaseVersion:label=DATABASE_VERSION, firstof(gceZone, region):label=LOCATION, settings.tier:label=TIER, __primary_ip:label=PRIMARY_ADDRESS, __private_ip:label=PRIVATE_ADDRESS, state:label=STATUS)",
            );
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        ["instances", "describe"] => {
            let inst = req_pos(ctx, args, "INSTANCE")?;
            crate::validate_resource_id(inst, "INSTANCE")?;
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let val = api_get(
                ctx,
                "sql",
                SQL_V1,
                &format!("sql/v1beta4/projects/{project}/instances/{inst}"),
                &[("alt", "json")],
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(CommandOutput::ok(format_single(&val, &opts))))
        }
        ["databases", "list"] => {
            let inst = args
                .flag("instance")
                .ok_or_else(|| GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: "--instance".into(),
                    message: "Must be specified.".into(),
                })?;
            crate::validate_resource_id(inst, "instance")?;
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let items = api_list_paginated(
                ctx,
                "sql",
                SQL_V1,
                &format!("sql/v1beta4/projects/{project}/instances/{inst}/databases"),
                &[("alt", "json")],
                "items",
                "pageToken",
            )?;
            let opts = make_display_options(ctx, "table(name, charset, collation)");
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        _ => Ok(None),
    }
}

pub fn dispatch_artifacts(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    match sub {
        ["locations", "list"] => {
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let raw = api_list_paginated_eager(
                ctx,
                "artifactregistry",
                AR_V1,
                &format!("v1beta2/projects/{project}/locations"),
                &[("alt", "json")],
                "locations",
                "pageToken",
            )?;
            let projected: Vec<serde_json::Value> = raw
                .into_iter()
                .filter_map(|v| {
                    v.get("locationId")
                        .and_then(|s| s.as_str())
                        .or_else(|| {
                            v.get("name")
                                .and_then(|s| s.as_str())
                                .and_then(|n| n.rsplit('/').next())
                        })
                        .map(|loc| json!({"name": loc}))
                })
                .collect();
            let opts = make_display_options(ctx, "table(name:label=LOCATIONS)");
            Ok(Some(format_list_with_opts(ctx, projected, &opts)))
        }
        ["repositories", "list"] => {
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let explicit_loc = args
                .flag("location")
                .map(|s| s.to_string())
                .or_else(|| ctx.config.get_property("artifacts", "location", &ctx.flags));

            let (items, stderr) = match explicit_loc.as_deref() {
                Some(loc) if !loc.is_empty() && loc != "all" => {
                    crate::validate_resource_id(loc, "location")?;
                    let list = api_list_paginated_eager(
                        ctx,
                        "artifactregistry",
                        AR_V1,
                        &format!("v1/projects/{project}/locations/{loc}/repositories"),
                        &[("alt", "json")],
                        "repositories",
                        "pageToken",
                    )?;
                    let err = if ctx.user_output_enabled() {
                        format!("Listing items under project {project}, location {loc}.\n\n")
                    } else {
                        String::new()
                    };
                    (list, err)
                }
                _ => {
                    // Discover all locations first (never truncated by `--limit`) and fan out in parallel
                    let locs_raw = crate::api_list_paginated_eager_all(
                        ctx,
                        "artifactregistry",
                        AR_V1,
                        &format!("v1beta2/projects/{project}/locations"),
                        &[("alt", "json")],
                        "locations",
                        "pageToken",
                    )?;
                    let loc_ids: Vec<String> = locs_raw
                        .into_iter()
                        .filter_map(|v| {
                            v.get("locationId")
                                .and_then(|s| s.as_str())
                                .map(|s| s.to_string())
                        })
                        .collect();
                    gcloud_http::validate_path_segment(&project, "project")?;
                    let valid_locs: Vec<String> = loc_ids
                        .into_iter()
                        .filter(|loc| gcloud_http::validate_path_segment(loc, "location").is_ok())
                        .collect();
                    let mut all_repos: Vec<serde_json::Value> = Vec::new();
                    // Cap concurrency to 16 workers so a malicious/large locations list never exhausts OS threads.
                    const MAX_AR_WORKERS: usize = 16;
                    for batch in valid_locs.chunks(MAX_AR_WORKERS) {
                        let results: Vec<Result<Vec<serde_json::Value>>> = std::thread::scope(
                            |s| {
                                let handles: Vec<_> = batch
                                    .iter()
                                    .map(|loc| {
                                        let proj_ref = project.as_str();
                                        s.spawn(move || {
                                            api_list_paginated_eager(
                                                ctx,
                                                "artifactregistry",
                                                AR_V1,
                                                &format!(
                                                    "v1/projects/{proj_ref}/locations/{loc}/repositories"
                                                ),
                                                &[("alt", "json")],
                                                "repositories",
                                                "pageToken",
                                            )
                                        })
                                    })
                                    .collect();
                                handles
                                    .into_iter()
                                    .map(|h| {
                                        h.join().unwrap_or_else(|_| {
                                            Err(GcloudError::Message(
                                                "Artifact Registry worker thread panicked".into(),
                                            ))
                                        })
                                    })
                                    .collect()
                            },
                        );
                        for res in results {
                            let mut chunk = res?;
                            all_repos.append(&mut chunk);
                        }
                    }
                    let err = if ctx.user_output_enabled() {
                        format!("Listing items under project {project}, across all locations.\n\n")
                    } else {
                        String::new()
                    };
                    (all_repos, err)
                }
            };
            let opts = make_display_options(
                ctx,
                "table[title='ARTIFACT_REGISTRY'](name.basename():label=REPOSITORY, format:label=FORMAT, mode.basename(undefined=STANDARD_REPOSITORY):label=MODE, description:label=DESCRIPTION, name.segment(3):label=LOCATION, labels.list():label=LABELS, kmsKeyName.yesno(yes='Customer-managed key', no='Google-managed key'):label=ENCRYPTION, createTime.date(tz=LOCAL), updateTime.date(tz=LOCAL), sizeBytes.size(zero='0', precision=3, units_out=M):label='SIZE (MB)')",
            );
            let stdout = format_list(items, &opts);
            let mut final_stderr = stderr;
            if stdout.is_empty() && ctx.flags.format.is_none() && ctx.user_output_enabled() {
                final_stderr.push_str("Listed 0 items.\n");
            }
            Ok(Some(CommandOutput::with_stderr(stdout, final_stderr)))
        }
        ["repositories", "describe"] => {
            let repo_raw = req_pos(ctx, args, "REPOSITORY")?;
            let (project, loc, repo) = crate::parse_regional_resource(
                ctx,
                args,
                repo_raw,
                "repositories",
                "locations",
                "--location",
                Some(("artifacts", "location")),
            )?;
            let val = api_get(
                ctx,
                "artifactregistry",
                AR_V1,
                &format!("v1/projects/{project}/locations/{loc}/repositories/{repo}"),
                &[("alt", "json")],
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(CommandOutput::ok(format_single(&val, &opts))))
        }
        _ => Ok(None),
    }
}

pub fn dispatch_builds(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    match sub {
        ["list"] => {
            let project = ctx.require_project()?;
            let region = args
                .flag("region")
                .map(|s| s.to_string())
                .or_else(|| ctx.config.get_property("builds", "region", &ctx.flags))
                .unwrap_or_else(|| "global".to_string());
            gcloud_http::validate_path_segment(&project, "project")?;
            crate::validate_resource_id(&region, "region")?;
            let page_size = ctx.flags.page_size.unwrap_or(20).to_string();
            let mut q = vec![("alt", "json"), ("pageSize", page_size.as_str())];
            if args.bool_flag("ongoing") {
                q.push(("filter", "status=\"WORKING\" OR status=\"QUEUED\""));
            }
            // Upstream `gcloud builds list` sets default `--limit=50` on the command parser
            // so BOTH pagination stops at 50 AND DisplayOptions limits after --filter/--sort-by.
            let mut builds_ctx = ctx.clone();
            if builds_ctx.flags.limit.is_none() {
                builds_ctx.flags.limit = Some(50);
            }
            let mut items = api_list_paginated(
                &builds_ctx,
                "cloudbuild",
                BUILD_V1,
                &format!("v1/projects/{project}/locations/{region}/builds"),
                &q,
                "builds",
                "pageToken",
            )?;
            if crate::uses_default_table_format(&builds_ctx) {
                for item in &mut items {
                    let dur_str = match (
                        item.get("startTime")
                            .and_then(|v| v.as_str())
                            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok()),
                        item.get("finishTime")
                            .and_then(|v| v.as_str())
                            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok()),
                    ) {
                        (Some(st), Some(fi)) => {
                            let secs = (fi - st).num_seconds().max(0);
                            if secs >= 3600 {
                                let h = secs / 3600;
                                let m = (secs % 3600) / 60;
                                let s = secs % 60;
                                if m > 0 && s > 0 {
                                    format!("{h}H{m}M{s}S")
                                } else if m > 0 {
                                    format!("{h}H{m}M")
                                } else if s > 0 {
                                    format!("{h}H{s}S")
                                } else {
                                    format!("{h}H")
                                }
                            } else if secs >= 60 {
                                let m = secs / 60;
                                let s = secs % 60;
                                if s > 0 {
                                    format!("{m}M{s}S")
                                } else {
                                    format!("{m}M")
                                }
                            } else {
                                format!("{secs}S")
                            }
                        }
                        _ => "-".to_string(),
                    };
                    let src_str = if let Some(ss) = item.pointer("/source/storageSource") {
                        let b = ss.get("bucket").and_then(|v| v.as_str()).unwrap_or("");
                        let o = ss.get("object").and_then(|v| v.as_str()).unwrap_or("");
                        if !b.is_empty() && !o.is_empty() {
                            format!("gs://{b}/{o}")
                        } else {
                            "-".to_string()
                        }
                    } else if let Some(rs) = item.pointer("/source/repoSource") {
                        let repo = rs.get("repoName").and_then(|v| v.as_str()).unwrap_or("");
                        let rev = rs
                            .get("commitSha")
                            .or_else(|| rs.get("branchName"))
                            .or_else(|| rs.get("tagName"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("");
                        if !repo.is_empty() && !rev.is_empty() {
                            format!("{repo}@{rev}")
                        } else if !repo.is_empty() {
                            repo.to_string()
                        } else {
                            "-".to_string()
                        }
                    } else {
                        "-".to_string()
                    };
                    let imgs_str = item
                        .pointer("/results/images")
                        .and_then(|v| v.as_array())
                        .filter(|a| !a.is_empty())
                        .map(|arr| {
                            let first = arr[0].get("name").and_then(|v| v.as_str()).unwrap_or("-");
                            if arr.len() > 1 {
                                format!("{first} (+{} more)", arr.len() - 1)
                            } else {
                                first.to_string()
                            }
                        })
                        .unwrap_or_else(|| "-".to_string());
                    if let Some(obj) = item.as_object_mut() {
                        obj.insert("__duration".into(), json!(dur_str));
                        obj.insert("__source".into(), json!(src_str));
                        obj.insert("__images".into(), json!(imgs_str));
                    }
                }
            }
            if builds_ctx.flags.uri {
                let uri_base = builds_ctx.resolve_api_base_url("cloudbuild", BUILD_V1);
                for item in &mut items {
                    if let Some(obj) = item.as_object_mut()
                        && !obj.contains_key("uri")
                        && let Some(bid) = obj.get("id").and_then(|v| v.as_str())
                        && !bid.is_empty()
                    {
                        let pid = obj
                            .get("projectId")
                            .and_then(|v| v.as_str())
                            .unwrap_or(&project);
                        obj.insert(
                            "uri".into(),
                            json!(format!("{uri_base}v1/projects/{pid}/builds/{bid}")),
                        );
                    }
                }
            }
            let opts = make_display_options(
                &builds_ctx,
                "table(id, createTime.date('%Y-%m-%dT%H:%M:%S%Oz', undefined='-'):label=CREATE_TIME, __duration:label=DURATION, __source:label=SOURCE, __images:label=IMAGES, status)",
            );
            Ok(Some(format_list_with_opts(&builds_ctx, items, &opts)))
        }
        ["describe"] => {
            let id_raw = req_pos(ctx, args, "BUILD")?;
            let (project, region, id) = if id_raw.starts_with("projects/") {
                crate::parse_regional_resource(
                    ctx,
                    args,
                    id_raw,
                    "builds",
                    "locations",
                    "--region",
                    Some(("builds", "region")),
                )?
            } else {
                let region = args
                    .flag("region")
                    .map(|s| s.to_string())
                    .or_else(|| ctx.config.get_property("builds", "region", &ctx.flags))
                    .unwrap_or_else(|| "global".to_string());
                crate::validate_resource_id(&region, "region")?;
                crate::validate_resource_id(id_raw, "BUILD")?;
                let project = ctx.require_project()?;
                gcloud_http::validate_path_segment(&project, "project")?;
                (project, region, id_raw.to_string())
            };
            let val = api_get(
                ctx,
                "cloudbuild",
                BUILD_V1,
                &format!("v1/projects/{project}/locations/{region}/builds/{id}"),
                &[("alt", "json")],
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(CommandOutput::ok(format_single(&val, &opts))))
        }
        _ => Ok(None),
    }
}

pub fn dispatch_functions(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    match sub {
        ["list"] => {
            let project = ctx.require_project()?;
            gcloud_http::validate_path_segment(&project, "project")?;
            let raw_locs: Vec<String> = if let Some(regions) = args.flag("regions") {
                regions
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            } else if let Some(region) = args.flag("region") {
                vec![region.to_string()]
            } else {
                vec!["-".to_string()]
            };
            let locs = if raw_locs.is_empty() {
                vec!["-".to_string()]
            } else {
                raw_locs
            };
            let mut items = Vec::new();
            let mut seen_names: std::collections::HashSet<String> =
                std::collections::HashSet::new();
            // Upstream `functions list` queries v1 locations, then v2 (`environment="GEN_2"`) + v1 functions
            let _ = api_get(
                ctx,
                "cloudfunctions",
                FUNC_V2,
                &format!("v1/projects/{project}/locations"),
                &[("alt", "json")],
            );
            let v2_ver = crate::api_version_for_track(ctx, "v2", "v2beta", "v2alpha");
            for loc in &locs {
                if loc != "-" {
                    crate::validate_resource_id(loc, "--regions")?;
                }
                let v2_items = api_list_paginated(
                    ctx,
                    "cloudfunctions",
                    FUNC_V2,
                    &format!("{v2_ver}/projects/{project}/locations/{loc}/functions"),
                    &[
                        ("alt", "json"),
                        ("filter", "environment=\"GEN_2\""),
                        ("pageSize", "100"),
                    ],
                    "functions",
                    "pageToken",
                )?;
                for it in v2_items {
                    let key = it
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    if key.is_empty() || seen_names.insert(key) {
                        items.push(it);
                    }
                }
                if let Ok(v1_items) = api_list_paginated(
                    ctx,
                    "cloudfunctions",
                    FUNC_V2,
                    &format!("v1/projects/{project}/locations/{loc}/functions"),
                    &[("alt", "json"), ("pageSize", "100")],
                    "functions",
                    "pageToken",
                ) {
                    for it in v1_items {
                        let key = it
                            .get("name")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        if key.is_empty() || seen_names.insert(key) {
                            items.push(it);
                        }
                    }
                }
            }
            if crate::uses_default_table_format(ctx) {
                for item in &mut items {
                    let trigger = if item.get("eventTrigger").is_some_and(|v| !v.is_null()) {
                        "Event Trigger"
                    } else if item.get("httpsTrigger").is_some_and(|v| !v.is_null())
                        || item
                            .pointer("/serviceConfig/uri")
                            .and_then(|v| v.as_str())
                            .is_some_and(|s| !s.is_empty())
                    {
                        "HTTP Trigger"
                    } else {
                        ""
                    };
                    let env_str = match item.get("environment").and_then(|v| v.as_str()) {
                        Some("GEN_2") => "2nd gen".to_string(),
                        Some("GEN_1") => "1st gen".to_string(),
                        Some(other) => other.to_string(),
                        None => "1st gen".to_string(),
                    };
                    if let Some(obj) = item.as_object_mut() {
                        obj.insert("__trigger".into(), json!(trigger));
                        obj.insert("__env".into(), json!(env_str));
                    }
                }
            }
            let opts = make_display_options(
                ctx,
                "table(name.basename():sort=1:label=NAME, firstof(status, state):label=STATE, __trigger:label=TRIGGER, name.segment(3):label=REGION, __env:label=ENVIRONMENT)",
            );
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        ["describe"] => {
            let name_raw = req_pos(ctx, args, "NAME")?;
            let (project, loc, name) = if name_raw.starts_with("projects/") {
                crate::parse_regional_resource(
                    ctx,
                    args,
                    name_raw,
                    "functions",
                    "locations",
                    "--region",
                    Some(("functions", "region")),
                )?
            } else {
                let loc = args
                    .flag("region")
                    .map(|s| s.to_string())
                    .or_else(|| ctx.config.get_property("functions", "region", &ctx.flags))
                    .unwrap_or_else(|| "us-central1".to_string());
                crate::validate_resource_id(&loc, "region")?;
                crate::validate_resource_id(name_raw, "NAME")?;
                let project = ctx.require_project()?;
                gcloud_http::validate_path_segment(&project, "project")?;
                (project, loc, name_raw.to_string())
            };
            let v2_ver = crate::api_version_for_track(ctx, "v2", "v2beta", "v2alpha");
            // Use `get_explicit_property` (not `get_property`) so the registry default `"false"`
            // for `functions/gen2` does NOT force v1 when neither `--v2`/`--gen2` nor config was set.
            let explicit_gen2_prop =
                ctx.config
                    .get_explicit_property("functions", "gen2", &ctx.flags);
            let explicit_gen = args.has_flag("v2")
                || args.has_flag("no-v2")
                || args.has_flag("gen2")
                || args.has_flag("no-gen2")
                || explicit_gen2_prop.is_some();
            let use_v1 = if args.has_flag("v2") || args.has_flag("no-v2") {
                !args.bool_flag("v2")
            } else if args.has_flag("gen2") || args.has_flag("no-gen2") {
                !args.bool_flag("gen2")
            } else if let Some(ref prop) = explicit_gen2_prop {
                matches!(prop.to_ascii_lowercase().as_str(), "false" | "0" | "no")
            } else {
                false
            };
            let api_ver = if use_v1 { "v1" } else { v2_ver };
            let mut val = api_get(
                ctx,
                "cloudfunctions",
                FUNC_V2,
                &format!("{api_ver}/projects/{project}/locations/{loc}/functions/{name}"),
                &[("alt", "json")],
            )?;
            // Upstream `functions describe`: when neither v1 nor v2 was explicitly forced,
            // inspect v2 response's `environment` and re-fetch via v1 if it is a 1st-gen function.
            if !use_v1
                && !explicit_gen
                && val
                    .get("environment")
                    .and_then(|v| v.as_str())
                    .is_some_and(|env| env != "GEN_2")
                && let Ok(v1_val) = api_get(
                    ctx,
                    "cloudfunctions",
                    FUNC_V2,
                    &format!("v1/projects/{project}/locations/{loc}/functions/{name}"),
                    &[("alt", "json")],
                )
            {
                val = v1_val;
            }
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(CommandOutput::ok(format_single(&val, &opts))))
        }
        _ => Ok(None),
    }
}

fn parse_secret_resource_path_with_loc(
    ctx: &RuntimeContext,
    name: &str,
    loc_flag: Option<&str>,
) -> Result<(String, Option<String>)> {
    if name.starts_with("projects/") {
        let parts: Vec<&str> = name.split('/').collect();
        if parts.len() == 6
            && parts[0] == "projects"
            && parts[2] == "locations"
            && parts[4] == "secrets"
        {
            gcloud_http::validate_path_segment(parts[1], "project")?;
            if parts[3] != "global" {
                crate::validate_region_label(&ctx.command_dot_path, "location", parts[3])?;
            }
            crate::validate_resource_id(parts[5], "SECRET")?;
            let loc = parts[3].to_string();
            return Ok((
                format!(
                    "projects/{}/locations/{}/secrets/{}",
                    parts[1], parts[3], parts[5]
                ),
                if loc == "global" { None } else { Some(loc) },
            ));
        }
        if parts.len() == 4 && parts[0] == "projects" && parts[2] == "secrets" {
            gcloud_http::validate_path_segment(parts[1], "project")?;
            crate::validate_resource_id(parts[3], "SECRET")?;
            return Ok((format!("projects/{}/secrets/{}", parts[1], parts[3]), None));
        }
        return Err(GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "SECRET".into(),
            message: format!(
                "Invalid secret resource name [{name}]: expected projects/<project>/[locations/<loc>/]secrets/<secret> or a secret ID."
            ),
        });
    }
    let project = ctx.require_project()?;
    gcloud_http::validate_path_segment(&project, "project")?;
    crate::validate_resource_id(name, "SECRET")?;
    if let Some(loc) = loc_flag.filter(|l| !l.is_empty()) {
        let rep_loc = if loc != "global" {
            crate::validate_region_label(&ctx.command_dot_path, "--location", loc)?;
            Some(loc.to_string())
        } else {
            None
        };
        Ok((
            format!("projects/{project}/locations/{loc}/secrets/{name}"),
            rep_loc,
        ))
    } else {
        Ok((format!("projects/{project}/secrets/{name}"), None))
    }
}

fn parse_duration_secs(raw: &str) -> Option<i64> {
    gcloud_core::parse_duration_seconds(raw.trim(), "s")
        .ok()
        .filter(|s| s.is_finite() && *s >= 0.0 && *s <= (i64::MAX as f64))
        .map(|s| s.round() as i64)
}

fn parse_duration_to_proto_seconds_checked(
    ctx: &RuntimeContext,
    flag: &str,
    raw: &str,
) -> Result<String> {
    if let Some(secs) = parse_duration_secs(raw) {
        Ok(format!("{secs}s"))
    } else {
        Err(GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: flag.into(),
            message: format!("Failed to parse duration: '{raw}'."),
        })
    }
}

fn parse_duration_to_proto_seconds_bounded(
    ctx: &RuntimeContext,
    flag: &str,
    raw: &str,
    min_secs: i64,
    max_secs: i64,
    min_label: &str,
    max_label: &str,
) -> Result<String> {
    let secs = parse_duration_secs(raw).ok_or_else(|| GcloudError::InvalidArgument {
        command: ctx.command_dot_path.clone(),
        flag: flag.into(),
        message: format!("Failed to parse duration: '{raw}'."),
    })?;
    if secs < min_secs {
        return Err(GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: flag.into(),
            message: format!("value must be greater than or equal to {min_label}; received: {raw}"),
        });
    }
    if secs > max_secs {
        return Err(GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: flag.into(),
            message: format!("value must be less than or equal to {max_label}; received: {raw}"),
        });
    }
    Ok(format!("{secs}s"))
}

fn req_pos<'a>(ctx: &RuntimeContext, args: &'a ParsedCmdArgs, label: &str) -> Result<&'a str> {
    args.positionals
        .first()
        .map(|s| s.as_str())
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: label.into(),
            message: "Must be specified.".into(),
        })
}

fn full_resource(ctx: &RuntimeContext, prefix: &str, name: &str) -> Result<String> {
    let expected_coll = prefix.rsplit('/').next().unwrap_or("");
    if name.starts_with("projects/") {
        let parts: Vec<&str> = name.split('/').collect();
        if parts.len() != 4 || parts[0] != "projects" || parts[2] != expected_coll {
            return Err(GcloudError::InvalidArgument {
                command: ctx.command_dot_path.clone(),
                flag: "RESOURCE".into(),
                message: format!(
                    "Invalid resource name [{name}]: expected projects/<project>/{expected_coll}/<id>."
                ),
            });
        }
        gcloud_http::validate_path_segment(parts[1], "project")?;
        crate::validate_resource_id(parts[3], expected_coll)?;
        Ok(name.to_string())
    } else {
        for seg in prefix.split('/') {
            gcloud_http::validate_path_segment(seg, "resource prefix")?;
        }
        crate::validate_resource_id(name, expected_coll)?;
        Ok(format!("{prefix}/{name}"))
    }
}
