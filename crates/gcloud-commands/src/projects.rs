use crate::{
    CommandOutput, api_get, api_list_paginated, api_mutate, format_list_with_opts,
    make_display_options,
};
use gcloud_core::{GcloudError, Result, RuntimeContext};
use gcloud_declarative::ParsedCmdArgs;
use gcloud_format::format_single;
use serde_json::{Value, json};

const CRM_V1: &str = "https://cloudresourcemanager.googleapis.com/";

pub fn dispatch_projects(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    match sub {
        ["list"] => Ok(Some(projects_list(ctx)?)),
        ["describe"] => Ok(Some(projects_describe(ctx, args)?)),
        ["create"] => Ok(Some(projects_create(ctx, args)?)),
        ["delete"] => Ok(Some(projects_delete(ctx, args)?)),
        ["undelete"] => Ok(Some(projects_undelete(ctx, args)?)),
        ["get-iam-policy"] => Ok(Some(projects_get_iam_policy(ctx, args)?)),
        ["set-iam-policy"] => Ok(Some(projects_set_iam_policy(ctx, args)?)),
        ["add-iam-policy-binding"] => Ok(Some(projects_add_iam_policy_binding(ctx, args)?)),
        ["remove-iam-policy-binding"] => Ok(Some(projects_remove_iam_policy_binding(ctx, args)?)),
        _ => Ok(None),
    }
}

pub fn dispatch_organizations(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    match sub {
        ["list"] => Ok(Some(orgs_list(ctx)?)),
        ["describe"] => Ok(Some(orgs_describe(ctx, args)?)),
        _ => Ok(None),
    }
}

pub fn dispatch_resource_manager(
    ctx: &RuntimeContext,
    sub: &[&str],
    args: &ParsedCmdArgs,
) -> Result<Option<CommandOutput>> {
    match sub {
        ["folders", "list"] => Ok(Some(folders_list(ctx, args)?)),
        ["folders", "describe"] => Ok(Some(folders_describe(ctx, args)?)),
        ["liens", "list"] => Ok(Some(liens_list(ctx)?)),
        _ => Ok(None),
    }
}

/// Quote-aware tokenizer for CRM v1 `projects list --filter` inspection.
/// Returns `None` if quotes are unbalanced or a quoted string contains whitespace.
fn split_projects_filter_tokens(f: &str) -> Option<Vec<String>> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut in_double = false;
    let mut escaped = false;
    for ch in f.chars() {
        if in_double {
            if escaped {
                escaped = false;
                cur.push(ch);
            } else if ch == '\\' {
                escaped = true;
                cur.push(ch);
            } else if ch == '"' {
                in_double = false;
                cur.push(ch);
            } else {
                cur.push(ch);
            }
            continue;
        }
        if ch == '"' {
            in_double = true;
            cur.push(ch);
        } else if ch.is_whitespace() {
            if !cur.is_empty() {
                tokens.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(ch);
        }
    }
    if in_double {
        return None;
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    Some(tokens)
}

fn projects_list(ctx: &RuntimeContext) -> Result<CommandOutput> {
    // Python gcloud passes limit as pageSize when set (default 500) unless client-side filtering
    // is required, and pushes simple `=`/`:` filters to CRM v1 while keeping regex (`~`, `!~`),
    // `!=`, ordering (`<`, `>`), and quoted-whitespace filters client-side.
    let parsed_tokens = ctx
        .flags
        .filter
        .as_deref()
        .and_then(split_projects_filter_tokens);
    let user_mentions_lifecycle_lhs = parsed_tokens.as_ref().is_some_and(|toks| {
        toks.iter().any(|tok| {
            let t = tok
                .trim_matches(|c: char| matches!(c, '(' | ')'))
                .trim_start_matches('-');
            t.starts_with("lifecycleState=")
                || t.starts_with("lifecycleState:")
                || t.starts_with("lifecycleState!=")
                || t.starts_with("lifecycleState~")
                || t.starts_with("lifecycleState!~")
                || t == "lifecycleState"
        })
    });
    let push_filter_to_server = ctx.flags.filter.as_deref().is_some_and(|f| {
        let bare = f.trim_matches(|c: char| c.is_whitespace() || c == '(' || c == ')');
        let f_upper = f.to_ascii_uppercase();
        if bare.is_empty()
            || f.contains('\'')
            || f.contains('~')
            || f.contains("!=")
            || f.contains('<')
            || f.contains('>')
            || f.contains("=()")
            || f.contains(":()")
            || f_upper.starts_with("NOT ")
            || f_upper.contains(" NOT ")
            || f_upper.contains("(NOT ")
            || f.trim_start().starts_with('-')
            || f.contains(" -")
        {
            return false;
        }
        let Some(toks) = parsed_tokens.as_ref() else {
            return false;
        };
        if toks.is_empty() {
            return false;
        }
        // Only push filters whose every non-boolean token is a CRM v1 `key=val` or `key:val`
        // for supported field names (`id`, `projectId`, `name`, `lifecycleState`, `labels.*`, `parent.*`)
        // with no whitespace inside quoted values and no unspaced boolean junctions like `)AND(`.
        for tok in toks {
            let clean = tok.trim_matches(|c: char| c == '(' || c == ')');
            if matches!(clean, "AND" | "OR" | "") {
                continue;
            }
            if clean.eq_ignore_ascii_case("NOT")
                || tok.chars().any(|c| c.is_whitespace())
                || clean.contains('(')
                || clean.contains(')')
            {
                return false;
            }
            let Some((lhs, rhs)) = clean.split_once('=').or_else(|| clean.split_once(':')) else {
                // Bare global term without `=` or `:` -> keep client-side
                return false;
            };
            if lhs.contains('"') || rhs.is_empty() {
                return false;
            }
            let supported = matches!(lhs, "id" | "projectId" | "name" | "lifecycleState")
                || lhs.starts_with("labels.")
                || lhs.starts_with("parent.");
            if !supported {
                return false;
            }
        }
        true
    });
    // Match upstream Python `projects list`: always sends `pageSize=limit.min(500)` (default 500),
    // ignoring `--page-size` on the wire unless `--limit` is smaller without client-side filtering.
    let page_size = if ctx.flags.filter.is_some() && !push_filter_to_server {
        "500".to_string()
    } else {
        ctx.flags.limit.unwrap_or(500).min(500).to_string()
    };
    let server_filter: Option<String> = if push_filter_to_server {
        let toks = parsed_tokens.as_deref().unwrap_or(&[]);
        // Rewrite `projectId` ONLY when it is the field LHS (not inside RHS values!)
        let rewritten = toks
            .iter()
            .map(|tok| {
                let lead_parens = tok.chars().take_while(|&c| c == '(').count();
                let rest = &tok[lead_parens..];
                if let Some(after) = rest.strip_prefix("projectId=") {
                    format!("{}id={after}", &tok[..lead_parens])
                } else if let Some(after) = rest.strip_prefix("projectId:") {
                    format!("{}id:{after}", &tok[..lead_parens])
                } else {
                    tok.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
        if user_mentions_lifecycle_lhs {
            Some(rewritten)
        } else {
            Some(format!("lifecycleState:ACTIVE AND ({rewritten})"))
        }
    } else if user_mentions_lifecycle_lhs {
        None
    } else {
        Some("lifecycleState:ACTIVE".to_string())
    };
    let mut query: Vec<(&str, &str)> = vec![("alt", "json")];
    if let Some(ref sf) = server_filter {
        query.push(("filter", sf.as_str()));
    }
    query.push(("pageSize", page_size.as_str()));
    let mut items = if push_filter_to_server {
        crate::api_list_paginated_server_filtered(
            ctx,
            "cloudresourcemanager",
            CRM_V1,
            "v1/projects",
            &query,
            "projects",
            "pageToken",
        )?
    } else {
        api_list_paginated(
            ctx,
            "cloudresourcemanager",
            CRM_V1,
            "v1/projects",
            &query,
            "projects",
            "pageToken",
        )?
    };
    if ctx.flags.uri {
        let base = ctx.try_resolve_api_base_url("cloudresourcemanager", CRM_V1)?;
        let base_trim = base.trim_end_matches('/');
        for item in &mut items {
            if let Some(obj) = item.as_object_mut()
                && !obj.contains_key("selfLink")
                && !obj.contains_key("uri")
                && let Some(pid) = obj.get("projectId").and_then(|v| v.as_str())
            {
                obj.insert(
                    "uri".into(),
                    json!(format!("{base_trim}/v1/projects/{pid}")),
                );
            }
        }
    }
    let mut opts = make_display_options(
        ctx,
        "table(projectId:sort=1, name, projectNumber, tags.environment:label=ENVIRONMENT)",
    );
    if push_filter_to_server {
        opts.filter = None;
    }
    if !ctx.flags.sort_by.is_empty() {
        // When --sort-by is specified, remove default :sort=1 so --sort-by controls ordering
        opts.default_format =
            "table(projectId, name, projectNumber, tags.environment:label=ENVIRONMENT)".to_string();
    }
    Ok(format_list_with_opts(ctx, items, &opts))
}

fn projects_describe(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let project_id = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::MissingRequiredArg {
            command: ctx.command_dot_path.clone(),
            arg: "PROJECT_ID_OR_NUMBER".into(),
            usage: "Usage: gcloud projects describe PROJECT_ID_OR_NUMBER [optional flags]\n  optional flags may be  --help\n\nFor detailed information on this command and its flags, run:\n  gcloud projects describe --help".into(),
        })?;
    gcloud_http::validate_path_segment(project_id, "PROJECT_ID_OR_NUMBER")?;
    let val = api_get(
        ctx,
        "cloudresourcemanager",
        CRM_V1,
        &format!("v1/projects/{project_id}"),
        &[("alt", "json")],
    )?;
    let opts = make_display_options(ctx, "yaml");
    Ok(CommandOutput::ok(format_single(&val, &opts)))
}

fn projects_create(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    crate::reject_mutex_flags(
        ctx,
        &[
            ("--organization", args.flag("organization").is_some()),
            ("--folder", args.flag("folder").is_some()),
        ],
    )?;
    let generated_id: String;
    let (project_id, name): (&str, &str) = match (args.positionals.first(), args.flag("name")) {
        (Some(pid), Some(n)) => (pid.as_str(), n),
        (Some(pid), None) => (pid.as_str(), pid.as_str()),
        (None, Some(n)) => {
            let mut slug = String::new();
            let mut last_dash = false;
            for ch in n.chars() {
                if ch.is_ascii_alphanumeric() {
                    slug.push(ch.to_ascii_lowercase());
                    last_dash = false;
                } else if !last_dash && !slug.is_empty() {
                    slug.push('-');
                    last_dash = true;
                }
            }
            let slug = slug.trim_matches('-');
            let prefix = if slug.is_empty() || !slug.as_bytes()[0].is_ascii_lowercase() {
                format!("p-{}", &slug[..slug.len().min(18)])
            } else {
                slug[..slug.len().min(20)].to_string()
            };
            let prefix = prefix.trim_end_matches('-');
            let suffix = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.subsec_nanos() % 1_000_000)
                .unwrap_or(123456);
            generated_id = format!("{prefix}-{suffix:06}");
            (generated_id.as_str(), n)
        }
        (None, None) => {
            return Err(GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: "Missing required argument [PROJECT_ID]: an ID or a name must be provided for the new project".into(),
            });
        }
    };
    let mut body = serde_json::Map::new();
    body.insert("name".into(), json!(name));
    body.insert("projectId".into(), json!(project_id));
    if let Some(org) = args.flag("organization") {
        let org_id = org.trim_start_matches("organizations/");
        body.insert(
            "parent".into(),
            json!({"id": org_id, "type": "organization"}),
        );
    } else if let Some(folder) = args.flag("folder") {
        let folder_id = folder.trim_start_matches("folders/");
        body.insert("parent".into(), json!({"id": folder_id, "type": "folder"}));
    }
    if let Some(raw_labels) = args.flag("labels") {
        let pairs = crate::parse_dict_flag(ctx, "--labels", raw_labels)?;
        let mut lmap = serde_json::Map::new();
        for (k, v) in pairs {
            lmap.insert(k, json!(v));
        }
        if !lmap.is_empty() {
            body.insert("labels".into(), Value::Object(lmap));
        }
    }
    let mut val = api_mutate(
        ctx,
        "POST",
        "cloudresourcemanager",
        CRM_V1,
        "v1/projects",
        &[("alt", "json")],
        Some(&Value::Object(body)),
    )?;
    let op_name = val
        .get("name")
        .and_then(|n| n.as_str())
        .unwrap_or("")
        .to_string();
    let crm_base = ctx.try_resolve_api_base_url("cloudresourcemanager", CRM_V1)?;
    let proj_uri = format!(
        "{}/v1/projects/{project_id}",
        crm_base.trim_end_matches('/')
    );
    let mut stderr = String::new();
    if ctx.user_output_enabled() {
        stderr.push_str(&format!("Create in progress for [{proj_uri}].\n"));
    }
    if !args.bool_flag("async") {
        let done_op = crate::poll_lro(ctx, "cloudresourcemanager", CRM_V1, val, |op| {
            op.get("name")
                .and_then(|n| n.as_str())
                .filter(|s| !s.is_empty())
                .map(|n| format!("v1/{}", n.trim_start_matches('/')))
        })?;
        val = done_op.get("response").cloned().unwrap_or(done_op);
        if ctx.user_output_enabled() {
            stderr.push_str(&format!("Waiting for [{op_name}] to finish...\n.done.\n"));
        }
        // Enable `cloudapis.googleapis.com` by default unless `--no-enable-cloud-apis` is set
        let enable_cloud_apis =
            !args.has_flag("no-enable-cloud-apis") || args.bool_flag("enable-cloud-apis");
        if enable_cloud_apis {
            let su_base = "https://serviceusage.googleapis.com/";
            let enable_path =
                format!("v1/projects/{project_id}/services/cloudapis.googleapis.com:enable");
            let en_op = api_mutate(
                ctx,
                "POST",
                "serviceusage",
                su_base,
                &enable_path,
                &[("alt", "json")],
                Some(&json!({})),
            )?;
            let _ = crate::poll_lro(ctx, "serviceusage", su_base, en_op, |op| {
                op.get("name")
                    .and_then(|n| n.as_str())
                    .filter(|s| !s.is_empty())
                    .map(|n| format!("v1/{}", n.trim_start_matches('/')))
            })?;
        }
    }
    if args.bool_flag("set-as-default") {
        let _ = ctx.config.set_property("core", "project", project_id);
        if ctx.user_output_enabled() {
            stderr.push_str(&format!(
                "Updated property [core/project] to [{project_id}].\n"
            ));
        }
    }
    let stdout = if ctx.flags.format.is_some() {
        let opts = make_display_options(ctx, "none");
        format_single(&val, &opts)
    } else {
        String::new()
    };
    Ok(CommandOutput::with_stderr(stdout, stderr))
}

fn projects_delete(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let project_id = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "PROJECT_ID".into(),
            message: "Must be specified.".into(),
        })?;
    gcloud_http::validate_path_segment(project_id, "PROJECT_ID")?;
    let prompt_msg = format!("Your project will be deleted: [{project_id}]\n");
    if !crate::prompt_continue_bool(
        ctx,
        Some(&prompt_msg),
        "Do you want to continue",
        true,
        false,
    )? {
        return Ok(CommandOutput::with_stderr(String::new(), "\n".to_string()));
    }
    let _ = api_mutate(
        ctx,
        "DELETE",
        "cloudresourcemanager",
        CRM_V1,
        &format!("v1/projects/{project_id}"),
        &[("alt", "json")],
        None,
    )?;
    let crm_base = ctx.try_resolve_api_base_url("cloudresourcemanager", CRM_V1)?;
    let proj_uri = format!(
        "{}/v1/projects/{project_id}",
        crm_base.trim_end_matches('/')
    );
    let stderr = if ctx.user_output_enabled() {
        format!(
            "Deleted [{proj_uri}].\n\nYou can undo this operation for a limited period by running the command below.\n    $ gcloud projects undelete {project_id}\n\nSee https://cloud.google.com/resource-manager/docs/creating-managing-projects for information on shutting down projects.\n"
        )
    } else {
        String::new()
    };
    Ok(CommandOutput::with_stderr(String::new(), stderr))
}

fn projects_undelete(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let project_id = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "PROJECT_ID".into(),
            message: "Must be specified.".into(),
        })?;
    gcloud_http::validate_path_segment(project_id, "PROJECT_ID")?;
    let _ = api_mutate(
        ctx,
        "POST",
        "cloudresourcemanager",
        CRM_V1,
        &format!("v1/projects/{project_id}:undelete"),
        &[("alt", "json")],
        Some(&json!({})),
    )?;
    let crm_base = ctx.try_resolve_api_base_url("cloudresourcemanager", CRM_V1)?;
    let proj_uri = format!(
        "{}/v1/projects/{project_id}",
        crm_base.trim_end_matches('/')
    );
    let stderr = if ctx.user_output_enabled() {
        format!("Restored project [{proj_uri}].\n")
    } else {
        String::new()
    };
    Ok(CommandOutput::with_stderr(String::new(), stderr))
}

pub(crate) fn normalize_policy_etag(val: &mut Value) {
    // Python gcloud (apitools) encodes protobuf bytes fields like `etag` as URL-safe base64.
    if let Some(etag) = val.get("etag").and_then(|v| v.as_str()) {
        let url_safe = etag.replace('+', "-").replace('/', "_");
        val["etag"] = json!(url_safe);
    }
}

/// Parse `--condition='expression=...,title=...,description=...'` or `--condition-from-file=<path>`.
pub(crate) fn parse_iam_condition(
    ctx: &RuntimeContext,
    args: &ParsedCmdArgs,
) -> Result<Option<Value>> {
    if let Some(cond_file) = args.flag("condition-from-file") {
        let raw = if cond_file == "-" {
            use std::io::Read;
            let mut s = String::new();
            std::io::stdin()
                .read_to_string(&mut s)
                .map_err(|e| GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message: format!("Unable to read condition file [-]: {e}"),
                })?;
            s
        } else {
            std::fs::read_to_string(cond_file).map_err(|e| GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: format!("Unable to read condition file [{cond_file}]: {e}"),
            })?
        };
        if raw.trim().is_empty() {
            return Err(GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: format!("Condition file [{cond_file}] is empty."),
            });
        }
        let val: Value = serde_json::from_str(&raw)
            .or_else(|_| serde_yaml_ng::from_str(&raw))
            .map_err(|e| GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: format!("Failed to parse condition file [{cond_file}]: {e}"),
            })?;
        let Some(obj) = val.as_object() else {
            return Err(GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: format!(
                    "Condition file [{cond_file}] must contain a JSON or YAML object with 'expression' and 'title'."
                ),
            });
        };
        if !obj
            .get("expression")
            .is_some_and(|v| v.as_str().is_some_and(|s| !s.trim().is_empty()))
            || !obj
                .get("title")
                .is_some_and(|v| v.as_str().is_some_and(|s| !s.trim().is_empty()))
        {
            return Err(GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: format!(
                    "Condition file [{cond_file}] must specify non-empty 'expression' and 'title' fields."
                ),
            });
        }
        return Ok(Some(val));
    }
    let Some(raw) = args.flag("condition") else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
        return Ok(None);
    }
    // Support custom `^DELIM^` gcloud list/dict delimiter syntax as well as quote/paren-aware comma splitting
    let parts: Vec<String> = if let Some(rest) = trimmed.strip_prefix('^')
        && let Some(end) = rest.find('^')
        && end > 0
    {
        let delim = &rest[..end];
        let body = &rest[end + 1..];
        body.split(delim)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect()
    } else {
        let mut parts: Vec<String> = Vec::new();
        let mut cur = String::new();
        let mut in_single = false;
        let mut in_double = false;
        let mut paren_depth: usize = 0;
        let mut escape = false;
        for ch in trimmed.chars() {
            if escape {
                cur.push(ch);
                escape = false;
                continue;
            }
            if ch == '\\' && (in_single || in_double) {
                cur.push(ch);
                escape = true;
                continue;
            }
            match ch {
                '\'' if !in_double => {
                    in_single = !in_single;
                    cur.push(ch);
                }
                '"' if !in_single => {
                    in_double = !in_double;
                    cur.push(ch);
                }
                '(' if !in_single && !in_double => {
                    paren_depth += 1;
                    cur.push(ch);
                }
                ')' if !in_single && !in_double => {
                    paren_depth = paren_depth.saturating_sub(1);
                    cur.push(ch);
                }
                ',' if !in_single && !in_double && paren_depth == 0 => {
                    if !cur.trim().is_empty() {
                        parts.push(cur.trim().to_string());
                    }
                    cur.clear();
                }
                _ => cur.push(ch),
            }
        }
        if !cur.trim().is_empty() {
            parts.push(cur.trim().to_string());
        }
        parts
    };

    fn unquote_cond_val(v: &str) -> String {
        let t = v.trim();
        let quote = if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
            Some('"')
        } else if t.len() >= 2 && t.starts_with('\'') && t.ends_with('\'') {
            Some('\'')
        } else {
            None
        };
        let Some(q) = quote else {
            return t.to_string();
        };
        // Only strip outer quotes if the opening quote remains open all the way to the closing
        // quote at the very end (so CEL like `"projects/a" == x || y == "projects/b"` is preserved!)
        let inner = &t[1..t.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\'
                && let Some(nc) = chars.next()
            {
                if nc == q || nc == '\\' {
                    out.push(nc);
                } else {
                    out.push('\\');
                    out.push(nc);
                }
            } else if c == q {
                // Quote closed prematurely in the middle -> not a single outer-quoted scalar
                return t.to_string();
            } else {
                out.push(c);
            }
        }
        out
    }

    let mut cond_map = serde_json::Map::new();
    for part in parts {
        let Some((k, v)) = part.split_once('=') else {
            return Err(GcloudError::InvalidArgument {
                command: ctx.command_dot_path.clone(),
                flag: "--condition".into(),
                message: format!("Invalid condition key=value pair: [{part}]"),
            });
        };
        let key = k.trim();
        let val = unquote_cond_val(v);
        match key {
            "expression" | "title" | "description" => {
                cond_map.insert(key.to_string(), json!(val));
            }
            _ => {
                return Err(GcloudError::InvalidArgument {
                    command: ctx.command_dot_path.clone(),
                    flag: "--condition".into(),
                    message: format!(
                        "Unknown condition key [{key}]; valid keys are expression, title, description."
                    ),
                });
            }
        }
    }
    if !cond_map.contains_key("expression") || !cond_map.contains_key("title") {
        return Err(GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "--condition".into(),
            message: "Condition must specify both `expression` and `title`.".into(),
        });
    }
    Ok(Some(Value::Object(cond_map)))
}

fn conditions_equal(a: Option<&Value>, b: Option<&Value>) -> bool {
    let norm = |v: Option<&Value>| -> Option<(String, String, String)> {
        let obj = v?.as_object()?;
        if obj.is_empty() {
            return None;
        }
        Some((
            obj.get("expression")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string(),
            obj.get("title")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string(),
            obj.get("description")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string(),
        ))
    };
    norm(a) == norm(b)
}

/// Shared read-modify-write helper for `{resource}:getIamPolicy` -> `{resource}:setIamPolicy`
/// with automatic HTTP 409 ETag conflict retry (matching upstream `http_retry.RetryOnHttpStatus(409)`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn iam_modify_policy_binding(
    ctx: &RuntimeContext,
    api_name: &str,
    default_base: &str,
    get_path: &str,
    set_path: &str,
    resource_kind: &str,
    resource_id: &str,
    args: &ParsedCmdArgs,
    is_add: bool,
) -> Result<CommandOutput> {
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
    if args.has_flag("condition") && args.has_flag("condition-from-file") {
        return Err(GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "--condition / --condition-from-file".into(),
            message: "At most one of --condition | --condition-from-file may be specified.".into(),
        });
    }
    let remove_all = !is_add && args.bool_flag("all");
    if remove_all && (args.has_flag("condition") || args.has_flag("condition-from-file")) {
        return Err(GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "--all".into(),
            message: "At most one of --all | --condition | --condition-from-file may be specified."
                .into(),
        });
    }
    let condition = parse_iam_condition(ctx, args)?;
    if is_add
        && condition.is_some()
        && matches!(role, "roles/editor" | "roles/owner" | "roles/viewer")
    {
        return Err(GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: "Binding with a condition and a basic role is not allowed. Basic roles are `roles/editor`, `roles/owner`, and `roles/viewer`.".into(),
        });
    }

    let mut last_err = None;
    for attempt in 0..3 {
        let mut policy = if api_name == "iam" {
            api_mutate(
                ctx,
                "POST",
                api_name,
                default_base,
                get_path,
                &[("alt", "json"), ("options.requestedPolicyVersion", "3")],
                Some(&json!({})),
            )?
        } else {
            api_mutate(
                ctx,
                "POST",
                api_name,
                default_base,
                get_path,
                &[("alt", "json")],
                Some(&json!({"options": {"requestedPolicyVersion": 3}})),
            )?
        };

        let had_existing_conds = policy
            .get("bindings")
            .and_then(|b| b.as_array())
            .is_some_and(|arr| {
                arr.iter()
                    .any(|b| b.get("condition").is_some_and(|c| !c.is_null()))
            });
        // Upstream `iam_util.py:423-429, 639-648`: reject non-interactive mutations on policies
        // containing conditions unless `--condition` (incl. `None`), `--condition-from-file`, or
        // `--all` was explicitly specified.
        let cond_explicit = args.has_flag("condition") || args.has_flag("condition-from-file");
        if had_existing_conds && !cond_explicit && !remove_all {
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

        // Match Python apitools/iam_util: always send version 3 (matching requestedPolicyVersion=3)
        // and URL-safe base64 etag, and omit empty `bindings` array (proto3 omission).
        policy["version"] = json!(3);
        normalize_policy_etag(&mut policy);

        let bindings = policy
            .as_object_mut()
            .ok_or_else(|| GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: "Unexpected non-object IAM policy response.".into(),
            })?
            .entry("bindings".to_string())
            .or_insert_with(|| json!([]));
        if !bindings.is_array() {
            *bindings = json!([]);
        }
        let arr = bindings.as_array_mut().unwrap();

        if is_add {
            let mut found = false;
            for b in arr.iter_mut() {
                if b.get("role").and_then(|v| v.as_str()) == Some(role)
                    && conditions_equal(b.get("condition"), condition.as_ref())
                {
                    let members = b
                        .as_object_mut()
                        .unwrap()
                        .entry("members".to_string())
                        .or_insert_with(|| json!([]));
                    if let Some(marr) = members.as_array_mut()
                        && !marr.iter().any(|m| m.as_str() == Some(member))
                    {
                        marr.push(json!(member));
                    }
                    found = true;
                    break;
                }
            }
            if !found {
                let mut b_obj = serde_json::Map::new();
                b_obj.insert("role".into(), json!(role));
                b_obj.insert("members".into(), json!([member]));
                if let Some(ref c) = condition {
                    b_obj.insert("condition".into(), c.clone());
                }
                arr.push(Value::Object(b_obj));
            }
        } else {
            let mut removed_any = false;
            for b in arr.iter_mut() {
                if b.get("role").and_then(|v| v.as_str()) != Some(role) {
                    continue;
                }
                if !remove_all && !conditions_equal(b.get("condition"), condition.as_ref()) {
                    continue;
                }
                if let Some(marr) = b.get_mut("members").and_then(|m| m.as_array_mut()) {
                    let before = marr.len();
                    marr.retain(|m| m.as_str() != Some(member));
                    if marr.len() < before {
                        removed_any = true;
                    }
                }
            }
            arr.retain(|b| {
                b.get("members")
                    .and_then(|m| m.as_array())
                    .is_some_and(|a| !a.is_empty())
            });
            if !removed_any {
                return Err(GcloudError::CommandError {
                    command: ctx.command_dot_path.clone(),
                    message:
                        "Policy binding with the specified member, role, and condition not found!"
                            .to_string(),
                });
            }
        }

        if policy
            .get("bindings")
            .and_then(|b| b.as_array())
            .is_some_and(|a| a.is_empty())
            && let Some(obj) = policy.as_object_mut()
        {
            obj.remove("bindings");
        }

        match api_mutate(
            ctx,
            "POST",
            api_name,
            default_base,
            set_path,
            &[("alt", "json")],
            Some(&json!({"policy": policy})),
        ) {
            Ok(mut updated) => {
                normalize_policy_etag(&mut updated);
                let mut stderr = String::new();
                if is_add && condition.is_some() && !had_existing_conds {
                    stderr.push_str("WARNING: Adding binding with condition to a policy without condition will change the behavior of add-iam-policy-binding and remove-iam-policy-binding commands.\n");
                }
                if ctx.user_output_enabled() {
                    stderr.push_str(&format!(
                        "Updated IAM policy for {resource_kind} [{resource_id}].\n"
                    ));
                }
                let opts = make_display_options(ctx, "yaml");
                return Ok(CommandOutput::with_stderr(
                    format_single(&updated, &opts),
                    stderr,
                ));
            }
            Err(e) => {
                if attempt < 2
                    && matches!(
                        e,
                        GcloudError::HttpError {
                            status: 409 | 412,
                            ..
                        }
                    )
                {
                    last_err = Some(e);
                    continue;
                }
                return Err(e);
            }
        }
    }
    Err(last_err.unwrap())
}

pub(crate) fn iam_set_policy_from_file(
    ctx: &RuntimeContext,
    api_name: &str,
    default_base: &str,
    set_path: &str,
    resource_kind: &str,
    resource_id: &str,
    policy_file: &str,
) -> Result<CommandOutput> {
    let raw = if policy_file == "-" {
        use std::io::Read;
        let mut buf = String::new();
        std::io::stdin()
            .read_to_string(&mut buf)
            .map_err(|e| GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: format!("Unable to read policy from stdin: {e}"),
            })?;
        buf
    } else {
        std::fs::read_to_string(policy_file).map_err(|e| GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: format!("Unable to read policy file [{policy_file}]: {e}"),
        })?
    };
    if raw.trim().is_empty() {
        return Err(GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: format!("Policy file [{policy_file}] is empty."),
        });
    }
    let mut policy: Value = serde_json::from_str(&raw)
        .or_else(|_| serde_yaml_ng::from_str(&raw))
        .map_err(|e| GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: format!("Failed to parse policy file [{policy_file}]: {e}"),
        })?;
    if !policy.is_object() {
        return Err(GcloudError::CommandError {
            command: ctx.command_dot_path.clone(),
            message: format!("Policy file [{policy_file}] must contain a valid IAM policy object."),
        });
    }
    if let Some(etag_val) = policy.get("etag") {
        let valid_b64 = if let Some(s) = etag_val.as_str() {
            use base64::Engine;
            base64::engine::general_purpose::STANDARD.decode(s).is_ok()
                || base64::engine::general_purpose::URL_SAFE.decode(s).is_ok()
        } else {
            false
        };
        if !valid_b64 {
            return Err(GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: format!(
                    "The etag of policy file [{policy_file}] is not properly formatted. Invalid base64 encoding."
                ),
            });
        }
    } else {
        // Upstream `command_lib/iam/iam_util.py:780-786, 810-816`: prompt before overwriting
        // an existing IAM policy when `etag` is omitted from the policy file.
        crate::prompt_continue(
            ctx,
            "The specified policy does not contain an \"etag\" field identifying a specific version to replace. Changing a policy without an \"etag\" can overwrite concurrent policy changes.\n\nReplace existing policy",
            true,
            false,
        )?;
    }
    normalize_policy_etag(&mut policy);
    let has_version = policy.get("version").is_some();
    let has_audit_configs = policy.get("auditConfigs").is_some();
    if let Some(obj) = policy.as_object_mut() {
        if obj
            .get("bindings")
            .and_then(|v| v.as_array())
            .is_some_and(|a| a.is_empty())
        {
            obj.remove("bindings");
        }
        // Upstream `projects_api.py:248`: always set `policy.version = 3` (MAX_LIBRARY_IAM_SUPPORTED_VERSION)
        // in the request body even when input policy omitted `version` (while keeping `updateMask` based on input keys).
        if !has_version {
            obj.insert("version".into(), json!(3));
        }
    }
    let mut req_body = serde_json::Map::new();
    req_body.insert("policy".into(), policy);
    if api_name != "iam" {
        let mut mask_fields: Vec<&str> = vec!["bindings", "etag"];
        if has_audit_configs {
            mask_fields.push("auditConfigs");
        }
        if has_version {
            mask_fields.push("version");
        }
        req_body.insert("updateMask".into(), json!(mask_fields.join(",")));
    }
    let mut updated = api_mutate(
        ctx,
        "POST",
        api_name,
        default_base,
        set_path,
        &[("alt", "json")],
        Some(&Value::Object(req_body)),
    )?;
    normalize_policy_etag(&mut updated);
    let stderr = if ctx.user_output_enabled() {
        format!("Updated IAM policy for {resource_kind} [{resource_id}].\n")
    } else {
        String::new()
    };
    let opts = make_display_options(ctx, "yaml");
    Ok(CommandOutput::with_stderr(
        format_single(&updated, &opts),
        stderr,
    ))
}

fn projects_get_iam_policy(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let project_id = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "PROJECT_ID".into(),
            message: "Must be specified.".into(),
        })?;
    gcloud_http::validate_path_segment(project_id, "PROJECT_ID")?;
    let mut val = api_mutate(
        ctx,
        "POST",
        "cloudresourcemanager",
        CRM_V1,
        &format!("v1/projects/{project_id}:getIamPolicy"),
        &[("alt", "json")],
        Some(&json!({"options": {"requestedPolicyVersion": 3}})),
    )?;
    normalize_policy_etag(&mut val);
    let opts = make_display_options(ctx, "yaml");
    Ok(CommandOutput::ok(format_single(&val, &opts)))
}

fn projects_set_iam_policy(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let project_id = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "PROJECT_ID_OR_NUMBER".into(),
            message: "Must be specified.".into(),
        })?;
    gcloud_http::validate_path_segment(project_id, "PROJECT_ID_OR_NUMBER")?;
    let policy_file = args
        .positionals
        .get(1)
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "POLICY_FILE".into(),
            message: "Must be specified.".into(),
        })?;
    iam_set_policy_from_file(
        ctx,
        "cloudresourcemanager",
        CRM_V1,
        &format!("v1/projects/{project_id}:setIamPolicy"),
        "project",
        project_id,
        policy_file,
    )
}

fn projects_add_iam_policy_binding(
    ctx: &RuntimeContext,
    args: &ParsedCmdArgs,
) -> Result<CommandOutput> {
    let project_id = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "PROJECT_ID_OR_NUMBER".into(),
            message: "Must be specified.".into(),
        })?;
    gcloud_http::validate_path_segment(project_id, "PROJECT_ID_OR_NUMBER")?;
    iam_modify_policy_binding(
        ctx,
        "cloudresourcemanager",
        CRM_V1,
        &format!("v1/projects/{project_id}:getIamPolicy"),
        &format!("v1/projects/{project_id}:setIamPolicy"),
        "project",
        project_id,
        args,
        true,
    )
}

fn projects_remove_iam_policy_binding(
    ctx: &RuntimeContext,
    args: &ParsedCmdArgs,
) -> Result<CommandOutput> {
    let project_id = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "PROJECT_ID_OR_NUMBER".into(),
            message: "Must be specified.".into(),
        })?;
    gcloud_http::validate_path_segment(project_id, "PROJECT_ID_OR_NUMBER")?;
    iam_modify_policy_binding(
        ctx,
        "cloudresourcemanager",
        CRM_V1,
        &format!("v1/projects/{project_id}:getIamPolicy"),
        &format!("v1/projects/{project_id}:setIamPolicy"),
        "project",
        project_id,
        args,
        false,
    )
}

fn orgs_list(ctx: &RuntimeContext) -> Result<CommandOutput> {
    const MAX_LIST_PAGES: usize = 10_000;
    let can_stop_early =
        ctx.flags.filter.is_none() && ctx.flags.sort_by.is_empty() && ctx.flags.flatten.is_empty();
    let mut items = Vec::new();
    let mut page_token: Option<String> = None;
    let mut seen_tokens: std::collections::HashSet<String> = std::collections::HashSet::new();
    for _page in 0..MAX_LIST_PAGES {
        let mut body = serde_json::Map::new();
        if let Some(ps) = ctx.flags.page_size {
            body.insert("pageSize".into(), json!(ps));
        }
        if let Some(ref pt) = page_token {
            body.insert("pageToken".into(), json!(pt));
        }
        let val = api_mutate(
            ctx,
            "POST",
            "cloudresourcemanager",
            CRM_V1,
            "v1/organizations:search",
            &[("alt", "json")],
            Some(&Value::Object(body)),
        )?;
        if let Some(arr) = val.get("organizations").and_then(|v| v.as_array()) {
            items.extend(arr.iter().cloned());
        }
        if can_stop_early
            && let Some(lim) = ctx.flags.limit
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
    if ctx.flags.uri {
        let base = ctx.try_resolve_api_base_url("cloudresourcemanager", CRM_V1)?;
        let base_trim = base.trim_end_matches('/');
        for item in &mut items {
            if let Some(name) = item
                .get("name")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                && let Some(obj) = item.as_object_mut()
            {
                obj.insert(
                    "uri".into(),
                    json!(format!("{base_trim}/v1/{}", name.trim_start_matches('/'))),
                );
            }
        }
    }
    let opts = make_display_options(
        ctx,
        "table(displayName, name.segment():label=ID:align=right:sort=1, owner.directoryCustomerId:label=DIRECTORY_CUSTOMER_ID:align=right)",
    );
    Ok(format_list_with_opts(ctx, items, &opts))
}

fn orgs_describe(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let org_id = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "ID".into(),
            message: "Must be specified.".into(),
        })?;
    let raw_id = org_id.strip_prefix("organizations/").unwrap_or(org_id);
    let val = if !raw_id.is_empty() && raw_id.chars().all(|c| c.is_ascii_digit()) {
        crate::validate_resource_id(raw_id, "ORGANIZATION_ID")?;
        let path = format!("v1/organizations/{raw_id}");
        api_get(
            ctx,
            "cloudresourcemanager",
            CRM_V1,
            &path,
            &[("alt", "json")],
        )?
    } else {
        // Upstream `organizations describe` accepts a domain name (e.g. `example.com`)
        // and resolves it via `POST v1/organizations:search` with `filter: "domain:<domain>"`.
        let search_body = json!({ "filter": format!("domain:{raw_id}") });
        let resp = api_mutate(
            ctx,
            "POST",
            "cloudresourcemanager",
            CRM_V1,
            "v1/organizations:search",
            &[("alt", "json")],
            Some(&search_body),
        )?;
        let orgs = resp
            .get("organizations")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        if orgs.len() == 1 {
            orgs.into_iter().next().unwrap()
        } else if orgs.is_empty() {
            return Err(GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: format!("Organization [{raw_id}] not found."),
            });
        } else {
            return Err(GcloudError::CommandError {
                command: ctx.command_dot_path.clone(),
                message: format!("Multiple organizations found for [{raw_id}]."),
            });
        }
    };
    let opts = make_display_options(ctx, "yaml");
    Ok(CommandOutput::ok(format_single(&val, &opts)))
}

fn folders_list(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    crate::reject_mutex_flags(
        ctx,
        &[
            ("--organization", args.flag("organization").is_some()),
            ("--folder", args.flag("folder").is_some()),
        ],
    )?;
    let parent = if let Some(org) = args.flag("organization") {
        let org_id = org.trim_start_matches("organizations/");
        format!("organizations/{org_id}")
    } else if let Some(f) = args.flag("folder") {
        let f_id = f.trim_start_matches("folders/");
        format!("folders/{f_id}")
    } else {
        return Err(GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "--organization / --folder".into(),
            message: "Exactly one of (--folder | --organization) must be specified.".into(),
        });
    };
    let show_deleted = args.bool_flag("show-deleted");
    let ps_str = ctx.flags.page_size.map(|n| n.to_string());
    let mut q = vec![("alt", "json"), ("parent", parent.as_str())];
    if let Some(ref ps) = ps_str {
        q.push(("pageSize", ps.as_str()));
    }
    if show_deleted {
        q.push(("showDeleted", "True"));
    }
    let mut items = api_list_paginated(
        ctx,
        "cloudresourcemanager",
        CRM_V1,
        "v2/folders",
        &q,
        "folders",
        "pageToken",
    )?;
    if ctx.flags.uri {
        let base = ctx.try_resolve_api_base_url("cloudresourcemanager", CRM_V1)?;
        let base_trim = base.trim_end_matches('/');
        for item in &mut items {
            if let Some(name) = item
                .get("name")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                && let Some(obj) = item.as_object_mut()
            {
                obj.insert(
                    "uri".into(),
                    json!(format!("{base_trim}/v2/{}", name.trim_start_matches('/'))),
                );
            }
        }
    }
    let default_fmt = if show_deleted {
        "table(displayName, parent:label=PARENT_NAME, name.segment():label=ID:align=right:sort=1, lifecycleState:label=LIFECYCLE_STATE)"
    } else {
        "table(displayName, parent:label=PARENT_NAME, name.segment():label=ID:align=right:sort=1)"
    };
    let opts = make_display_options(ctx, default_fmt);
    Ok(format_list_with_opts(ctx, items, &opts))
}

fn folders_describe(ctx: &RuntimeContext, args: &ParsedCmdArgs) -> Result<CommandOutput> {
    let id = args
        .positionals
        .first()
        .ok_or_else(|| GcloudError::InvalidArgument {
            command: ctx.command_dot_path.clone(),
            flag: "FOLDER_ID".into(),
            message: "Must be specified.".into(),
        })?;
    let raw_id = id.strip_prefix("folders/").unwrap_or(id);
    crate::validate_resource_id(raw_id, "FOLDER_ID")?;
    let path = format!("v2/folders/{raw_id}");
    let val = api_get(
        ctx,
        "cloudresourcemanager",
        CRM_V1,
        &path,
        &[("alt", "json")],
    )?;
    let opts = make_display_options(ctx, "yaml");
    Ok(CommandOutput::ok(format_single(&val, &opts)))
}

fn liens_list(ctx: &RuntimeContext) -> Result<CommandOutput> {
    let project = ctx.require_project()?;
    let parent = format!("projects/{project}");
    let items = api_list_paginated(
        ctx,
        "cloudresourcemanager",
        CRM_V1,
        "v1/liens",
        &[("alt", "json"), ("parent", parent.as_str())],
        "liens",
        "pageToken",
    )?;
    let opts = make_display_options(ctx, "table(name.segment():label=NAME, origin, reason)");
    Ok(format_list_with_opts(ctx, items, &opts))
}
