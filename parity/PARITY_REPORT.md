# gcloud-rs Byte-for-Byte Parity & Benchmark Report

- **Upstream Google Cloud SDK**: `594.0.0` (`python/3.14.10`)
- **Parity Pass Rate**: **381/381** (100.0%)
- **Wire Byte-for-Byte Exact**: **187/187**
- **Speedup vs Python gcloud**: **median 107.7x** (mean 155.2x, max 589.5x; median Python `416.71ms` vs Rust `3.59ms`)

| Suite / Case | Command | Wire Parity | Output Parity | Python (ms) | Rust (ms) | Speedup |
|---|---|---|---|---:|---:|---:|
| `config/set_project` | `gcloud config set project demo-proj` | local | EXACT | 409.06 | 4.83 | **84.8x** |
| `config/get_value_project` | `gcloud config get-value project` | local | EXACT | 345.85 | 1.61 | **214.1x** |
| `config/get_project` | `gcloud config get core/project` | local | EXACT | 354.71 | 1.66 | **214.1x** |
| `config/get_value_unset` | `gcloud config get-value compute/zone` | local | EXACT | 346.63 | 1.62 | **214.2x** |
| `config/unset_project` | `gcloud config unset project` | local | EXACT | 350.16 | 3.69 | **94.9x** |
| `config/list_properties` | `gcloud config list` | local | EXACT | 400.79 | 1.59 | **251.9x** |
| `config/list_properties_json` | `gcloud config list --format=json` | local | EXACT | 394.87 | 1.74 | **226.8x** |
| `config/configurations_list` | `gcloud config configurations list` | local | EXACT | 377.48 | 1.64 | **230.6x** |
| `config/configurations_create` | `gcloud config configurations create staging` | local | EXACT | 447.25 | 2.78 | **160.8x** |
| `config/configurations_create_no_activate` | `gcloud config configurations create staging --no-activate` | local | EXACT | 389.64 | 2.36 | **165.0x** |
| `auth/print_access_token_from_file` | `gcloud auth print-access-token` | local | EXACT | 426.89 | 1.58 | **269.7x** |
| `auth/auth_list_empty` | `gcloud auth list` | local | EXACT | 370.18 | 1.76 | **209.7x** |
| `projects/list_default_table` | `gcloud projects list` | EXACT (1 req) | EXACT | 441.10 | 5.05 | **87.3x** |
| `projects/list_json` | `gcloud projects list --format=json` | EXACT (1 req) | EXACT | 429.69 | 5.22 | **82.3x** |
| `projects/list_value_projection` | `gcloud projects list --format=value(projectId,projectNumber)` | EXACT (1 req) | EXACT | 442.24 | 5.49 | **80.6x** |
| `projects/list_filter` | `gcloud projects list --filter=projectId=demo-proj` | EXACT (1 req) | EXACT | 453.54 | 4.78 | **94.9x** |
| `projects/list_sort_and_limit` | `gcloud projects list --sort-by=~projectId --limit=2` | EXACT (1 req) | EXACT | 421.45 | 5.09 | **82.7x** |
| `projects/list_paginated` | `gcloud projects list --page-size=2` | EXACT (1 req) | EXACT | 435.89 | 5.15 | **84.6x** |
| `projects/describe_project` | `gcloud projects describe demo-proj` | EXACT (1 req) | EXACT | 423.66 | 6.14 | **69.0x** |
| `projects/describe_project_json` | `gcloud projects describe demo-proj --format=json` | EXACT (1 req) | EXACT | 430.00 | 4.85 | **88.6x** |
| `projects/get_iam_policy` | `gcloud projects get-iam-policy demo-proj` | EXACT (1 req) | EXACT | 472.43 | 6.33 | **74.6x** |
| `projects/organizations_list` | `gcloud organizations list` | EXACT (1 req) | EXACT | 460.80 | 5.55 | **83.0x** |
| `projects/organizations_describe` | `gcloud organizations describe 111222333444` | EXACT (1 req) | EXACT | 431.80 | 7.74 | **55.8x** |
| `projects/folders_list` | `gcloud resource-manager folders list --organization=111222333444` | EXACT (1 req) | EXACT | 425.36 | 5.40 | **78.8x** |
| `projects/folders_describe` | `gcloud resource-manager folders describe 444555666` | EXACT (1 req) | EXACT | 419.61 | 6.17 | **68.0x** |
| `compute/instances_list` | `gcloud compute instances list` | EXACT (1 req) | EXACT | 658.87 | 8.69 | **75.9x** |
| `compute/instances_list_zonal` | `gcloud compute instances list --zones=us-central1-a` | EXACT (1 req) | EXACT | 599.12 | 8.24 | **72.7x** |
| `compute/instances_describe` | `gcloud compute instances describe web-1 --zone=us-central1-a` | EXACT (1 req) | EXACT | 602.92 | 8.93 | **67.6x** |
| `compute/zones_list` | `gcloud compute zones list` | EXACT (1 req) | EXACT | 642.48 | 6.71 | **95.8x** |
| `compute/zones_describe` | `gcloud compute zones describe us-central1-a` | EXACT (1 req) | EXACT | 587.30 | 8.80 | **66.7x** |
| `compute/regions_list` | `gcloud compute regions list` | EXACT (1 req) | EXACT | 646.23 | 6.83 | **94.7x** |
| `compute/networks_list` | `gcloud compute networks list` | EXACT (1 req) | EXACT | 649.20 | 8.35 | **77.7x** |
| `compute/networks_describe` | `gcloud compute networks describe default` | EXACT (1 req) | EXACT | 619.94 | 8.41 | **73.7x** |
| `compute/firewall_rules_describe` | `gcloud compute firewall-rules describe default-allow-ssh` | EXACT (1 req) | EXACT | 604.30 | 9.33 | **64.8x** |
| `compute/project_info_describe` | `gcloud compute project-info describe` | EXACT (1 req) | EXACT | 602.83 | 8.37 | **72.0x** |
| `iam_services_billing/iam_sa_list` | `gcloud iam service-accounts list` | EXACT (1 req) | EXACT | 423.78 | 5.65 | **75.0x** |
| `iam_services_billing/iam_sa_describe` | `gcloud iam service-accounts describe runner@demo-proj.iam.gserviceaccount.com` | EXACT (1 req) | EXACT | 424.93 | 6.58 | **64.6x** |
| `iam_services_billing/iam_sa_keys_list` | `gcloud iam service-accounts keys list --iam-account=runner@demo-proj.iam.gserviceaccount.com` | EXACT (1 req) | EXACT | 444.67 | 6.13 | **72.5x** |
| `iam_services_billing/iam_roles_describe` | `gcloud iam roles describe roles/viewer` | EXACT (1 req) | EXACT | 418.98 | 6.96 | **60.2x** |
| `iam_services_billing/services_list` | `gcloud services list` | EXACT (1 req) | EXACT | 419.80 | 5.26 | **79.9x** |
| `iam_services_billing/billing_accounts_list` | `gcloud billing accounts list` | EXACT (1 req) | EXACT | 414.67 | 5.59 | **74.2x** |
| `iam_services_billing/billing_accounts_describe` | `gcloud billing accounts describe 012345-6789AB-CDEF01` | EXACT (1 req) | EXACT | 408.00 | 5.96 | **68.4x** |
| `iam_services_billing/billing_projects_describe` | `gcloud billing projects describe demo-proj` | EXACT (1 req) | EXACT | 419.27 | 5.10 | **82.2x** |
| `cloud_services/pubsub_topics_list` | `gcloud pubsub topics list` | EXACT (1 req) | EXACT | 431.80 | 6.09 | **70.9x** |
| `cloud_services/pubsub_topics_describe` | `gcloud pubsub topics describe events` | EXACT (1 req) | EXACT | 439.25 | 6.83 | **64.3x** |
| `cloud_services/pubsub_subscriptions_list` | `gcloud pubsub subscriptions list` | EXACT (1 req) | EXACT | 444.25 | 6.43 | **69.0x** |
| `cloud_services/secrets_list` | `gcloud secrets list` | EXACT (1 req) | EXACT | 430.27 | 5.05 | **85.3x** |
| `cloud_services/secrets_describe` | `gcloud secrets describe db-password` | EXACT (1 req) | EXACT | 430.35 | 6.08 | **70.8x** |
| `cloud_services/secrets_versions_list` | `gcloud secrets versions list db-password` | EXACT (1 req) | EXACT | 435.50 | 5.12 | **85.1x** |
| `cloud_services/secrets_versions_access` | `gcloud secrets versions access 1 --secret=db-password` | EXACT (1 req) | EXACT | 415.93 | 5.07 | **82.0x** |
| `cloud_services/dns_zones_list` | `gcloud dns managed-zones list` | EXACT (1 req) | EXACT | 427.45 | 5.48 | **78.0x** |
| `cloud_services/dns_zones_describe` | `gcloud dns managed-zones describe example-zone` | EXACT (1 req) | EXACT | 411.14 | 5.95 | **69.1x** |
| `cloud_services/kms_keyrings_list` | `gcloud kms keyrings list --location=global` | EXACT (1 req) | EXACT | 422.98 | 5.09 | **83.2x** |
| `cloud_services/kms_keys_list` | `gcloud kms keys list --location=global --keyring=prod-ring` | EXACT (1 req) | EXACT | 430.90 | 5.35 | **80.5x** |
| `cloud_services/sql_instances_list` | `gcloud sql instances list` | EXACT (1 req) | EXACT | 426.38 | 5.59 | **76.3x** |
| `cloud_services/sql_instances_describe` | `gcloud sql instances describe prod-pg` | EXACT (1 req) | EXACT | 432.76 | 6.75 | **64.1x** |
| `cloud_services/sql_databases_list` | `gcloud sql databases list --instance=prod-pg` | EXACT (1 req) | EXACT | 435.55 | 5.46 | **79.8x** |
| `cloud_services/artifacts_repos_list` | `gcloud artifacts repositories list --location=us-central1` | EXACT (1 req) | EXACT | 518.20 | 5.42 | **95.5x** |
| `cloud_services/builds_list` | `gcloud builds list` | EXACT (1 req) | EXACT | 509.81 | 5.19 | **98.2x** |
| `cloud_services/builds_describe` | `gcloud builds describe b-1001` | EXACT (1 req) | EXACT | 516.68 | 6.11 | **84.5x** |
| `cloud_services/container_clusters_list` | `gcloud container clusters list` | EXACT (1 req) | EXACT | 621.79 | 6.27 | **99.1x** |
| `cloud_services/container_clusters_describe` | `gcloud container clusters describe prod-cluster --region=us-central1` | EXACT (1 req) | EXACT | 602.39 | 7.61 | **79.1x** |
| `cloud_services/logging_logs_list` | `gcloud logging logs list` | EXACT (1 req) | EXACT | 416.71 | 5.02 | **83.0x** |
| `cloud_services/logging_sinks_list` | `gcloud logging sinks list` | EXACT (1 req) | EXACT | 437.44 | 5.08 | **86.1x** |
| `mutations_formats_errors/format_csv` | `gcloud projects list --format=csv(projectId,name)` | EXACT (1 req) | EXACT | 422.14 | 5.10 | **82.7x** |
| `mutations_formats_errors/format_yaml` | `gcloud projects list --format=yaml` | EXACT (1 req) | EXACT | 445.83 | 7.86 | **56.7x** |
| `mutations_formats_errors/format_none` | `gcloud projects list --format=none` | EXACT (1 req) | EXACT | 435.52 | 5.77 | **75.4x** |
| `mutations_formats_errors/compute_zones_uri` | `gcloud compute zones list --uri` | EXACT (1 req) | EXACT | 598.53 | 10.55 | **56.7x** |
| `mutations_formats_errors/compute_instances_filter_running` | `gcloud compute instances list --filter=status=RUNNING` | EXACT (1 req) | EXACT | 607.79 | 9.95 | **61.1x** |
| `mutations_formats_errors/compute_networks_json` | `gcloud compute networks list --format=json` | EXACT (1 req) | EXACT | 662.36 | 6.31 | **104.9x** |
| `mutations_formats_errors/pubsub_topics_create` | `gcloud pubsub topics create new-topic` | EXACT (1 req) | EXACT | 492.55 | 6.21 | **79.3x** |
| `mutations_formats_errors/pubsub_topics_delete` | `gcloud pubsub topics delete events` | EXACT (1 req) | EXACT | 428.93 | 5.50 | **78.0x** |
| `mutations_formats_errors/pubsub_topics_publish` | `gcloud pubsub topics publish events --message=hello-rust` | EXACT (1 req) | EXACT | 470.53 | 6.39 | **73.6x** |
| `mutations_formats_errors/iam_sa_create` | `gcloud iam service-accounts create ci-bot --display-name=CI Bot` | EXACT (1 req) | EXACT | 419.19 | 5.45 | **76.9x** |
| `mutations_formats_errors/iam_sa_delete` | `gcloud iam service-accounts delete runner@demo-proj.iam.gserviceaccount.com --quiet` | EXACT (1 req) | EXACT | 420.49 | 7.87 | **53.4x** |
| `mutations_formats_errors/projects_delete_quiet` | `gcloud projects delete beta-proj --quiet` | EXACT (1 req) | EXACT | 458.02 | 5.08 | **90.1x** |
| `mutations_formats_errors/projects_undelete` | `gcloud projects undelete demo-proj` | EXACT (1 req) | EXACT | 426.23 | 5.84 | **72.9x** |
| `mutations_formats_errors/error_404_project_not_found` | `gcloud projects describe does-not-exist-proj` | EXACT (1 req) | EXACT | 387.49 | 5.10 | **75.9x** |
| `declarative_yaml/workflows_list_declarative` | `gcloud workflows list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 414.86 | 5.24 | **79.2x** |
| `declarative_yaml/workflows_describe_declarative` | `gcloud workflows describe my-wf --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 434.74 | 5.33 | **81.5x** |
| `declarative_yaml/active_directory_domains_list_declarative` | `gcloud active-directory domains list --format=json` | EXACT (1 req) | EXACT | 408.53 | 5.57 | **73.3x** |
| `data_services/spanner_instances_list` | `gcloud spanner instances list --format=json` | EXACT (1 req) | EXACT | 458.46 | 5.76 | **79.6x** |
| `data_services/spanner_instances_describe` | `gcloud spanner instances describe prod-spanner` | EXACT (1 req) | EXACT | 444.21 | 6.49 | **68.5x** |
| `data_services/spanner_databases_list` | `gcloud spanner databases list --instance=prod-spanner --format=json` | EXACT (1 req) | EXACT | 444.56 | 4.99 | **89.2x** |
| `data_services/spanner_databases_describe` | `gcloud spanner databases describe orders --instance=prod-spanner` | EXACT (1 req) | EXACT | 444.61 | 6.65 | **66.9x** |
| `data_services/bigtable_instances_list` | `gcloud bigtable instances list --format=json` | EXACT (1 req) | EXACT | 432.93 | 5.46 | **79.3x** |
| `data_services/bigtable_instances_describe` | `gcloud bigtable instances describe bt-prod` | EXACT (1 req) | EXACT | 423.27 | 6.36 | **66.5x** |
| `data_services/bigtable_clusters_list` | `gcloud bigtable clusters list --format=json` | EXACT (1 req) | EXACT | 438.72 | 5.52 | **79.5x** |
| `data_services/firestore_databases_list` | `gcloud firestore databases list --format=json` | EXACT (1 req) | EXACT | 425.16 | 4.66 | **91.3x** |
| `data_services/firestore_databases_describe` | `gcloud firestore databases describe --database=(default)` | EXACT (1 req) | EXACT | 428.05 | 6.65 | **64.3x** |
| `data_services/alloydb_clusters_list` | `gcloud alloydb clusters list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 430.56 | 5.03 | **85.5x** |
| `data_services/alloydb_clusters_describe` | `gcloud alloydb clusters describe alloy-1 --region=us-central1` | EXACT (1 req) | EXACT | 417.67 | 5.93 | **70.4x** |
| `data_services/dataproc_clusters_list` | `gcloud dataproc clusters list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 485.50 | 6.05 | **80.2x** |
| `data_services/dataproc_clusters_describe` | `gcloud dataproc clusters describe spark-1 --region=us-central1` | EXACT (1 req) | EXACT | 417.70 | 6.40 | **65.3x** |
| `data_services/composer_environments_list` | `gcloud composer environments list --locations=us-central1 --format=json` | EXACT (1 req) | EXACT | 453.54 | 5.76 | **78.7x** |
| `data_services/scheduler_jobs_list` | `gcloud scheduler jobs list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 457.80 | 5.25 | **87.1x** |
| `data_services/scheduler_jobs_describe` | `gcloud scheduler jobs describe daily-backup --location=us-central1` | EXACT (1 req) | EXACT | 456.97 | 5.84 | **78.2x** |
| `platform_ai_security/tasks_queues_list` | `gcloud tasks queues list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 436.19 | 5.59 | **78.0x** |
| `platform_ai_security/tasks_queues_describe` | `gcloud tasks queues describe email-queue --location=us-central1` | EXACT (1 req) | EXACT | 447.70 | 6.21 | **72.1x** |
| `platform_ai_security/monitoring_policies_list` | `gcloud monitoring policies list --format=json` | EXACT (1 req) | EXACT | 420.63 | 5.87 | **71.6x** |
| `platform_ai_security/monitoring_channels_list_beta` | `gcloud beta monitoring channels list --format=json` | EXACT (1 req) | EXACT | 437.21 | 5.21 | **84.0x** |
| `platform_ai_security/deploy_pipelines_list` | `gcloud deploy delivery-pipelines list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 453.24 | 5.54 | **81.8x** |
| `platform_ai_security/eventarc_triggers_list` | `gcloud eventarc triggers list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 421.55 | 5.18 | **81.4x** |
| `platform_ai_security/redis_instances_list` | `gcloud redis instances list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 444.14 | 5.22 | **85.1x** |
| `platform_ai_security/redis_instances_describe` | `gcloud redis instances describe cache-1 --region=us-central1` | EXACT (1 req) | EXACT | 437.63 | 6.26 | **69.9x** |
| `platform_ai_security/memcache_instances_list` | `gcloud memcache instances list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 430.26 | 5.64 | **76.2x** |
| `platform_ai_security/filestore_instances_describe` | `gcloud filestore instances describe nfs-1 --zone=us-central1-a` | EXACT (1 req) | EXACT | 442.20 | 6.64 | **66.6x** |
| `platform_ai_security/app_describe` | `gcloud app describe` | EXACT (1 req) | EXACT | 460.25 | 6.50 | **70.8x** |
| `platform_ai_security/ai_custom_jobs_list` | `gcloud ai custom-jobs list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 505.50 | 5.58 | **90.6x** |
| `platform_ai_security/ai_models_list` | `gcloud ai models list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 514.42 | 5.27 | **97.7x** |
| `platform_ai_security/ai_endpoints_list` | `gcloud ai endpoints list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 509.04 | 4.84 | **105.2x** |
| `platform_ai_security/org_policies_list` | `gcloud org-policies list --project=demo-proj --format=json` | EXACT (1 req) | EXACT | 420.12 | 4.78 | **87.9x** |
| `platform_ai_security/privateca_pools_list` | `gcloud privateca pools list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 420.29 | 5.25 | **80.1x** |
| `platform_ai_security/api_gateway_apis_list` | `gcloud api-gateway apis list --format=json` | EXACT (1 req) | EXACT | 438.31 | 5.33 | **82.2x** |
| `storage_and_tracks/beta_projects_list` | `gcloud beta projects list` | EXACT (1 req) | EXACT | 423.23 | 5.68 | **74.4x** |
| `storage_and_tracks/alpha_projects_describe` | `gcloud alpha projects describe demo-proj` | EXACT (1 req) | EXACT | 420.89 | 6.08 | **69.2x** |
| `storage_and_tracks/beta_compute_zones_list` | `gcloud beta compute zones list` | EXACT (1 req) | EXACT | 658.74 | 10.37 | **63.5x** |
| `storage_and_tracks/container_clusters_get_credentials` | `gcloud container clusters get-credentials prod-cluster --region=us-central1` | EXACT (1 req) | EXACT | 605.65 | 7.52 | **80.6x** |
| `real_world_fidelity/iam_sa_list_proto3_json` | `gcloud iam service-accounts list --format=json` | EXACT (1 req) | EXACT | 411.37 | 6.01 | **68.4x** |
| `real_world_fidelity/iam_sa_list_proto3_table` | `gcloud iam service-accounts list` | EXACT (1 req) | EXACT | 433.74 | 6.30 | **68.9x** |
| `real_world_fidelity/logging_logs_list_json` | `gcloud logging logs list --format=json` | EXACT (1 req) | EXACT | 421.75 | 5.06 | **83.3x** |
| `real_world_fidelity/org_policies_list_missing_scope` | `gcloud org-policies list --format=json` | local | EXACT | 320.25 | 2.01 | **159.6x** |
| `real_world_fidelity/projects_describe_retry_429` | `gcloud projects describe flaky-429-proj --format=json` | EXACT (2 req) | EXACT | 1433.69 | 1005.98 | **1.4x** |
| `real_world_fidelity/projects_describe_retry_503` | `gcloud projects describe flaky-503-proj --format=json` | EXACT (2 req) | EXACT | 2160.29 | 1005.98 | **2.1x** |
| `real_world_fidelity/billing_project_describe_disabled` | `gcloud billing projects describe billing-disabled-proj --format=json` | EXACT (1 req) | EXACT | 425.27 | 5.60 | **75.9x** |
| `real_world_fidelity/kms_keyrings_billing_disabled_400` | `gcloud kms keyrings list --project=billing-disabled-proj --location=global --format=json` | EXACT (1 req) | EXACT | 406.35 | 5.82 | **69.8x** |
| `real_world_fidelity/alloydb_clusters_billing_disabled_403` | `gcloud alloydb clusters list --project=billing-disabled-proj --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 403.69 | 5.21 | **77.5x** |
| `pagination_auth_formats/services_list_paginated_2req_keepalive` | `gcloud services list --page-size=1 --format=json` | EXACT (2 req) | EXACT | 416.01 | 5.37 | **77.5x** |
| `pagination_auth_formats/services_list_paginated_early_limit` | `gcloud services list --page-size=1 --limit=1 --format=json` | EXACT (1 req) | EXACT | 405.64 | 5.33 | **76.0x** |
| `pagination_auth_formats/projects_list_paginated_all` | `gcloud projects list --page-size=2 --format=json` | EXACT (1 req) | EXACT | 445.52 | 5.10 | **87.4x** |
| `pagination_auth_formats/projects_list_paginated_early_limit` | `gcloud projects list --page-size=2 --limit=2 --format=json` | EXACT (1 req) | EXACT | 424.32 | 6.15 | **69.0x** |
| `pagination_auth_formats/pubsub_list_with_quota_project_header` | `gcloud pubsub topics list --format=json` | EXACT (1 req) | EXACT | 420.18 | 5.28 | **79.6x** |
| `pagination_auth_formats/format_value_multi_col` | `gcloud projects list --format=value(projectId,name)` | EXACT (1 req) | EXACT | 415.57 | 5.39 | **77.1x** |
| `pagination_auth_formats/format_csv_multi_col` | `gcloud projects list --format=csv(projectId,name)` | EXACT (1 req) | EXACT | 433.99 | 5.68 | **76.4x** |
| `pagination_auth_formats/format_list_bullet` | `gcloud projects list --format=list(projectId)` | EXACT (1 req) | EXACT | 424.81 | 5.33 | **79.7x** |
| `pagination_auth_formats/format_text_key_val` | `gcloud projects describe demo-proj --format=text(projectId,name)` | EXACT (1 req) | EXACT | 431.62 | 5.11 | **84.4x** |
| `pagination_auth_formats/format_flattened` | `gcloud projects describe demo-proj --format=flattened(projectId,name)` | EXACT (1 req) | EXACT | 432.39 | 5.34 | **81.0x** |
| `pagination_auth_formats/format_get_single` | `gcloud projects describe demo-proj --format=get(projectId)` | EXACT (1 req) | EXACT | 418.63 | 4.98 | **84.1x** |
| `pagination_auth_formats/sort_by_reverse_project_id` | `gcloud projects list --sort-by=~projectId --format=value(projectId)` | EXACT (1 req) | EXACT | 440.06 | 4.75 | **92.7x** |
| `pagination_auth_formats/filter_compound_or` | `gcloud projects list --filter=projectId=alpha-proj OR projectId=beta-proj --format=value(projectId)` | EXACT (1 req) | EXACT | 447.42 | 5.16 | **86.6x** |
| `pagination_auth_formats/compute_instances_flatten_nics` | `gcloud compute instances list --flatten=networkInterfaces[] --format=value(name,networkInterfaces.networkIP)` | EXACT (1 req) | EXACT | 649.73 | 7.50 | **86.6x** |
| `discrepancy_report_fixes/unrecognized_flag_rejected_exit_2` | `gcloud projects list --not-a-real-flag` | local | EXACT | 325.45 | 2.14 | **152.1x** |
| `discrepancy_report_fixes/compute_routers_list_aggregated` | `gcloud compute routers list --format=json` | EXACT (1 req) | EXACT | 596.53 | 8.16 | **73.1x** |
| `discrepancy_report_fixes/artifacts_repos_list_all_locations` | `gcloud artifacts repositories list --format=json` | EXACT (2 req) | EXACT | 517.24 | 8.69 | **59.5x** |
| `discrepancy_report_fixes/storage_ls_empty_project_exits_1` | `gcloud storage ls --project=empty-storage-proj` | EXACT (1 req) | EXACT | 562.87 | 5.45 | **103.3x** |
| `discrepancy_report_fixes/monitoring_channels_ga_rejected_exit_2` | `gcloud monitoring channels list --format=json` | local | EXACT | 316.61 | 2.29 | **138.5x** |
| `discrepancy_report_fixes/config_get_value_unknown_prop_exit_1` | `gcloud config get-value core/nonexistent_prop` | local | EXACT | 335.94 | 1.56 | **214.7x** |
| `discrepancy_report_fixes/projects_get_iam_policy_urlsafe_etag` | `gcloud projects get-iam-policy demo-proj --format=json` | EXACT (1 req) | EXACT | 419.27 | 4.48 | **93.6x** |
| `discrepancy_report_fixes/artifacts_locations_list_projected_json` | `gcloud artifacts locations list --format=json` | EXACT (1 req) | EXACT | 497.69 | 6.24 | **79.8x** |
| `discrepancy_report_fixes/compute_project_info_quota_floats` | `gcloud compute project-info describe --format=json` | EXACT (1 req) | EXACT | 573.57 | 7.89 | **72.7x** |
| `discrepancy_report_fixes/format_table_unicode_box` | `gcloud compute zones list --format=table[box](name,status)` | EXACT (1 req) | EXACT | 631.24 | 7.62 | **82.9x** |
| `discrepancy_report_fixes/format_flattened_bare_sorted_aligned` | `gcloud projects describe demo-proj --format=flattened` | EXACT (1 req) | EXACT | 413.69 | 5.30 | **78.1x** |
| `version_help_errors/version_flag_exact` | `gcloud --version` | local | EXACT | 361.92 | 1.50 | **240.8x** |
| `version_help_errors/version_cmd_exact` | `gcloud version` | local | EXACT | 358.86 | 1.50 | **238.8x** |
| `version_help_errors/version_json_exact` | `gcloud version --format=json` | local | EXACT | 364.22 | 1.37 | **266.2x** |
| `version_help_errors/projects_list_help_exact` | `gcloud projects list --help` | local | EXACT | 398.63 | 1.93 | **206.9x** |
| `version_help_errors/projects_describe_help_exact` | `gcloud projects describe --help` | local | EXACT | 386.15 | 1.88 | **205.0x** |
| `version_help_errors/projects_group_help_exact` | `gcloud projects --help` | local | EXACT | 442.90 | 1.90 | **233.7x** |
| `version_help_errors/help_subcommand_projects_list_exact` | `gcloud help projects list` | local | EXACT | 397.16 | 1.94 | **204.4x** |
| `version_help_errors/storage_buckets_list_help_exact` | `gcloud storage buckets list --help` | local | EXACT | 549.48 | 2.46 | **223.6x** |
| `version_help_errors/bare_gcloud_exit_2` | `gcloud ` | local | EXACT | 676.04 | 1.43 | **474.4x** |
| `version_help_errors/invalid_top_level_command_exit_2` | `gcloud not-a-real-command` | local | EXACT | 737.54 | 2.14 | **344.8x** |
| `version_help_errors/projects_describe_missing_arg_exit_2_exact` | `gcloud projects describe` | local | EXACT | 316.62 | 1.67 | **189.4x** |
| `version_help_errors/projects_missing_subcmd_exit_2_exact` | `gcloud projects` | local | EXACT | 437.33 | 2.22 | **196.9x** |
| `version_help_errors/config_missing_subcmd_exit_2_exact` | `gcloud config` | local | EXACT | 415.10 | 1.59 | **261.4x** |
| `version_help_errors/projects_invalid_subcmd_exit_2_exact` | `gcloud projects not-a-real-subcmd` | local | EXACT | 478.18 | 1.81 | **264.2x** |
| `version_help_errors/empty_list_stderr_storage_buckets` | `gcloud storage buckets list --project=empty-storage-proj` | EXACT (1 req) | EXACT | 551.26 | 5.98 | **92.2x** |
| `version_help_errors/empty_list_stderr_config_configurations_filtered` | `gcloud config configurations list --filter=name=nonexistent-xyz` | local | EXACT | 384.48 | 1.67 | **230.2x** |
| `deep_parity_extensions/compute_regions_list_quota_table` | `gcloud compute regions list` | EXACT (1 req) | EXACT | 610.15 | 8.34 | **73.2x** |
| `deep_parity_extensions/iam_roles_describe_long_yaml_wrap` | `gcloud iam roles describe roles/editor` | EXACT (1 req) | EXACT | 433.71 | 6.82 | **63.6x** |
| `deep_parity_extensions/config_list_all_core_section` | `gcloud config list --all core/` | local | EXACT | 379.62 | 1.74 | **217.8x** |
| `deep_parity_extensions/config_list_all_core_json` | `gcloud config list --all core/ --format=json` | local | EXACT | 383.86 | 1.93 | **199.2x** |
| `deep_parity_extensions/config_list_all_compute_section` | `gcloud config list --all compute/` | local | EXACT | 406.35 | 1.69 | **240.4x** |
| `deep_parity_extensions/config_list_all_missing_slash_exit_1` | `gcloud config list --all core` | local | EXACT | 348.41 | 1.77 | **196.3x** |
| `deep_parity_extensions/config_set_unknown_prop_exit_1` | `gcloud config set core/nonexistent_prop foo` | local | EXACT | 404.42 | 1.60 | **252.4x** |
| `deep_parity_extensions/config_unset_unknown_prop_exit_1` | `gcloud config unset core/nonexistent_prop` | local | EXACT | 331.38 | 1.49 | **222.1x** |
| `deep_parity_extensions/config_set_missing_args_exit_2` | `gcloud config set` | local | EXACT | 372.63 | 1.46 | **255.6x** |
| `deep_parity_extensions/config_unset_missing_args_exit_2` | `gcloud config unset` | local | EXACT | 312.57 | 1.56 | **199.9x** |
| `deep_parity_extensions/config_get_missing_args_exit_2` | `gcloud config get` | local | EXACT | 319.69 | 1.69 | **188.7x** |
| `deep_parity_extensions/config_configurations_describe_missing_exit_1` | `gcloud config configurations describe nonexistent_cfg` | local | EXACT | 342.55 | 1.57 | **218.6x** |
| `deep_parity_extensions/topic_formats_exact` | `gcloud topic formats` | local | EXACT | 476.37 | 1.79 | **266.3x** |
| `deep_parity_extensions/topic_filters_exact` | `gcloud topic filters` | local | EXACT | 499.35 | 1.87 | **267.6x** |
| `deep_parity_extensions/short_help_projects_list` | `gcloud projects list -h` | local | EXACT | 334.29 | 2.22 | **150.6x** |
| `deep_parity_extensions/short_help_projects_group` | `gcloud projects -h` | local | EXACT | 416.36 | 1.75 | **238.6x** |
| `deep_parity_extensions/short_help_projects_describe` | `gcloud projects describe -h` | local | EXACT | 324.86 | 1.82 | **178.3x** |
| `deep_parity_extensions/short_help_config_set` | `gcloud config set -h` | local | EXACT | 380.92 | 2.33 | **163.8x** |
| `deep_parity_extensions/projects_list_regex_filter` | `gcloud projects list --filter=projectId~^demo- --format=value(projectId)` | EXACT (1 req) | EXACT | 422.96 | 5.42 | **78.1x** |
| `deep_parity_extensions/projects_list_no_user_output_enabled` | `gcloud projects list --no-user-output-enabled` | EXACT (1 req) | EXACT | 414.96 | 5.39 | **76.9x** |
| `deep_parity_extensions/config_list_no_user_output_enabled` | `gcloud config list --no-user-output-enabled` | local | EXACT | 367.77 | 1.49 | **247.7x** |
| `deep_parity_extensions/projects_list_text_projected_exact` | `gcloud projects list --format=text(projectId,name)` | EXACT (1 req) | EXACT | 426.29 | 5.06 | **84.2x** |
| `deep_parity_extensions/projects_list_flattened_projected_exact` | `gcloud projects list --format=flattened(projectId,name)` | EXACT (1 req) | EXACT | 435.90 | 5.63 | **77.5x** |
| `deep_parity_extensions/info_basic_version_value` | `gcloud info --format=value(basic.version)` | local | EXACT | 385.28 | 1.53 | **251.3x** |
| `deep_parity_extensions/info_config_active_name_value` | `gcloud info --format=value(config.active_config_name)` | local | EXACT | 369.47 | 1.52 | **242.9x** |
| `deep_parity_extensions/info_config_universe_domain_value` | `gcloud info --format=value(config.universe_domain)` | local | EXACT | 382.69 | 1.74 | **219.6x** |
| `adversarial_and_emulator_parity/unknown_short_flag_exit_2` | `gcloud projects list -z` | local | EXACT | 325.49 | 1.80 | **180.9x** |
| `adversarial_and_emulator_parity/invalid_verbosity_exit_2` | `gcloud projects list --verbosity=bogus` | local | EXACT | 321.82 | 1.73 | **186.5x** |
| `adversarial_and_emulator_parity/limit_on_non_list_exit_2` | `gcloud projects describe demo-proj --limit=1` | local | EXACT | 317.61 | 1.76 | **179.9x** |
| `adversarial_and_emulator_parity/invalid_filter_unbalanced_paren_exit_1` | `gcloud projects list --filter=(projectId=demo-proj` | local | EXACT | 338.54 | 1.81 | **187.1x** |
| `adversarial_and_emulator_parity/invalid_format_unknown_exit_1` | `gcloud projects list --format=bogusformat()` | local | EXACT | 377.12 | 1.81 | **208.5x** |
| `adversarial_and_emulator_parity/filter_spaced_operator_exact` | `gcloud services list --filter=config.name = compute.googleapis.com --format=value(config.name)` | EXACT (1 req) | EXACT | 418.15 | 4.80 | **87.1x** |
| `adversarial_and_emulator_parity/filter_wildcard_colon_exact` | `gcloud services list --filter=config.name:comp* --format=value(config.name)` | EXACT (1 req) | EXACT | 428.63 | 5.25 | **81.6x** |
| `adversarial_and_emulator_parity/filter_regex_escape_digits_exact` | `gcloud projects list --filter=projectNumber ~ "^123\d+" --format=value(projectId)` | EXACT (1 req) | EXACT | 428.88 | 5.95 | **72.1x** |
| `adversarial_and_emulator_parity/filter_in_list_syntax_exact` | `gcloud services list --filter=config.name=(compute.googleapis.com, iam.googleapis.com) --format=value(config.name)` | EXACT (1 req) | EXACT | 413.19 | 5.58 | **74.0x** |
| `adversarial_and_emulator_parity/filter_negative_literal_after_op_exact` | `gcloud services list --filter=config.name = compute.googleapis.com AND config.name != -compute --format=value(config.name)` | EXACT (1 req) | EXACT | 393.59 | 5.22 | **75.3x** |
| `adversarial_and_emulator_parity/format_json_projection_exact` | `gcloud projects list --limit=2 --format=json(projectId,name)` | EXACT (1 req) | EXACT | 430.86 | 5.37 | **80.3x** |
| `adversarial_and_emulator_parity/format_yaml_projection_exact` | `gcloud projects list --limit=1 --format=yaml(projectId)` | EXACT (1 req) | EXACT | 425.94 | 7.05 | **60.4x** |
| `adversarial_and_emulator_parity/format_boxed_table_with_title_exact` | `gcloud projects list --limit=2 --format=table[box,title='Projects'](projectId,name)` | EXACT (1 req) | EXACT | 430.71 | 5.22 | **82.5x** |
| `adversarial_and_emulator_parity/format_quoted_bracket_in_title_exact` | `gcloud projects list --limit=1 --format=table[title='a]b'](projectId)` | EXACT (1 req) | EXACT | 434.20 | 4.87 | **89.2x** |
| `adversarial_and_emulator_parity/config_list_single_property_exact` | `gcloud config list core/project` | local | EXACT | 405.69 | 1.59 | **254.3x** |
| `adversarial_and_emulator_parity/config_list_unset_single_property_exact` | `gcloud config list core/project` | local | EXACT | 390.97 | 1.86 | **210.0x** |
| `adversarial_and_emulator_parity/config_list_unqualified_property_exact` | `gcloud config list project` | local | EXACT | 409.71 | 1.73 | **237.5x** |
| `adversarial_and_emulator_parity/config_list_no_all_exact` | `gcloud config list --no-all` | local | EXACT | 406.41 | 1.30 | **312.1x** |
| `adversarial_and_emulator_parity/config_list_no_quiet_exit_2` | `gcloud config list --no-quiet` | local | EXACT | 336.42 | 1.42 | **236.6x** |
| `adversarial_and_emulator_parity/config_set_invalid_bool_exit_1` | `gcloud config set core/disable_usage_reporting notabool` | local | EXACT | 403.55 | 1.54 | **262.4x** |
| `adversarial_and_emulator_parity/config_configurations_delete_missing_arg_exit_2` | `gcloud config configurations delete` | local | EXACT | 338.37 | 1.43 | **236.3x** |
| `adversarial_and_emulator_parity/spanner_instances_list_default_table_exact` | `gcloud spanner instances list` | EXACT (1 req) | EXACT | 416.25 | 5.47 | **76.1x** |
| `adversarial_and_emulator_parity/spanner_databases_list_default_table_exact` | `gcloud spanner databases list --instance=prod-spanner` | EXACT (1 req) | EXACT | 472.29 | 5.63 | **83.9x** |
| `adversarial_and_emulator_parity/beta_compute_zones_list_api_version_exact` | `gcloud beta compute zones list --limit=2 --format=json` | EXACT (1 req) | EXACT | 613.77 | 9.15 | **67.1x** |
| `adversarial_and_emulator_parity/iam_roles_list_project_flag_exact` | `gcloud iam roles list --project=demo-proj --format=json` | EXACT (1 req) | EXACT | 430.17 | 6.26 | **68.7x** |
| `adversarial_and_emulator_parity/storage_buckets_list_display_schema_json` | `gcloud storage buckets list --format=json` | EXACT (1 req) | EXACT | 576.94 | 6.05 | **95.4x** |
| `adversarial_and_emulator_parity/storage_buckets_describe_display_schema_json` | `gcloud storage buckets describe gs://demo-bucket-1 --format=json` | EXACT (1 req) | EXACT | 603.25 | 5.89 | **102.4x** |
| `round3_adversarial_parity/format_config_ini_exact` | `gcloud projects list --limit=1 --format=config(projectId,name)` | EXACT (1 req) | EXACT | 438.88 | 5.88 | **74.6x** |
| `round3_adversarial_parity/format_value_terminator_exact` | `gcloud projects list --limit=2 --format=value[terminator=','](projectId)` | EXACT (1 req) | EXACT | 442.38 | 5.28 | **83.8x** |
| `round3_adversarial_parity/format_table_no_pad_exact` | `gcloud projects list --limit=2 --format=table[no-pad](projectId,name)` | EXACT (1 req) | EXACT | 417.74 | 5.43 | **76.9x** |
| `round3_adversarial_parity/format_table_space_before_proj_exact` | `gcloud projects list --limit=2 --format=table[no-heading] (projectId,name)` | EXACT (1 req) | EXACT | 425.35 | 5.09 | **83.6x** |
| `round3_adversarial_parity/format_json_with_transform_exact` | `gcloud projects list --limit=1 --format=json(projectId.upper())` | EXACT (1 req) | EXACT | 419.75 | 4.99 | **84.1x** |
| `round3_adversarial_parity/format_yesno_positional_exact` | `gcloud services list --limit=2 --format=value(config.name.yesno('Y','N'))` | EXACT (1 req) | EXACT | 413.58 | 5.42 | **76.3x** |
| `round3_adversarial_parity/format_slice_string_chars_exact` | `gcloud projects list --limit=1 --format=value(projectId.slice(0:4))` | EXACT (1 req) | EXACT | 422.18 | 5.16 | **81.9x** |
| `round3_adversarial_parity/format_slice_negative_index_exact` | `gcloud projects list --limit=1 --format=value(projectId.slice(-4:))` | EXACT (1 req) | EXACT | 428.17 | 5.30 | **80.8x** |
| `round3_adversarial_parity/format_bare_table_empty_proj_exit_1` | `gcloud projects list --limit=1 --format=table` | local | EXACT | 384.75 | 1.86 | **207.1x** |
| `round3_adversarial_parity/format_bare_csv_empty_proj_exit_1` | `gcloud projects list --limit=1 --format=csv` | local | EXACT | 377.03 | 1.51 | **249.4x** |
| `round3_adversarial_parity/format_bare_value_empty_proj_exit_1` | `gcloud projects list --limit=1 --format=value` | local | EXACT | 378.64 | 1.94 | **195.6x** |
| `round3_adversarial_parity/filter_mixed_and_or_unparenthesized_exit_1` | `gcloud services list --filter=config.name=a AND config.name=b OR config.name=c` | local | EXACT | 405.81 | 1.83 | **221.5x** |
| `round3_adversarial_parity/filter_double_equals_exit_1` | `gcloud services list --filter=config.name==compute.googleapis.com` | local | EXACT | 381.73 | 1.75 | **217.9x** |
| `round3_adversarial_parity/filter_not_equal_in_list_exit_1` | `gcloud services list --filter=config.name!=(compute.googleapis.com,iam.googleapis.com)` | local | EXACT | 371.15 | 1.76 | **210.5x** |
| `round3_adversarial_parity/filter_invalid_regex_exit_1` | `gcloud services list --filter=config.name~[invalid` | local | EXACT | 369.36 | 1.80 | **204.6x** |
| `round3_adversarial_parity/filter_equals_no_wildcard_glob_exact` | `gcloud services list --filter=config.name=comp* --format=value(config.name)` | EXACT (1 req) | EXACT | 410.58 | 5.34 | **76.8x** |
| `round3_adversarial_parity/unknown_command_help_flag_exit_2` | `gcloud definitely-not-a-command --help` | local | EXACT | 702.66 | 1.64 | **429.5x** |
| `round3_adversarial_parity/unknown_command_short_help_exit_2` | `gcloud definitely-not-a-command -h` | local | EXACT | 745.73 | 1.80 | **415.0x** |
| `round3_adversarial_parity/unknown_topic_exit_2` | `gcloud topic definitely-not-a-topic` | local | EXACT | 432.26 | 2.17 | **199.3x** |
| `round3_adversarial_parity/bare_beta_track_exit_2` | `gcloud beta` | local | EXACT | 683.22 | 1.97 | **346.1x** |
| `round3_adversarial_parity/missing_flag_value_before_next_flag_exit_2` | `gcloud projects list --project --format=json` | local | EXACT | 329.05 | 1.37 | **240.7x** |
| `round3_adversarial_parity/config_set_none_configuration_exit_1` | `gcloud config set core/project demo-proj --configuration=NONE` | local | EXACT | 400.06 | 1.48 | **269.8x** |
| `round3_adversarial_parity/config_list_page_size_rejected_exit_2` | `gcloud config list --page-size=5` | local | EXACT | 334.63 | 1.30 | **257.6x** |
| `round3_adversarial_parity/auth_list_uri_rejected_exit_2` | `gcloud auth list --uri` | local | EXACT | 306.18 | 2.17 | **140.8x** |
| `round3_adversarial_parity/auth_list_filter_account_exact` | `gcloud auth list --filter-account=nonexistent@example.com --format=json` | local | EXACT | 382.84 | 1.47 | **260.6x** |
| `round3_adversarial_parity/topic_configurations_bullets_exact` | `gcloud topic configurations` | local | EXACT | 965.85 | 2.10 | **460.8x** |
| `round3_adversarial_parity/help_config_set_bullets_exact` | `gcloud help config set` | local | EXACT | 970.59 | 2.92 | **332.9x** |
| `round3_adversarial_parity/projects_list_client_side_number_filter_exact` | `gcloud projects list --filter=projectNumber>200000000000 --format=value(projectId)` | EXACT (1 req) | EXACT | 413.10 | 6.04 | **68.4x** |
| `round3_adversarial_parity/edge_cache_removed_location_flag_rejected_exit_2` | `gcloud edge-cache keysets list --location=us-central1 --format=json` | local | EXACT | 408.33 | 2.76 | **147.9x** |
| `round3_adversarial_parity/edge_cache_keysets_list_global_wire_exact` | `gcloud edge-cache keysets list --format=json` | EXACT (1 req) | EXACT | 459.95 | 6.15 | **74.8x** |
| `round3_adversarial_parity/pubsub_lite_operations_list_regional_and_project_num_wire_exact` | `gcloud pubsub lite-operations list --location=us-central1 --format=json` | EXACT (2 req) | EXACT | 466.23 | 9.89 | **47.1x** |
| `round3_adversarial_parity/beyondcorp_operations_list_missing_location_exit_2` | `gcloud beyondcorp operations list --format=json` | local | EXACT | 350.06 | 2.07 | **168.9x** |
| `round3_adversarial_parity/pam_entitlements_list_missing_location_exit_2` | `gcloud pam entitlements list --format=json` | local | EXACT | 366.62 | 2.19 | **167.6x** |
| `round3_adversarial_parity/iam_sa_keys_list_managed_by_user_exact` | `gcloud iam service-accounts keys list --iam-account=runner@demo-proj.iam.gserviceaccount.com --managed-by=user --format=json` | EXACT (1 req) | EXACT | 417.50 | 5.70 | **73.2x** |
| `round3_adversarial_parity/iam_sa_keys_delete_exact` | `gcloud iam service-accounts keys delete abcdef1234567890 --iam-account=runner@demo-proj.iam.gserviceaccount.com --quiet` | EXACT (1 req) | EXACT | 408.16 | 6.00 | **68.0x** |
| `round3_adversarial_parity/projects_add_iam_policy_binding_with_condition_exact` | `gcloud projects add-iam-policy-binding demo-proj --member=serviceAccount:runner@demo-proj.iam.gserviceaccount.com --role=roles/logging.viewer --condition=expression=request.time < timestamp("2027-01-01T00:00:00Z"),title=parity-temp-cond --format=json` | EXACT (2 req) | EXACT | 482.24 | 8.60 | **56.1x** |
| `round3_adversarial_parity/projects_add_iam_policy_binding_basic_role_condition_rejected_exact` | `gcloud projects add-iam-policy-binding demo-proj --member=serviceAccount:runner@demo-proj.iam.gserviceaccount.com --role=roles/viewer --condition=expression=request.time < timestamp("2027-01-01T00:00:00Z"),title=parity-temp-cond` | local | EXACT | 372.42 | 1.78 | **209.5x** |
| `round3_adversarial_parity/projects_remove_iam_policy_binding_exact` | `gcloud projects remove-iam-policy-binding demo-proj --member=user:admin@example.com --role=roles/owner --format=json` | EXACT (2 req) | EXACT | 494.83 | 8.16 | **60.7x** |
| `round3_adversarial_parity/format_unquoted_value_terminator_comma_exit_1` | `gcloud config list --format=value[terminator=,](core.project)` | local | EXACT | 390.26 | 1.45 | **269.7x** |
| `round3_adversarial_parity/dataflow_jobs_list_no_region_warning_exact` | `gcloud dataflow jobs list --format=json` | EXACT (1 req) | EXACT | 459.24 | 5.18 | **88.7x** |
| `round4_adversarial_parity/format_list_two_columns_multiline` | `gcloud config list --format=list(core.project,compute.region)` | local | EXACT | 391.14 | 1.73 | **225.7x** |
| `round4_adversarial_parity/format_text_config_leaf_keys` | `gcloud config list --format=text(core.project,compute.region)` | local | EXACT | 381.14 | 1.60 | **237.9x** |
| `round4_adversarial_parity/format_flattened_config_leaf_keys` | `gcloud config list --format=flattened(core.project,compute.region)` | local | EXACT | 404.53 | 2.28 | **177.7x** |
| `round4_adversarial_parity/format_text_custom_label` | `gcloud config list --format=text(core.project:label=my_proj,compute.region)` | local | EXACT | 381.08 | 1.50 | **253.9x** |
| `round4_adversarial_parity/format_object_python_repr` | `gcloud config list core/project --format=object` | local | EXACT | 360.16 | 1.68 | **214.6x** |
| `round4_adversarial_parity/projection_firstof_chained_upper` | `gcloud config list --format=value(firstof(core.missing, compute.zone).upper())` | local | EXACT | 407.92 | 1.52 | **267.8x** |
| `round4_adversarial_parity/config_list_bare_section_without_slash_exit_1` | `gcloud config list compute` | local | EXACT | 351.26 | 1.59 | **221.1x** |
| `round4_adversarial_parity/info_basic_operating_system_json` | `gcloud info --format=json(basic.operating_system)` | local | EXACT | 386.68 | 1.60 | **242.1x** |
| `round4_adversarial_parity/config_list_empty_format_uses_default` | `gcloud config list --format=` | local | EXACT | 377.77 | 1.58 | **238.6x** |
| `round4_adversarial_parity/filter_grouped_leading_dash_not` | `gcloud projects list --filter=(-name~^Beta) --format=value(projectId)` | EXACT (1 req) | EXACT | 434.11 | 5.80 | **74.9x** |
| `round4_adversarial_parity/format_disable_with_projection` | `gcloud config list --format=disable(core.project)` | local | EXACT | 366.27 | 1.56 | **234.5x** |
| `round4_adversarial_parity/config_list_with_quiet_flag` | `gcloud config list --quiet` | local | EXACT | 395.25 | 1.46 | **270.4x** |
| `round4_adversarial_parity/version_with_extra_flag_matches_python` | `gcloud --version --not-a-real-flag` | local | EXACT | 369.43 | 1.51 | **244.0x** |
| `round4_adversarial_parity/bare_topic_exit_2` | `gcloud topic` | local | EXACT | 382.32 | 3.55 | **107.7x** |
| `round4_adversarial_parity/projects_describe_positional_help` | `gcloud projects describe demo-proj --help` | local | EXACT | 392.93 | 1.97 | **199.3x** |
| `round4_adversarial_parity/projects_list_repeated_sort_by_last_wins` | `gcloud projects list --sort-by=projectId --sort-by=~projectId --format=value(projectId)` | EXACT (1 req) | EXACT | 434.07 | 5.23 | **83.0x** |
| `round4_adversarial_parity/filter_quoted_double_equals_valid` | `gcloud projects list --filter=name="a==b" --format=value(projectId)` | EXACT (1 req) | EXACT | 402.95 | 5.17 | **77.9x** |
| `round4_adversarial_parity/filter_empty_parens_noop` | `gcloud projects list --filter=()` | EXACT (1 req) | EXACT | 422.89 | 5.17 | **81.8x** |
| `round4_adversarial_parity/filter_dangling_or_exit_1` | `gcloud projects list --filter=projectId=demo-proj OR` | local | EXACT | 329.43 | 1.89 | **174.1x** |
| `round5_adversarial_parity/config_set_core_http_timeout` | `gcloud config set core/http_timeout 120` | local | EXACT | 377.10 | 2.29 | **164.7x** |
| `round5_adversarial_parity/config_list_unknown_section_exit_1` | `gcloud config list bogus/` | local | EXACT | 359.12 | 1.52 | **235.8x** |
| `round5_adversarial_parity/beta_version_rejected_exit_2` | `gcloud beta --version` | local | EXACT | 293.42 | 1.26 | **232.3x** |
| `round5_adversarial_parity/alpha_version_invalid_choice_exit_2` | `gcloud alpha version` | local | EXACT | 689.21 | 1.44 | **477.3x** |
| `round5_adversarial_parity/project_short_flag_value_rejected_exit_2` | `gcloud --project -h version` | local | EXACT | 672.65 | 1.14 | **589.5x** |
| `round5_adversarial_parity/format_slice_single_index` | `gcloud projects list --limit=1 --format=value(projectId.slice(1))` | EXACT (1 req) | EXACT | 428.53 | 5.82 | **73.6x** |
| `round5_adversarial_parity/format_default_modifier_box` | `gcloud projects list --limit=1 --format=[box]` | EXACT (1 req) | EXACT | 411.67 | 5.48 | **75.1x** |
| `round5_adversarial_parity/format_flattened_nested_object` | `gcloud config list --format=flattened(core)` | local | EXACT | 387.81 | 1.58 | **245.9x** |
| `round5_adversarial_parity/format_config_export` | `gcloud config list --format=config[export]` | local | EXACT | 376.80 | 1.51 | **250.0x** |
| `round5_adversarial_parity/version_empty_format_default` | `gcloud version --format=` | local | EXACT | 349.45 | 1.45 | **241.8x** |
| `round5_adversarial_parity/filter_utf8_unquoted_non_ascii` | `gcloud config configurations list --filter=name=café --format=json` | local | EXACT | 363.39 | 1.56 | **232.3x** |
| `round5_adversarial_parity/filter_adjacent_trailing_equals_term` | `gcloud config configurations list --filter=name!=foo= name=default --format=value(name)` | local | EXACT | 375.05 | 1.61 | **233.2x** |
| `round5_adversarial_parity/filter_escaped_quote_double_equals` | `gcloud config configurations list --filter=name="a\"==b" --format=json` | local | EXACT | 399.84 | 1.83 | **218.0x** |
| `round5_adversarial_parity/filter_lt_list_rejected_exit_1` | `gcloud projects list --filter=projectId<(1)` | local | EXACT | 338.79 | 1.76 | **192.3x** |
| `round5_adversarial_parity/filter_empty_in_list_matches_zero` | `gcloud projects list --filter=projectId=() --format=json` | EXACT (1 req) | EXACT | 409.64 | 5.39 | **76.0x** |
| `round5_adversarial_parity/firstof_method_chained` | `gcloud config list --format=value(core.firstof(missing, project))` | local | EXACT | 378.55 | 1.63 | **232.2x** |
| `round5_adversarial_parity/meridian_ga_rejected_exit_2` | `gcloud meridian` | local | EXACT | 709.73 | 2.09 | **339.3x** |
| `round5_adversarial_parity/compute_machine_types_memory_gb` | `gcloud compute machine-types list --zones=us-central1-a` | EXACT (1 req) | EXACT | 577.27 | 7.77 | **74.3x** |
| `round6_adversarial_parity/config_set_storage_check_hashes_never` | `gcloud config set storage/check_hashes never` | local | EXACT | 368.93 | 2.23 | **165.6x** |
| `round6_adversarial_parity/config_list_api_endpoint_overrides_unset` | `gcloud config list api_endpoint_overrides/compute` | local | EXACT | 389.81 | 1.76 | **221.1x** |
| `round6_adversarial_parity/config_list_format_bracket_export` | `gcloud config list --format=[export]` | local | EXACT | 384.36 | 1.64 | **234.8x** |
| `round6_adversarial_parity/config_list_format_paren_projection` | `gcloud config list --format=(core.project)` | local | EXACT | 404.62 | 1.66 | **243.2x** |
| `round6_adversarial_parity/projects_table_space_before_paren` | `gcloud projects list --limit=2 --format=table (projectId,name)` | EXACT (1 req) | EXACT | 426.37 | 5.44 | **78.3x** |
| `round6_adversarial_parity/projects_format_no_box_override` | `gcloud projects list --limit=2 --format=table[box,no-box](projectId,name)` | EXACT (1 req) | EXACT | 429.71 | 5.51 | **78.0x** |
| `round6_adversarial_parity/projects_format_title_override` | `gcloud projects list --limit=2 --format=table[box,title='Old',title='Custom'](projectId,name)` | EXACT (1 req) | EXACT | 423.52 | 5.18 | **81.7x** |
| `round6_adversarial_parity/config_configs_flattened_custom_sep` | `gcloud config configurations list --format=flattened[separator='=']` | local | EXACT | 384.25 | 1.63 | **235.7x** |
| `round6_adversarial_parity/alpha_version_help_rejected_exit_2` | `gcloud alpha version --help` | local | EXACT | 661.44 | 1.93 | **342.5x** |
| `round6_adversarial_parity/meridian_help_rejected_exit_2` | `gcloud meridian --help` | local | EXACT | 737.97 | 1.97 | **375.0x** |
| `round6_adversarial_parity/beta_config_list_page_size_rejected_exit_2` | `gcloud beta config list --page-size=5` | local | EXACT | 348.40 | 2.05 | **170.0x** |
| `round6_adversarial_parity/topic_formats_unknown_flag_rejected_exit_2` | `gcloud topic formats --bogus` | local | EXACT | 319.14 | 2.03 | **157.4x** |
| `round6_adversarial_parity/filter_empty_lhs_rejected_exit_1` | `gcloud config configurations list --filter==foo` | local | EXACT | 341.03 | 1.45 | **235.5x** |
| `round6_adversarial_parity/filter_compound_empty_parens_rejected_exit_1` | `gcloud config configurations list --filter=name=default AND ()` | local | EXACT | 330.84 | 1.42 | **232.3x** |
| `round6_adversarial_parity/beta_ids_operations_list_track_isolated_exit_2` | `gcloud beta ids operations list` | local | EXACT | 312.48 | 1.78 | **175.9x** |
| `round7_adversarial_parity/config_list_format_default_is_yaml` | `gcloud config list --format=default` | local | EXACT | 391.12 | 2.58 | **151.8x** |
| `round7_adversarial_parity/config_configurations_list_format_default_is_yaml` | `gcloud config configurations list --format=default` | local | EXACT | 428.60 | 3.23 | **132.7x** |
| `round7_adversarial_parity/config_set_functions_gen2_bogus_rejected` | `gcloud config set functions/gen2 bogus` | local | EXACT | 376.22 | 1.40 | **268.0x** |
| `round7_adversarial_parity/config_set_functions_gen2_true` | `gcloud config set functions/gen2 true` | local | EXACT | 389.35 | 2.54 | **153.3x** |
| `round7_adversarial_parity/config_configurations_activate_none` | `gcloud config configurations activate NONE` | local | EXACT | 394.41 | 2.13 | **185.0x** |
| `round7_adversarial_parity/beta_managed_kafka_alpha_only_help_rejected_exit_2` | `gcloud beta managed-kafka schema-registries subjects describe --help` | local | EXACT | 388.29 | 1.87 | **207.2x** |
| `round7_adversarial_parity/beta_ids_operations_list_help_rejected_exit_2` | `gcloud beta ids operations list --help` | local | EXACT | 309.51 | 1.66 | **186.5x** |
| `round7_adversarial_parity/beta_bogus_help_rejected_exit_2` | `gcloud beta bogus --help` | local | EXACT | 737.06 | 1.56 | **471.3x** |
| `round7_adversarial_parity/filter_bare_eq_parens_rejected_exit_1` | `gcloud config configurations list --filter==()` | local | EXACT | 337.87 | 1.63 | **207.7x** |
| `round7_adversarial_parity/filter_spaced_eq_literal_rhs_valid` | `gcloud config configurations list --filter=name = = default` | local | EXACT | 392.59 | 1.69 | **231.9x** |
| `round7_adversarial_parity/filter_spaced_bang_eq_rejected_exit_1` | `gcloud config configurations list --filter=name ! = default` | local | EXACT | 343.07 | 1.44 | **238.4x** |
| `round7_adversarial_parity/config_configurations_flattened_nopad_sep_projected` | `gcloud config configurations list --format=flattened[no-pad,separator='='](name)` | local | EXACT | 387.34 | 1.57 | **246.2x** |
| `round7_adversarial_parity/config_list_export_then_no_export` | `gcloud config list --format=config[export,no-export]` | local | EXACT | 388.38 | 1.44 | **269.7x** |
| `round7_adversarial_parity/config_list_export_then_unset` | `gcloud config list --format=config[export,unset]` | local | EXACT | 390.84 | 1.51 | **258.8x** |
| `round7_adversarial_parity/projects_list_uri_with_empty_format` | `gcloud projects list --limit=2 --uri --format=` | EXACT (1 req) | EXACT | 431.85 | 5.46 | **79.1x** |
| `round8_adversarial_parity/config_get_universe_domain_default` | `gcloud config get core/universe_domain` | local | EXACT | 356.15 | 1.60 | **222.0x** |
| `round8_adversarial_parity/config_get_section_slash_error` | `gcloud config get core/` | local | EXACT | 328.14 | 1.37 | **239.5x** |
| `round8_adversarial_parity/config_configurations_describe_none` | `gcloud config configurations describe NONE` | local | EXACT | 359.17 | 2.67 | **134.7x** |
| `round8_adversarial_parity/info_configuration_none_json` | `gcloud info --configuration=NONE --format=json(config.paths.active_config_path,config.active_config_name)` | local | EXACT | 383.98 | 1.52 | **253.1x** |
| `round8_adversarial_parity/components_repositories_list_json` | `gcloud components repositories list --format=json` | local | EXACT | 336.98 | 1.41 | **239.3x** |
| `round8_adversarial_parity/filter_base64_double_eq_rhs_valid` | `gcloud config configurations list --filter=name=YWJj==` | local | EXACT | 364.92 | 1.98 | **184.6x** |
| `round8_adversarial_parity/filter_malformed_2char_op_gt_gt_exit_1` | `gcloud config configurations list --filter=name>>5` | local | EXACT | 334.52 | 1.49 | **224.2x** |
| `round8_adversarial_parity/filter_has_two_stars_exit_1` | `gcloud config configurations list --filter=name:d*a*t` | local | EXACT | 347.14 | 1.33 | **260.6x** |
| `round8_adversarial_parity/filter_in_list_eq_prefix_valid` | `gcloud config configurations list --filter=name=(=foo)` | local | EXACT | 378.70 | 1.77 | **213.7x** |
| `round8_adversarial_parity/filter_in_list_or_keyword_valid` | `gcloud config configurations list --filter=name=(default OR other)` | local | EXACT | 369.25 | 1.57 | **235.3x** |
| `round8_adversarial_parity/filter_key_transform_lower_valid` | `gcloud config configurations list --filter=name.lower()=default` | local | EXACT | 373.86 | 1.77 | **211.0x** |
| `round8_adversarial_parity/filter_global_search_ignores_json_keys` | `gcloud config configurations list --filter=is_active --format=value(name)` | local | EXACT | 383.59 | 1.65 | **232.5x** |
| `round8_adversarial_parity/format_json_dot_identity` | `gcloud config list --format=json(.)` | local | EXACT | 374.30 | 1.55 | **241.9x** |
| `round8_adversarial_parity/format_table_proj_then_attrs` | `gcloud config configurations list --format=table(name)[box]` | local | EXACT | 387.06 | 1.86 | **208.0x** |
| `round8_adversarial_parity/version_no_uri_rejected_exit_2` | `gcloud version --no-uri` | local | EXACT | 326.42 | 1.43 | **228.4x** |
| `round8_adversarial_parity/version_sort_by_rejected_exit_2` | `gcloud version --sort-by=name` | local | EXACT | 323.06 | 1.49 | **217.1x** |
| `round8_adversarial_parity/version_filter_rejected_exit_2` | `gcloud version --filter=a=b` | local | EXACT | 329.24 | 1.34 | **245.7x** |
| `round8_adversarial_parity/config_list_no_uri_rejected_exit_2` | `gcloud config list --no-uri` | local | EXACT | 330.70 | 1.55 | **212.7x** |
| `round8_adversarial_parity/beta_storage_ls_rejected_exit_2` | `gcloud beta storage ls` | local | EXACT | 631.37 | 2.41 | **262.0x** |
| `round8_adversarial_parity/emulators_pubsub_ga_rejected_exit_2` | `gcloud emulators pubsub env-init` | local | EXACT | 331.63 | 1.66 | **199.9x** |
| `round8_adversarial_parity/resource_manager_liens_ga_rejected_exit_2` | `gcloud resource-manager liens list` | local | EXACT | 334.35 | 2.24 | **149.5x** |
| `round8_adversarial_parity/alpha_error_reporting_help_rejected_exit_2` | `gcloud alpha error-reporting --help` | local | EXACT | 659.38 | 2.09 | **315.3x** |
| `round8_adversarial_parity/alpha_runtime_config_help_rejected_exit_2` | `gcloud alpha runtime-config --help` | local | EXACT | 645.06 | 1.63 | **396.0x** |
| `round8_adversarial_parity/bare_internal_key_help_rejected_exit_2` | `gcloud __bare__ --help` | local | EXACT | 733.04 | 1.58 | **463.4x** |
| `round9_adversarial_parity/multi_invalid_subformat_exit_1` | `gcloud config list --format=multi(core:format='bogus')` | local | EXACT | 344.18 | 1.40 | **245.7x** |
| `round9_adversarial_parity/multi_missing_key_empty` | `gcloud config list --format=multi(nonexistent:format='table(x)')` | local | EXACT | 380.03 | 1.56 | **243.1x** |
| `round9_adversarial_parity/filter_spaced_rhs_bang` | `gcloud config configurations list --filter=name = hello!world` | local | EXACT | 393.88 | 1.53 | **257.4x** |
| `round9_adversarial_parity/filter_spaced_rhs_double_colon` | `gcloud config configurations list --filter=name = ::1` | local | EXACT | 377.29 | 1.80 | **210.1x** |
| `round9_adversarial_parity/filter_unquoted_and_rhs_exit_1` | `gcloud config configurations list --filter=name=AND` | local | EXACT | 333.22 | 1.31 | **254.6x** |
| `round9_adversarial_parity/filter_operatorless_key_transform_exit_1` | `gcloud config configurations list --filter=name.basename()` | local | EXACT | 339.13 | 1.41 | **241.4x** |
| `round9_adversarial_parity/filter_bool_numeric_ordering` | `gcloud config configurations list --filter=is_active > 0 --format=value(name)` | local | EXACT | 360.94 | 1.75 | **205.9x** |
| `round9_adversarial_parity/format_json_missing_projection_null` | `gcloud config list --format=json(nonexistent)` | local | EXACT | 404.61 | 1.40 | **288.4x** |
| `round9_adversarial_parity/help_unknown_flag_exit_2` | `gcloud help --bogus` | local | EXACT | 313.11 | 1.59 | **197.3x** |
| `round9_adversarial_parity/help_unknown_short_flag_exit_2` | `gcloud help -x` | local | EXACT | 317.90 | 1.50 | **211.8x** |
| `round9_adversarial_parity/group_compute_unknown_flag_exit_2` | `gcloud compute --bogus` | local | EXACT | 326.38 | 7.26 | **45.0x** |
| `round9_adversarial_parity/group_topic_unknown_flag_exit_2` | `gcloud topic --bogus` | local | EXACT | 308.69 | 1.91 | **161.9x** |
| `round9_adversarial_parity/version_short_circuit_unknown_short_flag_exit_0` | `gcloud --version -x` | local | EXACT | 376.79 | 1.57 | **239.7x** |
| `round9_adversarial_parity/version_short_circuit_invalid_verbosity_exit_0` | `gcloud --version --verbosity=invalid` | local | EXACT | 377.29 | 1.46 | **259.1x** |
| `round9_adversarial_parity/beta_emulators_pubsub_env_unset_exit_2` | `gcloud beta emulators pubsub env-unset` | local | EXACT | 415.89 | 1.77 | **234.3x** |
| `round9_adversarial_parity/ai_datasets_list_exit_2` | `gcloud ai datasets list` | local | EXACT | 397.69 | 3.59 | **110.7x** |
| `round9_adversarial_parity/emulators_spanner_env_unset_exit_2` | `gcloud emulators spanner env-unset` | local | EXACT | 422.88 | 1.84 | **229.2x** |
| `round10_adversarial_parity/filter_neq_double_colon_rhs` | `gcloud config configurations list --filter=name!=::1` | local | EXACT | 386.79 | 1.88 | **205.7x** |
| `round10_adversarial_parity/filter_neq_bang_rhs` | `gcloud config configurations list --filter=name!=!ok` | local | EXACT | 373.64 | 1.66 | **225.8x** |
| `round10_adversarial_parity/filter_in_list_comma_or_keyword` | `gcloud config configurations list --filter=name=(default,OR,other)` | local | EXACT | 375.21 | 1.75 | **213.8x** |
| `round10_adversarial_parity/filter_spaced_unary_minus_negation` | `gcloud config configurations list --filter=- name=other --format=value(name)` | local | EXACT | 368.82 | 1.72 | **214.8x** |
| `round10_adversarial_parity/multi_missing_format_attr_exit_1` | `gcloud config list --format=multi(core)` | local | EXACT | 350.90 | 1.80 | **195.3x** |
| `round10_adversarial_parity/config_configurations_describe_all` | `gcloud config configurations describe default --all` | local | EXACT | 424.09 | 3.31 | **128.2x** |
| `round10_adversarial_parity/info_run_diagnostics_and_show_log_mutex_exit_2` | `gcloud info --run-diagnostics --show-log` | local | EXACT | 321.81 | 1.53 | **210.2x** |
| `round10_adversarial_parity/unknown_flag_before_command_no_swallow_exit_2` | `gcloud --bogus projects list` | local | EXACT | 322.35 | 1.78 | **181.2x** |
| `round10_adversarial_parity/double_negated_no_no_activate_exit_2` | `gcloud config configurations create c1 --no-no-activate` | local | EXACT | 369.32 | 1.77 | **208.4x** |
| `round10_adversarial_parity/ghost_configuration_describe_exit_1` | `gcloud --configuration=ghost config configurations describe ghost` | local | EXACT | 344.43 | 1.52 | **226.9x** |
| `round10_adversarial_parity/list_title_format_attr` | `gcloud config configurations list --format=list[title='Configs:'](name)` | local | EXACT | 369.81 | 1.73 | **214.0x** |
| `round10_adversarial_parity/format_duration_iso_8601` | `gcloud config configurations list --format=value(name.duration())` | local | EXACT | 384.11 | 1.96 | **195.8x** |
