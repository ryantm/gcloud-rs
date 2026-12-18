use crate::{
    CommandOutput, api_get, api_list_paginated, api_list_paginated_with_headers, api_mutate,
    format_list_output, format_list_with_opts, make_display_options,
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
            let region = args
                .flag("region")
                .map(|s| s.to_string())
                .or_else(|| ctx.config.get_property("run", "region", &ctx.flags))
                .unwrap_or_else(|| "-".to_string());
            let items = api_list_paginated(
                ctx,
                "run",
                RUN_V1,
                &format!("apis/serving.knative.dev/v1/namespaces/{project}/services"),
                &[("alt", "json")],
                "items",
                "continue",
            )?;
            let _ = region;
            let opts = make_display_options(
                ctx,
                "table(metadata.name:label=SERVICE, metadata.labels.cloud\\.googleapis\\.com/location:label=REGION, status.url:label=URL)",
            );
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        ["services", "describe"] => {
            let project = ctx.require_project()?;
            let name = req_pos(ctx, args, "SERVICE")?;
            let val = api_get(
                ctx,
                "run",
                RUN_V1,
                &format!("apis/serving.knative.dev/v1/namespaces/{project}/services/{name}"),
                &[("alt", "json")],
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(CommandOutput::ok(format_single(&val, &opts))))
        }
        ["jobs", "list"] => {
            let project = ctx.require_project()?;
            let region = args
                .flag("region")
                .map(|s| s.to_string())
                .or_else(|| ctx.config.get_property("run", "region", &ctx.flags))
                .unwrap_or_else(|| "-".to_string());
            let items = api_list_paginated(
                ctx,
                "run",
                RUN_V1,
                &format!("v2/projects/{project}/locations/{region}/jobs"),
                &[("alt", "json")],
                "jobs",
                "pageToken",
            )?;
            let opts = make_display_options(
                ctx,
                "table(name.basename():label=JOB, updateTime:label=UPDATED)",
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
    match sub {
        ["clusters", "list"] => {
            let project = ctx.require_project()?;
            let loc = args
                .flag("zone")
                .or_else(|| args.flag("region"))
                .or_else(|| args.flag("location"))
                .unwrap_or("-");
            let val = api_get(
                ctx,
                "container",
                CONTAINER_V1,
                &format!("v1/projects/{project}/locations/{loc}/clusters"),
                &[("alt", "json")],
            )?;
            let items = val
                .get("clusters")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            let opts = make_display_options(
                ctx,
                "table(name, zone:label=LOCATION, currentMasterVersion:label=MASTER_VERSION, endpoint:label=MASTER_IP, nodeConfig.machineType:label=MACHINE_TYPE, currentNodeVersion:label=NODE_VERSION, currentNodeCount:label=NUM_NODES, status, firstof(networkConfig.stackType, 'IPV4'):label=STACK_TYPE)",
            );
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        ["clusters", "describe"] => {
            let project = ctx.require_project()?;
            let name = req_pos(ctx, args, "NAME")?;
            let loc = args
                .flag("zone")
                .or_else(|| args.flag("region"))
                .or_else(|| args.flag("location"))
                .map(|s| s.to_string())
                .or_else(|| ctx.config.get_property("compute", "zone", &ctx.flags))
                .or_else(|| ctx.config.get_property("compute", "region", &ctx.flags))
                .unwrap_or_else(|| "-".to_string());
            let val = api_get(
                ctx,
                "container",
                CONTAINER_V1,
                &format!("v1/projects/{project}/locations/{loc}/clusters/{name}"),
                &[("alt", "json")],
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(CommandOutput::ok(format_single(&val, &opts))))
        }
        ["clusters", "get-credentials"] => {
            let project = ctx.require_project()?;
            let name = req_pos(ctx, args, "NAME")?;
            let loc = args
                .flag("zone")
                .or_else(|| args.flag("region"))
                .or_else(|| args.flag("location"))
                .map(|s| s.to_string())
                .or_else(|| ctx.config.get_property("compute", "zone", &ctx.flags))
                .or_else(|| ctx.config.get_property("compute", "region", &ctx.flags))
                .unwrap_or_else(|| "-".to_string());
            let val = api_get(
                ctx,
                "container",
                CONTAINER_V1,
                &format!("v1/projects/{project}/locations/{loc}/clusters/{name}"),
                &[("alt", "json")],
            )?;
            let endpoint = val
                .get("endpoint")
                .and_then(|v| v.as_str())
                .unwrap_or("127.0.0.1");
            let ca = val
                .get("masterAuth")
                .and_then(|m| m.get("clusterCaCertificate"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let ctx_name = format!("gke_{project}_{loc}_{name}");
            let kubeconfig_path = std::env::var("KUBECONFIG")
                .ok()
                .filter(|s| !s.is_empty())
                .map(std::path::PathBuf::from)
                .or_else(|| {
                    std::env::var("HOME")
                        .ok()
                        .map(|h| std::path::PathBuf::from(h).join(".kube").join("config"))
                })
                .unwrap_or_else(|| std::path::PathBuf::from(".kube/config"));
            if let Some(p) = kubeconfig_path.parent() {
                std::fs::create_dir_all(p)?;
            }
            let kube_yaml = format!(
                "apiVersion: v1\nkind: Config\ncurrent-context: {ctx_name}\nclusters:\n- name: {ctx_name}\n  cluster:\n    certificate-authority-data: {ca}\n    server: https://{endpoint}\ncontexts:\n- name: {ctx_name}\n  context:\n    cluster: {ctx_name}\n    user: {ctx_name}\nusers:\n- name: {ctx_name}\n  user:\n    exec:\n      apiVersion: client.authentication.k8s.io/v1beta1\n      command: gke-gcloud-auth-plugin\n      installHint: Install gke-gcloud-auth-plugin for use with kubectl\n      interactiveMode: IfAvailable\n      provideClusterInfo: true\n"
            );
            std::fs::write(&kubeconfig_path, kube_yaml)?;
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
            let project = ctx.require_project()?;
            let topic = req_pos(ctx, args, "TOPIC")?;
            let full = full_resource(&format!("projects/{project}/topics"), topic);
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
            let project = ctx.require_project()?;
            let topic = req_pos(ctx, args, "TOPIC")?;
            let full = full_resource(&format!("projects/{project}/topics"), topic);
            let val = api_mutate(
                ctx,
                "PUT",
                "pubsub",
                PUBSUB_V1,
                &format!("v1/{full}"),
                &[("alt", "json")],
                Some(&json!({"name": full})),
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(CommandOutput::ok(format_single(&val, &opts))))
        }
        ["topics", "delete"] => {
            let project = ctx.require_project()?;
            let topic = req_pos(ctx, args, "TOPIC")?;
            let full = full_resource(&format!("projects/{project}/topics"), topic);
            let _ = api_mutate(
                ctx,
                "DELETE",
                "pubsub",
                PUBSUB_V1,
                &format!("v1/{full}"),
                &[("alt", "json")],
                None,
            )?;
            Ok(Some(CommandOutput::with_stderr(
                String::new(),
                format!("Deleted topic [{full}].\n"),
            )))
        }
        ["topics", "publish"] => {
            let project = ctx.require_project()?;
            let topic = req_pos(ctx, args, "TOPIC")?;
            let full = full_resource(&format!("projects/{project}/topics"), topic);
            let msg = args.flag("message").unwrap_or("");
            let b64 = base64::engine::general_purpose::STANDARD.encode(msg.as_bytes());
            let val = api_mutate(
                ctx,
                "POST",
                "pubsub",
                PUBSUB_V1,
                &format!("v1/{full}:publish"),
                &[("alt", "json")],
                Some(&json!({"messages": [{"attributes": {}, "data": b64}]})),
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(CommandOutput::ok(format_single(&val, &opts))))
        }
        ["subscriptions", "list"] => {
            let project = ctx.require_project()?;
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
        _ => Ok(None),
    }
}

pub fn dispatch_secrets(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    match sub {
        ["list"] => {
            let project = ctx.require_project()?;
            let items = api_list_paginated(
                ctx,
                "secretmanager",
                SECRETS_V1,
                &format!("v1/projects/{project}/secrets"),
                &[("alt", "json"), ("pageSize", "100")],
                "secrets",
                "pageToken",
            )?;
            Ok(Some(format_list_output(
                ctx,
                items,
                "table(name.basename():label=NAME, createTime.date():label=CREATED, replication.automatic.yesno(yes=automatic, no=user-managed):label=REPLICATION_POLICY, firstof(replication.userManaged.replicas.location, '-'):label=LOCATIONS)",
            )))
        }
        ["describe"] => {
            let project = ctx.require_project()?;
            let name = req_pos(ctx, args, "SECRET")?;
            let val = api_get(
                ctx,
                "secretmanager",
                SECRETS_V1,
                &format!("v1/projects/{project}/secrets/{name}"),
                &[("alt", "json")],
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(CommandOutput::ok(format_single(&val, &opts))))
        }
        ["versions", "list"] => {
            let project = ctx.require_project()?;
            let secret = req_pos(ctx, args, "SECRET")?;
            let items = api_list_paginated(
                ctx,
                "secretmanager",
                SECRETS_V1,
                &format!("v1/projects/{project}/secrets/{secret}/versions"),
                &[("alt", "json"), ("pageSize", "0")],
                "versions",
                "pageToken",
            )?;
            let opts = make_display_options(
                ctx,
                "table(name.basename():label=NAME, state.lower():label=STATE, createTime.date():label=CREATED, firstof(destroyTime, '-'):label=DESTROYED)",
            );
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        ["versions", "access"] => {
            let project = ctx.require_project()?;
            let ver = req_pos(ctx, args, "VERSION")?;
            let secret = args
                .flag("secret")
                .ok_or_else(|| GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: "--secret".into(),
                    message: "Must be specified.".into(),
                })?;
            let val = api_get(
                ctx,
                "secretmanager",
                SECRETS_V1,
                &format!("v1/projects/{project}/secrets/{secret}/versions/{ver}:access"),
                &[("alt", "json")],
            )?;
            if ctx.flags.format.is_some() {
                let opts = make_display_options(ctx, "yaml");
                return Ok(Some(CommandOutput::ok(format_single(&val, &opts))));
            }
            let b64 = val
                .get("payload")
                .and_then(|p| p.get("data"))
                .and_then(|d| d.as_str())
                .unwrap_or("");
            let decoded = base64::engine::general_purpose::STANDARD
                .decode(b64)
                .unwrap_or_default();
            Ok(Some(CommandOutput::ok(
                String::from_utf8_lossy(&decoded).into_owned(),
            )))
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
            let project = ctx.require_project()?;
            let filter = args.positionals.first().map(|s| s.as_str()).unwrap_or("");
            let page_size = ctx.flags.limit.unwrap_or(50);
            let mut body = serde_json::Map::new();
            body.insert("orderBy".into(), json!("timestamp desc"));
            body.insert("pageSize".into(), json!(page_size));
            body.insert(
                "resourceNames".into(),
                json!([format!("projects/{project}")]),
            );
            if !filter.is_empty() {
                body.insert("filter".into(), json!(filter));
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
            let items = val
                .get("entries")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        ["sinks", "list"] => {
            let project = ctx.require_project()?;
            let items = api_list_paginated(
                ctx,
                "logging",
                LOGGING_V2,
                &format!("v2/projects/{project}/sinks"),
                &[("alt", "json")],
                "sinks",
                "pageToken",
            )?;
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
    match sub {
        ["managed-zones", "list"] => {
            let project = ctx.require_project()?;
            let items = api_list_paginated(
                ctx,
                "dns",
                DNS_V1,
                &format!("dns/v1/projects/{project}/managedZones"),
                &[("alt", "json"), ("maxResults", "100")],
                "managedZones",
                "pageToken",
            )?;
            let opts = make_display_options(ctx, "table(name, dnsName, description, visibility)");
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        ["managed-zones", "describe"] => {
            let project = ctx.require_project()?;
            let zone = req_pos(ctx, args, "ZONE_NAME")?;
            let val = api_get(
                ctx,
                "dns",
                DNS_V1,
                &format!("dns/v1/projects/{project}/managedZones/{zone}"),
                &[("alt", "json")],
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(CommandOutput::ok(format_single(&val, &opts))))
        }
        ["record-sets", "list"] => {
            let project = ctx.require_project()?;
            let zone = args
                .flag("zone")
                .ok_or_else(|| GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: "--zone".into(),
                    message: "Must be specified.".into(),
                })?;
            let items = api_list_paginated(
                ctx,
                "dns",
                DNS_V1,
                &format!("dns/v1/projects/{project}/managedZones/{zone}/rrsets"),
                &[("alt", "json")],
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
            let project = ctx.require_project()?;
            let loc = args
                .flag("location")
                .ok_or_else(|| GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: "--location".into(),
                    message: "Must be specified.".into(),
                })?;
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
            let project = ctx.require_project()?;
            let loc = args
                .flag("location")
                .ok_or_else(|| GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: "--location".into(),
                    message: "Must be specified.".into(),
                })?;
            let kr = args
                .flag("keyring")
                .ok_or_else(|| GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: "--keyring".into(),
                    message: "Must be specified.".into(),
                })?;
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
            let items = api_list_paginated_with_headers(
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
            let opts = make_display_options(
                ctx,
                "table(name, databaseVersion:label=DATABASE_VERSION, region:label=LOCATION, settings.tier:label=TIER, ipAddresses[0].ipAddress:label=PRIMARY_ADDRESS, firstof(ipAddresses[1].ipAddress, '-'):label=PRIVATE_ADDRESS, state:label=STATUS)",
            );
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        ["instances", "describe"] => {
            let project = ctx.require_project()?;
            let inst = req_pos(ctx, args, "INSTANCE")?;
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
            let project = ctx.require_project()?;
            let inst = args
                .flag("instance")
                .ok_or_else(|| GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: "--instance".into(),
                    message: "Must be specified.".into(),
                })?;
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
            let raw = api_list_paginated(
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
            let explicit_loc = args
                .flag("location")
                .map(|s| s.to_string())
                .or_else(|| ctx.config.get_property("artifacts", "location", &ctx.flags));

            let (items, stderr) = match explicit_loc.as_deref() {
                Some(loc) if !loc.is_empty() && loc != "all" => {
                    let list = api_list_paginated(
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
                    // Discover all locations first and fan out in parallel (matches Python gcloud)
                    let locs_raw = api_list_paginated(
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
                    let mut all_repos: Vec<serde_json::Value> = Vec::new();
                    let results: Vec<Result<Vec<serde_json::Value>>> = std::thread::scope(|s| {
                        let handles: Vec<_> = loc_ids
                            .iter()
                            .map(|loc| {
                                let proj_ref = project.as_str();
                                s.spawn(move || {
                                    api_list_paginated(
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
                            .map(|h| h.join().unwrap_or_else(|_| Ok(Vec::new())))
                            .collect()
                    });
                    for mut chunk in results.into_iter().flatten() {
                        all_repos.append(&mut chunk);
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
                "table(name.basename():label=REPOSITORY, format, mode, description, name.segment(3):label=LOCATION, labels, firstof(kmsKeyName, 'Google-managed key'):label=ENCRYPTION, createTime.date():label=CREATE_TIME, updateTime:label=UPDATE_TIME, firstof(sizeBytes, '0'):label=SIZE (MB))",
            );
            let mut stdout = format_list(items, &opts);
            if ctx.flags.format.is_none() && !stdout.is_empty() {
                let first_line_len = stdout.lines().next().map(|l| l.len()).unwrap_or(0);
                let title = "ARTIFACT_REGISTRY";
                let pad = first_line_len.saturating_sub(title.len()) / 2;
                stdout = format!("{}{title}\n{stdout}", " ".repeat(pad));
            }
            let mut final_stderr = stderr;
            if stdout.is_empty() && ctx.flags.format.is_none() && ctx.user_output_enabled() {
                final_stderr.push_str("Listed 0 items.\n");
            }
            Ok(Some(CommandOutput::with_stderr(stdout, final_stderr)))
        }
        ["repositories", "describe"] => {
            let project = ctx.require_project()?;
            let repo = req_pos(ctx, args, "REPOSITORY")?;
            let loc = args
                .flag("location")
                .map(|s| s.to_string())
                .or_else(|| ctx.config.get_property("artifacts", "location", &ctx.flags))
                .ok_or_else(|| GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: "--location".into(),
                    message: "Must be specified.".into(),
                })?;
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
            let region = args.flag("region").unwrap_or("global");
            let items = api_list_paginated(
                ctx,
                "cloudbuild",
                BUILD_V1,
                &format!("v1/projects/{project}/locations/{region}/builds"),
                &[("alt", "json"), ("pageSize", "20")],
                "builds",
                "pageToken",
            )?;
            let opts = make_display_options(
                ctx,
                "table(id, createTime.iso():label=CREATE_TIME, firstof(duration, '-'):label=DURATION, firstof(source, '-'):label=SOURCE, firstof(images, '-'):label=IMAGES, status)",
            );
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        ["describe"] => {
            let project = ctx.require_project()?;
            let region = args.flag("region").unwrap_or("global");
            let id = req_pos(ctx, args, "BUILD")?;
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
            let loc = args.flag("region").unwrap_or("-");
            let items = api_list_paginated(
                ctx,
                "cloudfunctions",
                FUNC_V2,
                &format!("v2/projects/{project}/locations/{loc}/functions"),
                &[("alt", "json")],
                "functions",
                "pageToken",
            )?;
            let opts = make_display_options(
                ctx,
                "table(name.basename():label=NAME, state:label=STATE, environment:label=ENVIRONMENT)",
            );
            Ok(Some(format_list_with_opts(ctx, items, &opts)))
        }
        ["describe"] => {
            let project = ctx.require_project()?;
            let name = req_pos(ctx, args, "NAME")?;
            let loc = args.flag("region").unwrap_or("us-central1");
            let val = api_get(
                ctx,
                "cloudfunctions",
                FUNC_V2,
                &format!("v2/projects/{project}/locations/{loc}/functions/{name}"),
                &[("alt", "json")],
            )?;
            let opts = make_display_options(ctx, "yaml");
            Ok(Some(CommandOutput::ok(format_single(&val, &opts))))
        }
        _ => Ok(None),
    }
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

fn full_resource(prefix: &str, name: &str) -> String {
    if name.starts_with("projects/") {
        name.to_string()
    } else {
        format!("{prefix}/{name}")
    }
}
