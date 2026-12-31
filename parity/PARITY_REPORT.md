# gcloud-rs Byte-for-Byte Parity & Benchmark Report

- **Upstream Google Cloud SDK**: `595.0.0` (`python/3.14.10`)
- **Parity Pass Rate**: **485/485** (100.0%)
- **Wire Byte-for-Byte Exact**: **187/187**
- **Speedup vs Python gcloud**: **median 144.8x** (mean 136.4x, max 480.4x; median Python `323.43ms` vs Rust `2.03ms`)

| Suite / Case | Command | Wire Parity | Output Parity | Python (ms) | Rust (ms) | Speedup |
|---|---|---|---|---:|---:|---:|
| `config/set_project` | `gcloud config set project demo-proj` | local | EXACT | 342.47 | 3.15 | **108.8x** |
| `config/get_value_project` | `gcloud config get-value project` | local | EXACT | 313.33 | 1.76 | **178.1x** |
| `config/get_project` | `gcloud config get core/project` | local | EXACT | 296.82 | 1.74 | **170.5x** |
| `config/get_value_unset` | `gcloud config get-value compute/zone` | local | EXACT | 303.50 | 1.79 | **169.9x** |
| `config/unset_project` | `gcloud config unset project` | local | EXACT | 311.39 | 2.80 | **111.1x** |
| `config/list_properties` | `gcloud config list` | local | EXACT | 358.17 | 1.68 | **212.9x** |
| `config/list_properties_json` | `gcloud config list --format=json` | local | EXACT | 348.39 | 1.70 | **205.4x** |
| `config/configurations_list` | `gcloud config configurations list` | local | EXACT | 317.38 | 1.75 | **181.9x** |
| `config/configurations_create` | `gcloud config configurations create staging` | local | EXACT | 382.43 | 2.70 | **141.9x** |
| `config/configurations_create_no_activate` | `gcloud config configurations create staging --no-activate` | local | EXACT | 383.44 | 2.07 | **185.3x** |
| `auth/print_access_token_from_file` | `gcloud auth print-access-token` | local | EXACT | 366.92 | 2.08 | **176.0x** |
| `auth/auth_list_empty` | `gcloud auth list` | local | EXACT | 315.23 | 1.60 | **197.3x** |
| `projects/list_default_table` | `gcloud projects list` | EXACT (1 req) | EXACT | 394.92 | 4.41 | **89.7x** |
| `projects/list_json` | `gcloud projects list --format=json` | EXACT (1 req) | EXACT | 358.28 | 4.53 | **79.1x** |
| `projects/list_value_projection` | `gcloud projects list --format=value(projectId,projectNumber)` | EXACT (1 req) | EXACT | 388.87 | 4.31 | **90.2x** |
| `projects/list_filter` | `gcloud projects list --filter=projectId=demo-proj` | EXACT (1 req) | EXACT | 373.09 | 4.53 | **82.4x** |
| `projects/list_sort_and_limit` | `gcloud projects list --sort-by=~projectId --limit=2` | EXACT (1 req) | EXACT | 423.03 | 4.32 | **98.0x** |
| `projects/list_paginated` | `gcloud projects list --page-size=2` | EXACT (1 req) | EXACT | 386.56 | 4.44 | **87.1x** |
| `projects/describe_project` | `gcloud projects describe demo-proj` | EXACT (1 req) | EXACT | 357.34 | 5.18 | **69.0x** |
| `projects/describe_project_json` | `gcloud projects describe demo-proj --format=json` | EXACT (1 req) | EXACT | 356.09 | 4.43 | **80.4x** |
| `projects/get_iam_policy` | `gcloud projects get-iam-policy demo-proj` | EXACT (1 req) | EXACT | 402.81 | 5.31 | **75.9x** |
| `projects/organizations_list` | `gcloud organizations list` | EXACT (1 req) | EXACT | 372.54 | 4.33 | **85.9x** |
| `projects/organizations_describe` | `gcloud organizations describe 111222333444` | EXACT (1 req) | EXACT | 338.15 | 5.63 | **60.1x** |
| `projects/folders_list` | `gcloud resource-manager folders list --organization=111222333444` | EXACT (1 req) | EXACT | 367.95 | 4.54 | **81.1x** |
| `projects/folders_describe` | `gcloud resource-manager folders describe 444555666` | EXACT (1 req) | EXACT | 333.66 | 5.16 | **64.7x** |
| `compute/instances_list` | `gcloud compute instances list` | EXACT (1 req) | EXACT | 584.53 | 8.24 | **70.9x** |
| `compute/instances_list_zonal` | `gcloud compute instances list --zones=us-central1-a` | EXACT (1 req) | EXACT | 495.56 | 8.48 | **58.4x** |
| `compute/instances_describe` | `gcloud compute instances describe web-1 --zone=us-central1-a` | EXACT (1 req) | EXACT | 502.27 | 9.07 | **55.4x** |
| `compute/zones_list` | `gcloud compute zones list` | EXACT (1 req) | EXACT | 490.31 | 7.72 | **63.5x** |
| `compute/zones_describe` | `gcloud compute zones describe us-central1-a` | EXACT (1 req) | EXACT | 475.57 | 8.64 | **55.0x** |
| `compute/regions_list` | `gcloud compute regions list` | EXACT (1 req) | EXACT | 496.65 | 8.39 | **59.2x** |
| `compute/networks_list` | `gcloud compute networks list` | EXACT (1 req) | EXACT | 515.84 | 7.86 | **65.6x** |
| `compute/networks_describe` | `gcloud compute networks describe default` | EXACT (1 req) | EXACT | 485.73 | 9.06 | **53.6x** |
| `compute/firewall_rules_describe` | `gcloud compute firewall-rules describe default-allow-ssh` | EXACT (1 req) | EXACT | 472.98 | 8.87 | **53.3x** |
| `compute/project_info_describe` | `gcloud compute project-info describe` | EXACT (1 req) | EXACT | 473.68 | 9.22 | **51.4x** |
| `iam_services_billing/iam_sa_list` | `gcloud iam service-accounts list` | EXACT (1 req) | EXACT | 336.43 | 5.79 | **58.1x** |
| `iam_services_billing/iam_sa_describe` | `gcloud iam service-accounts describe runner@demo-proj.iam.gserviceaccount.com` | EXACT (1 req) | EXACT | 336.35 | 6.58 | **51.1x** |
| `iam_services_billing/iam_sa_keys_list` | `gcloud iam service-accounts keys list --iam-account=runner@demo-proj.iam.gserviceaccount.com` | EXACT (1 req) | EXACT | 355.69 | 5.72 | **62.2x** |
| `iam_services_billing/iam_roles_describe` | `gcloud iam roles describe roles/viewer` | EXACT (1 req) | EXACT | 347.34 | 6.50 | **53.5x** |
| `iam_services_billing/services_list` | `gcloud services list` | EXACT (1 req) | EXACT | 345.73 | 4.45 | **77.7x** |
| `iam_services_billing/billing_accounts_list` | `gcloud billing accounts list` | EXACT (1 req) | EXACT | 328.93 | 4.57 | **72.1x** |
| `iam_services_billing/billing_accounts_describe` | `gcloud billing accounts describe 012345-6789AB-CDEF01` | EXACT (1 req) | EXACT | 314.35 | 5.41 | **58.2x** |
| `iam_services_billing/billing_projects_describe` | `gcloud billing projects describe demo-proj` | EXACT (1 req) | EXACT | 319.18 | 5.38 | **59.4x** |
| `cloud_services/pubsub_topics_list` | `gcloud pubsub topics list` | EXACT (1 req) | EXACT | 343.12 | 5.46 | **62.8x** |
| `cloud_services/pubsub_topics_describe` | `gcloud pubsub topics describe events` | EXACT (1 req) | EXACT | 356.02 | 5.50 | **64.7x** |
| `cloud_services/pubsub_subscriptions_list` | `gcloud pubsub subscriptions list` | EXACT (1 req) | EXACT | 365.67 | 5.35 | **68.3x** |
| `cloud_services/secrets_list` | `gcloud secrets list` | EXACT (1 req) | EXACT | 344.08 | 4.59 | **75.0x** |
| `cloud_services/secrets_describe` | `gcloud secrets describe db-password` | EXACT (1 req) | EXACT | 355.13 | 5.10 | **69.7x** |
| `cloud_services/secrets_versions_list` | `gcloud secrets versions list db-password` | EXACT (1 req) | EXACT | 327.30 | 4.62 | **70.8x** |
| `cloud_services/secrets_versions_access` | `gcloud secrets versions access 1 --secret=db-password` | EXACT (1 req) | EXACT | 349.89 | 4.53 | **77.3x** |
| `cloud_services/dns_zones_list` | `gcloud dns managed-zones list` | EXACT (1 req) | EXACT | 331.36 | 4.66 | **71.1x** |
| `cloud_services/dns_zones_describe` | `gcloud dns managed-zones describe example-zone` | EXACT (1 req) | EXACT | 344.18 | 5.42 | **63.5x** |
| `cloud_services/kms_keyrings_list` | `gcloud kms keyrings list --location=global` | EXACT (1 req) | EXACT | 331.26 | 4.55 | **72.8x** |
| `cloud_services/kms_keys_list` | `gcloud kms keys list --location=global --keyring=prod-ring` | EXACT (1 req) | EXACT | 331.15 | 4.58 | **72.2x** |
| `cloud_services/sql_instances_list` | `gcloud sql instances list` | EXACT (1 req) | EXACT | 362.36 | 4.53 | **79.9x** |
| `cloud_services/sql_instances_describe` | `gcloud sql instances describe prod-pg` | EXACT (1 req) | EXACT | 340.95 | 5.36 | **63.6x** |
| `cloud_services/sql_databases_list` | `gcloud sql databases list --instance=prod-pg` | EXACT (1 req) | EXACT | 334.59 | 4.51 | **74.2x** |
| `cloud_services/artifacts_repos_list` | `gcloud artifacts repositories list --location=us-central1` | EXACT (1 req) | EXACT | 348.69 | 4.72 | **73.8x** |
| `cloud_services/builds_list` | `gcloud builds list` | EXACT (1 req) | EXACT | 417.89 | 4.70 | **88.9x** |
| `cloud_services/builds_describe` | `gcloud builds describe b-1001` | EXACT (1 req) | EXACT | 391.38 | 5.74 | **68.1x** |
| `cloud_services/container_clusters_list` | `gcloud container clusters list` | EXACT (1 req) | EXACT | 497.32 | 6.11 | **81.5x** |
| `cloud_services/container_clusters_describe` | `gcloud container clusters describe prod-cluster --region=us-central1` | EXACT (1 req) | EXACT | 498.50 | 6.46 | **77.2x** |
| `cloud_services/logging_logs_list` | `gcloud logging logs list` | EXACT (1 req) | EXACT | 330.00 | 4.51 | **73.1x** |
| `cloud_services/logging_sinks_list` | `gcloud logging sinks list` | EXACT (1 req) | EXACT | 347.65 | 4.56 | **76.3x** |
| `mutations_formats_errors/format_csv` | `gcloud projects list --format=csv(projectId,name)` | EXACT (1 req) | EXACT | 335.37 | 4.68 | **71.6x** |
| `mutations_formats_errors/format_yaml` | `gcloud projects list --format=yaml` | EXACT (1 req) | EXACT | 335.03 | 6.16 | **54.4x** |
| `mutations_formats_errors/format_none` | `gcloud projects list --format=none` | EXACT (1 req) | EXACT | 336.78 | 4.64 | **72.6x** |
| `mutations_formats_errors/compute_zones_uri` | `gcloud compute zones list --uri` | EXACT (1 req) | EXACT | 481.00 | 11.91 | **40.4x** |
| `mutations_formats_errors/compute_instances_filter_running` | `gcloud compute instances list --filter=status=RUNNING` | EXACT (1 req) | EXACT | 477.10 | 8.00 | **59.6x** |
| `mutations_formats_errors/compute_networks_json` | `gcloud compute networks list --format=json` | EXACT (1 req) | EXACT | 548.51 | 8.16 | **67.2x** |
| `mutations_formats_errors/pubsub_topics_create` | `gcloud pubsub topics create new-topic` | EXACT (1 req) | EXACT | 426.81 | 5.27 | **81.0x** |
| `mutations_formats_errors/pubsub_topics_delete` | `gcloud pubsub topics delete events` | EXACT (1 req) | EXACT | 339.40 | 4.64 | **73.2x** |
| `mutations_formats_errors/pubsub_topics_publish` | `gcloud pubsub topics publish events --message=hello-rust` | EXACT (1 req) | EXACT | 511.89 | 5.54 | **92.3x** |
| `mutations_formats_errors/iam_sa_create` | `gcloud iam service-accounts create ci-bot --display-name=CI Bot` | EXACT (1 req) | EXACT | 395.52 | 5.41 | **73.1x** |
| `mutations_formats_errors/iam_sa_delete` | `gcloud iam service-accounts delete runner@demo-proj.iam.gserviceaccount.com --quiet` | EXACT (1 req) | EXACT | 335.51 | 5.62 | **59.7x** |
| `mutations_formats_errors/projects_delete_quiet` | `gcloud projects delete beta-proj --quiet` | EXACT (1 req) | EXACT | 356.84 | 4.44 | **80.4x** |
| `mutations_formats_errors/projects_undelete` | `gcloud projects undelete demo-proj` | EXACT (1 req) | EXACT | 389.83 | 4.54 | **85.8x** |
| `mutations_formats_errors/error_404_project_not_found` | `gcloud projects describe does-not-exist-proj` | EXACT (1 req) | EXACT | 294.85 | 4.68 | **63.0x** |
| `declarative_yaml/workflows_list_declarative` | `gcloud workflows list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 334.40 | 4.62 | **72.4x** |
| `declarative_yaml/workflows_describe_declarative` | `gcloud workflows describe my-wf --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 344.71 | 4.50 | **76.6x** |
| `declarative_yaml/active_directory_domains_list_declarative` | `gcloud active-directory domains list --format=json` | EXACT (1 req) | EXACT | 338.09 | 4.60 | **73.4x** |
| `data_services/spanner_instances_list` | `gcloud spanner instances list --format=json` | EXACT (1 req) | EXACT | 341.43 | 4.54 | **75.2x** |
| `data_services/spanner_instances_describe` | `gcloud spanner instances describe prod-spanner` | EXACT (1 req) | EXACT | 348.27 | 5.46 | **63.8x** |
| `data_services/spanner_databases_list` | `gcloud spanner databases list --instance=prod-spanner --format=json` | EXACT (1 req) | EXACT | 345.63 | 4.82 | **71.8x** |
| `data_services/spanner_databases_describe` | `gcloud spanner databases describe orders --instance=prod-spanner` | EXACT (1 req) | EXACT | 350.93 | 5.59 | **62.8x** |
| `data_services/bigtable_instances_list` | `gcloud bigtable instances list --format=json` | EXACT (1 req) | EXACT | 325.05 | 4.72 | **68.9x** |
| `data_services/bigtable_instances_describe` | `gcloud bigtable instances describe bt-prod` | EXACT (1 req) | EXACT | 342.45 | 5.74 | **59.6x** |
| `data_services/bigtable_clusters_list` | `gcloud bigtable clusters list --format=json` | EXACT (1 req) | EXACT | 360.53 | 4.48 | **80.4x** |
| `data_services/firestore_databases_list` | `gcloud firestore databases list --format=json` | EXACT (1 req) | EXACT | 323.43 | 4.45 | **72.7x** |
| `data_services/firestore_databases_describe` | `gcloud firestore databases describe --database=(default)` | EXACT (1 req) | EXACT | 339.18 | 5.45 | **62.3x** |
| `data_services/alloydb_clusters_list` | `gcloud alloydb clusters list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 319.46 | 4.40 | **72.6x** |
| `data_services/alloydb_clusters_describe` | `gcloud alloydb clusters describe alloy-1 --region=us-central1` | EXACT (1 req) | EXACT | 327.79 | 5.85 | **56.0x** |
| `data_services/dataproc_clusters_list` | `gcloud dataproc clusters list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 357.16 | 4.71 | **75.9x** |
| `data_services/dataproc_clusters_describe` | `gcloud dataproc clusters describe spark-1 --region=us-central1` | EXACT (1 req) | EXACT | 362.02 | 5.34 | **67.7x** |
| `data_services/composer_environments_list` | `gcloud composer environments list --locations=us-central1 --format=json` | EXACT (1 req) | EXACT | 349.10 | 4.49 | **77.8x** |
| `data_services/scheduler_jobs_list` | `gcloud scheduler jobs list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 358.90 | 4.63 | **77.5x** |
| `data_services/scheduler_jobs_describe` | `gcloud scheduler jobs describe daily-backup --location=us-central1` | EXACT (1 req) | EXACT | 377.18 | 5.37 | **70.2x** |
| `platform_ai_security/tasks_queues_list` | `gcloud tasks queues list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 368.63 | 4.47 | **82.5x** |
| `platform_ai_security/tasks_queues_describe` | `gcloud tasks queues describe email-queue --location=us-central1` | EXACT (1 req) | EXACT | 348.65 | 5.37 | **64.9x** |
| `platform_ai_security/monitoring_policies_list` | `gcloud monitoring policies list --format=json` | EXACT (1 req) | EXACT | 340.88 | 4.76 | **71.7x** |
| `platform_ai_security/monitoring_channels_list_beta` | `gcloud beta monitoring channels list --format=json` | EXACT (1 req) | EXACT | 351.67 | 4.53 | **77.6x** |
| `platform_ai_security/deploy_pipelines_list` | `gcloud deploy delivery-pipelines list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 349.47 | 4.51 | **77.5x** |
| `platform_ai_security/eventarc_triggers_list` | `gcloud eventarc triggers list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 343.27 | 4.42 | **77.8x** |
| `platform_ai_security/redis_instances_list` | `gcloud redis instances list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 336.14 | 4.86 | **69.1x** |
| `platform_ai_security/redis_instances_describe` | `gcloud redis instances describe cache-1 --region=us-central1` | EXACT (1 req) | EXACT | 340.27 | 5.65 | **60.2x** |
| `platform_ai_security/memcache_instances_list` | `gcloud memcache instances list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 329.51 | 4.33 | **76.0x** |
| `platform_ai_security/filestore_instances_describe` | `gcloud filestore instances describe nfs-1 --zone=us-central1-a` | EXACT (1 req) | EXACT | 344.61 | 5.16 | **66.8x** |
| `platform_ai_security/app_describe` | `gcloud app describe` | EXACT (1 req) | EXACT | 359.33 | 5.17 | **69.6x** |
| `platform_ai_security/ai_custom_jobs_list` | `gcloud ai custom-jobs list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 410.48 | 5.04 | **81.4x** |
| `platform_ai_security/ai_models_list` | `gcloud ai models list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 400.85 | 4.84 | **82.8x** |
| `platform_ai_security/ai_endpoints_list` | `gcloud ai endpoints list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 418.58 | 4.77 | **87.8x** |
| `platform_ai_security/org_policies_list` | `gcloud org-policies list --project=demo-proj --format=json` | EXACT (1 req) | EXACT | 314.13 | 4.31 | **73.0x** |
| `platform_ai_security/privateca_pools_list` | `gcloud privateca pools list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 328.53 | 4.50 | **73.0x** |
| `platform_ai_security/api_gateway_apis_list` | `gcloud api-gateway apis list --format=json` | EXACT (1 req) | EXACT | 330.85 | 4.55 | **72.7x** |
| `storage_and_tracks/beta_projects_list` | `gcloud beta projects list` | EXACT (1 req) | EXACT | 335.04 | 4.54 | **73.7x** |
| `storage_and_tracks/alpha_projects_describe` | `gcloud alpha projects describe demo-proj` | EXACT (1 req) | EXACT | 338.56 | 5.29 | **63.9x** |
| `storage_and_tracks/beta_compute_zones_list` | `gcloud beta compute zones list` | EXACT (1 req) | EXACT | 513.81 | 8.61 | **59.7x** |
| `storage_and_tracks/container_clusters_get_credentials` | `gcloud container clusters get-credentials prod-cluster --region=us-central1` | EXACT (1 req) | EXACT | 470.26 | 6.30 | **74.6x** |
| `real_world_fidelity/iam_sa_list_proto3_json` | `gcloud iam service-accounts list --format=json` | EXACT (1 req) | EXACT | 322.34 | 5.82 | **55.3x** |
| `real_world_fidelity/iam_sa_list_proto3_table` | `gcloud iam service-accounts list` | EXACT (1 req) | EXACT | 329.52 | 5.44 | **60.6x** |
| `real_world_fidelity/logging_logs_list_json` | `gcloud logging logs list --format=json` | EXACT (1 req) | EXACT | 327.55 | 4.41 | **74.3x** |
| `real_world_fidelity/org_policies_list_missing_scope` | `gcloud org-policies list --format=json` | local | EXACT | 242.18 | 1.90 | **127.3x** |
| `real_world_fidelity/projects_describe_retry_429` | `gcloud projects describe flaky-429-proj --format=json` | EXACT (2 req) | EXACT | 1335.63 | 1005.32 | **1.3x** |
| `real_world_fidelity/projects_describe_retry_503` | `gcloud projects describe flaky-503-proj --format=json` | EXACT (2 req) | EXACT | 2360.81 | 1005.49 | **2.3x** |
| `real_world_fidelity/billing_project_describe_disabled` | `gcloud billing projects describe billing-disabled-proj --format=json` | EXACT (1 req) | EXACT | 322.68 | 4.39 | **73.6x** |
| `real_world_fidelity/kms_keyrings_billing_disabled_400` | `gcloud kms keyrings list --project=billing-disabled-proj --location=global --format=json` | EXACT (1 req) | EXACT | 325.78 | 5.07 | **64.2x** |
| `real_world_fidelity/alloydb_clusters_billing_disabled_403` | `gcloud alloydb clusters list --project=billing-disabled-proj --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 342.86 | 4.85 | **70.7x** |
| `pagination_auth_formats/services_list_paginated_2req_keepalive` | `gcloud services list --page-size=1 --format=json` | EXACT (2 req) | EXACT | 330.74 | 4.70 | **70.4x** |
| `pagination_auth_formats/services_list_paginated_early_limit` | `gcloud services list --page-size=1 --limit=1 --format=json` | EXACT (1 req) | EXACT | 340.50 | 4.36 | **78.0x** |
| `pagination_auth_formats/projects_list_paginated_all` | `gcloud projects list --page-size=2 --format=json` | EXACT (1 req) | EXACT | 355.47 | 4.37 | **81.3x** |
| `pagination_auth_formats/projects_list_paginated_early_limit` | `gcloud projects list --page-size=2 --limit=2 --format=json` | EXACT (1 req) | EXACT | 326.59 | 4.38 | **74.5x** |
| `pagination_auth_formats/pubsub_list_with_quota_project_header` | `gcloud pubsub topics list --format=json` | EXACT (1 req) | EXACT | 333.60 | 4.51 | **74.0x** |
| `pagination_auth_formats/format_value_multi_col` | `gcloud projects list --format=value(projectId,name)` | EXACT (1 req) | EXACT | 330.47 | 4.41 | **74.9x** |
| `pagination_auth_formats/format_csv_multi_col` | `gcloud projects list --format=csv(projectId,name)` | EXACT (1 req) | EXACT | 350.06 | 4.38 | **79.9x** |
| `pagination_auth_formats/format_list_bullet` | `gcloud projects list --format=list(projectId)` | EXACT (1 req) | EXACT | 322.82 | 4.61 | **70.0x** |
| `pagination_auth_formats/format_text_key_val` | `gcloud projects describe demo-proj --format=text(projectId,name)` | EXACT (1 req) | EXACT | 344.70 | 4.35 | **79.2x** |
| `pagination_auth_formats/format_flattened` | `gcloud projects describe demo-proj --format=flattened(projectId,name)` | EXACT (1 req) | EXACT | 354.32 | 4.48 | **79.1x** |
| `pagination_auth_formats/format_get_single` | `gcloud projects describe demo-proj --format=get(projectId)` | EXACT (1 req) | EXACT | 347.58 | 4.36 | **79.7x** |
| `pagination_auth_formats/sort_by_reverse_project_id` | `gcloud projects list --sort-by=~projectId --format=value(projectId)` | EXACT (1 req) | EXACT | 349.01 | 4.42 | **78.9x** |
| `pagination_auth_formats/filter_compound_or` | `gcloud projects list --filter=projectId=alpha-proj OR projectId=beta-proj --format=value(projectId)` | EXACT (1 req) | EXACT | 340.97 | 4.47 | **76.3x** |
| `pagination_auth_formats/compute_instances_flatten_nics` | `gcloud compute instances list --flatten=networkInterfaces[] --format=value(name,networkInterfaces.networkIP)` | EXACT (1 req) | EXACT | 497.98 | 8.51 | **58.5x** |
| `discrepancy_report_fixes/unrecognized_flag_rejected_exit_2` | `gcloud projects list --not-a-real-flag` | local | EXACT | 276.35 | 1.87 | **147.6x** |
| `discrepancy_report_fixes/compute_routers_list_aggregated` | `gcloud compute routers list --format=json` | EXACT (1 req) | EXACT | 467.21 | 8.23 | **56.8x** |
| `discrepancy_report_fixes/artifacts_repos_list_all_locations` | `gcloud artifacts repositories list --format=json` | EXACT (2 req) | EXACT | 366.31 | 7.30 | **50.2x** |
| `discrepancy_report_fixes/storage_ls_empty_project_exits_1` | `gcloud storage ls --project=empty-storage-proj` | EXACT (1 req) | EXACT | 460.31 | 4.79 | **96.0x** |
| `discrepancy_report_fixes/monitoring_channels_ga_rejected_exit_2` | `gcloud monitoring channels list --format=json` | local | EXACT | 251.00 | 2.16 | **116.0x** |
| `discrepancy_report_fixes/config_get_value_unknown_prop_exit_1` | `gcloud config get-value core/nonexistent_prop` | local | EXACT | 271.27 | 1.68 | **161.3x** |
| `discrepancy_report_fixes/projects_get_iam_policy_urlsafe_etag` | `gcloud projects get-iam-policy demo-proj --format=json` | EXACT (1 req) | EXACT | 385.55 | 4.57 | **84.3x** |
| `discrepancy_report_fixes/artifacts_locations_list_projected_json` | `gcloud artifacts locations list --format=json` | EXACT (1 req) | EXACT | 345.81 | 4.98 | **69.4x** |
| `discrepancy_report_fixes/compute_project_info_quota_floats` | `gcloud compute project-info describe --format=json` | EXACT (1 req) | EXACT | 534.72 | 8.70 | **61.5x** |
| `discrepancy_report_fixes/format_table_unicode_box` | `gcloud compute zones list --format=table[box](name,status)` | EXACT (1 req) | EXACT | 570.36 | 8.57 | **66.5x** |
| `discrepancy_report_fixes/format_flattened_bare_sorted_aligned` | `gcloud projects describe demo-proj --format=flattened` | EXACT (1 req) | EXACT | 365.51 | 4.56 | **80.1x** |
| `version_help_errors/version_flag_exact` | `gcloud --version` | local | EXACT | 333.14 | 1.47 | **226.5x** |
| `version_help_errors/version_cmd_exact` | `gcloud version` | local | EXACT | 337.17 | 1.61 | **209.2x** |
| `version_help_errors/version_json_exact` | `gcloud version --format=json` | local | EXACT | 342.73 | 1.44 | **237.8x** |
| `version_help_errors/projects_list_help_exact` | `gcloud projects list --help` | local | EXACT | 354.29 | 1.98 | **179.1x** |
| `version_help_errors/projects_describe_help_exact` | `gcloud projects describe --help` | local | EXACT | 332.12 | 2.17 | **153.4x** |
| `version_help_errors/projects_group_help_exact` | `gcloud projects --help` | local | EXACT | 404.86 | 1.77 | **228.3x** |
| `version_help_errors/help_subcommand_projects_list_exact` | `gcloud help projects list` | local | EXACT | 346.75 | 1.92 | **180.9x** |
| `version_help_errors/storage_buckets_list_help_exact` | `gcloud storage buckets list --help` | local | EXACT | 478.39 | 2.88 | **166.1x** |
| `version_help_errors/bare_gcloud_exit_2` | `gcloud ` | local | EXACT | 612.09 | 1.64 | **374.1x** |
| `version_help_errors/invalid_top_level_command_exit_2` | `gcloud not-a-real-command` | local | EXACT | 697.41 | 1.66 | **420.4x** |
| `version_help_errors/projects_describe_missing_arg_exit_2_exact` | `gcloud projects describe` | local | EXACT | 297.56 | 1.91 | **156.2x** |
| `version_help_errors/projects_missing_subcmd_exit_2_exact` | `gcloud projects` | local | EXACT | 390.00 | 2.14 | **182.3x** |
| `version_help_errors/config_missing_subcmd_exit_2_exact` | `gcloud config` | local | EXACT | 348.35 | 2.01 | **173.5x** |
| `version_help_errors/projects_invalid_subcmd_exit_2_exact` | `gcloud projects not-a-real-subcmd` | local | EXACT | 415.34 | 1.90 | **218.3x** |
| `version_help_errors/empty_list_stderr_storage_buckets` | `gcloud storage buckets list --project=empty-storage-proj` | EXACT (1 req) | EXACT | 462.18 | 4.67 | **99.0x** |
| `version_help_errors/empty_list_stderr_config_configurations_filtered` | `gcloud config configurations list --filter=name=nonexistent-xyz` | local | EXACT | 288.25 | 1.95 | **148.0x** |
| `deep_parity_extensions/compute_regions_list_quota_table` | `gcloud compute regions list` | EXACT (1 req) | EXACT | 509.18 | 8.50 | **59.9x** |
| `deep_parity_extensions/iam_roles_describe_long_yaml_wrap` | `gcloud iam roles describe roles/editor` | EXACT (1 req) | EXACT | 330.95 | 6.58 | **50.3x** |
| `deep_parity_extensions/config_list_all_core_section` | `gcloud config list --all core/` | local | EXACT | 347.83 | 1.79 | **194.2x** |
| `deep_parity_extensions/config_list_all_core_json` | `gcloud config list --all core/ --format=json` | local | EXACT | 317.83 | 1.83 | **174.0x** |
| `deep_parity_extensions/config_list_all_compute_section` | `gcloud config list --all compute/` | local | EXACT | 309.35 | 1.83 | **169.2x** |
| `deep_parity_extensions/config_list_all_missing_slash_exit_1` | `gcloud config list --all core` | local | EXACT | 279.01 | 1.75 | **159.8x** |
| `deep_parity_extensions/config_set_unknown_prop_exit_1` | `gcloud config set core/nonexistent_prop foo` | local | EXACT | 316.95 | 1.73 | **183.4x** |
| `deep_parity_extensions/config_unset_unknown_prop_exit_1` | `gcloud config unset core/nonexistent_prop` | local | EXACT | 266.24 | 1.63 | **163.7x** |
| `deep_parity_extensions/config_set_missing_args_exit_2` | `gcloud config set` | local | EXACT | 300.69 | 1.56 | **193.1x** |
| `deep_parity_extensions/config_unset_missing_args_exit_2` | `gcloud config unset` | local | EXACT | 254.60 | 1.54 | **165.8x** |
| `deep_parity_extensions/config_get_missing_args_exit_2` | `gcloud config get` | local | EXACT | 248.31 | 1.46 | **169.7x** |
| `deep_parity_extensions/config_configurations_describe_missing_exit_1` | `gcloud config configurations describe nonexistent_cfg` | local | EXACT | 270.50 | 1.39 | **194.2x** |
| `deep_parity_extensions/topic_formats_exact` | `gcloud topic formats` | local | EXACT | 369.27 | 1.78 | **207.9x** |
| `deep_parity_extensions/topic_filters_exact` | `gcloud topic filters` | local | EXACT | 469.53 | 2.03 | **231.6x** |
| `deep_parity_extensions/short_help_projects_list` | `gcloud projects list -h` | local | EXACT | 257.50 | 1.86 | **138.3x** |
| `deep_parity_extensions/short_help_projects_group` | `gcloud projects -h` | local | EXACT | 334.24 | 1.74 | **192.2x** |
| `deep_parity_extensions/short_help_projects_describe` | `gcloud projects describe -h` | local | EXACT | 266.78 | 2.00 | **133.3x** |
| `deep_parity_extensions/short_help_config_set` | `gcloud config set -h` | local | EXACT | 296.52 | 2.28 | **129.8x** |
| `deep_parity_extensions/projects_list_regex_filter` | `gcloud projects list --filter=projectId~^demo- --format=value(projectId)` | EXACT (1 req) | EXACT | 339.48 | 4.51 | **75.2x** |
| `deep_parity_extensions/projects_list_no_user_output_enabled` | `gcloud projects list --no-user-output-enabled` | EXACT (1 req) | EXACT | 342.68 | 4.36 | **78.7x** |
| `deep_parity_extensions/config_list_no_user_output_enabled` | `gcloud config list --no-user-output-enabled` | local | EXACT | 293.31 | 1.62 | **180.7x** |
| `deep_parity_extensions/projects_list_text_projected_exact` | `gcloud projects list --format=text(projectId,name)` | EXACT (1 req) | EXACT | 352.64 | 4.44 | **79.4x** |
| `deep_parity_extensions/projects_list_flattened_projected_exact` | `gcloud projects list --format=flattened(projectId,name)` | EXACT (1 req) | EXACT | 337.85 | 4.32 | **78.1x** |
| `deep_parity_extensions/info_basic_version_value` | `gcloud info --format=value(basic.version)` | local | EXACT | 305.57 | 1.86 | **163.9x** |
| `deep_parity_extensions/info_config_active_name_value` | `gcloud info --format=value(config.active_config_name)` | local | EXACT | 304.46 | 1.78 | **170.6x** |
| `deep_parity_extensions/info_config_universe_domain_value` | `gcloud info --format=value(config.universe_domain)` | local | EXACT | 336.53 | 1.76 | **190.7x** |
| `adversarial_and_emulator_parity/unknown_short_flag_exit_2` | `gcloud projects list -z` | local | EXACT | 281.51 | 1.72 | **163.3x** |
| `adversarial_and_emulator_parity/invalid_verbosity_exit_2` | `gcloud projects list --verbosity=bogus` | local | EXACT | 265.68 | 1.82 | **145.6x** |
| `adversarial_and_emulator_parity/limit_on_non_list_exit_2` | `gcloud projects describe demo-proj --limit=1` | local | EXACT | 257.06 | 1.76 | **146.0x** |
| `adversarial_and_emulator_parity/invalid_filter_unbalanced_paren_exit_1` | `gcloud projects list --filter=(projectId=demo-proj` | local | EXACT | 301.16 | 1.70 | **177.3x** |
| `adversarial_and_emulator_parity/invalid_format_unknown_exit_1` | `gcloud projects list --format=bogusformat()` | local | EXACT | 300.75 | 1.81 | **165.9x** |
| `adversarial_and_emulator_parity/filter_spaced_operator_exact` | `gcloud services list --filter=config.name = compute.googleapis.com --format=value(config.name)` | EXACT (1 req) | EXACT | 316.24 | 4.42 | **71.6x** |
| `adversarial_and_emulator_parity/filter_wildcard_colon_exact` | `gcloud services list --filter=config.name:comp* --format=value(config.name)` | EXACT (1 req) | EXACT | 317.35 | 4.77 | **66.6x** |
| `adversarial_and_emulator_parity/filter_regex_escape_digits_exact` | `gcloud projects list --filter=projectNumber ~ "^123\d+" --format=value(projectId)` | EXACT (1 req) | EXACT | 346.06 | 4.83 | **71.7x** |
| `adversarial_and_emulator_parity/filter_in_list_syntax_exact` | `gcloud services list --filter=config.name=(compute.googleapis.com, iam.googleapis.com) --format=value(config.name)` | EXACT (1 req) | EXACT | 337.59 | 4.60 | **73.4x** |
| `adversarial_and_emulator_parity/filter_negative_literal_after_op_exact` | `gcloud services list --filter=config.name = compute.googleapis.com AND config.name != -compute --format=value(config.name)` | EXACT (1 req) | EXACT | 338.20 | 4.47 | **75.6x** |
| `adversarial_and_emulator_parity/format_json_projection_exact` | `gcloud projects list --limit=2 --format=json(projectId,name)` | EXACT (1 req) | EXACT | 341.93 | 4.42 | **77.3x** |
| `adversarial_and_emulator_parity/format_yaml_projection_exact` | `gcloud projects list --limit=1 --format=yaml(projectId)` | EXACT (1 req) | EXACT | 360.28 | 5.25 | **68.6x** |
| `adversarial_and_emulator_parity/format_boxed_table_with_title_exact` | `gcloud projects list --limit=2 --format=table[box,title='Projects'](projectId,name)` | EXACT (1 req) | EXACT | 343.50 | 4.39 | **78.3x** |
| `adversarial_and_emulator_parity/format_quoted_bracket_in_title_exact` | `gcloud projects list --limit=1 --format=table[title='a]b'](projectId)` | EXACT (1 req) | EXACT | 324.75 | 4.34 | **74.8x** |
| `adversarial_and_emulator_parity/config_list_single_property_exact` | `gcloud config list core/project` | local | EXACT | 325.36 | 1.70 | **191.6x** |
| `adversarial_and_emulator_parity/config_list_unset_single_property_exact` | `gcloud config list core/project` | local | EXACT | 306.27 | 1.82 | **168.2x** |
| `adversarial_and_emulator_parity/config_list_unqualified_property_exact` | `gcloud config list project` | local | EXACT | 305.31 | 1.78 | **171.8x** |
| `adversarial_and_emulator_parity/config_list_no_all_exact` | `gcloud config list --no-all` | local | EXACT | 308.26 | 1.59 | **193.5x** |
| `adversarial_and_emulator_parity/config_list_no_quiet_exit_2` | `gcloud config list --no-quiet` | local | EXACT | 256.65 | 1.74 | **147.8x** |
| `adversarial_and_emulator_parity/config_set_invalid_bool_exit_1` | `gcloud config set core/disable_usage_reporting notabool` | local | EXACT | 336.46 | 1.72 | **195.3x** |
| `adversarial_and_emulator_parity/config_configurations_delete_missing_arg_exit_2` | `gcloud config configurations delete` | local | EXACT | 265.07 | 1.62 | **163.3x** |
| `adversarial_and_emulator_parity/spanner_instances_list_default_table_exact` | `gcloud spanner instances list` | EXACT (1 req) | EXACT | 332.47 | 4.74 | **70.1x** |
| `adversarial_and_emulator_parity/spanner_databases_list_default_table_exact` | `gcloud spanner databases list --instance=prod-spanner` | EXACT (1 req) | EXACT | 352.33 | 4.70 | **75.0x** |
| `adversarial_and_emulator_parity/beta_compute_zones_list_api_version_exact` | `gcloud beta compute zones list --limit=2 --format=json` | EXACT (1 req) | EXACT | 467.43 | 7.85 | **59.5x** |
| `adversarial_and_emulator_parity/iam_roles_list_project_flag_exact` | `gcloud iam roles list --project=demo-proj --format=json` | EXACT (1 req) | EXACT | 337.67 | 5.59 | **60.4x** |
| `adversarial_and_emulator_parity/storage_buckets_list_display_schema_json` | `gcloud storage buckets list --format=json` | EXACT (1 req) | EXACT | 463.39 | 4.82 | **96.1x** |
| `adversarial_and_emulator_parity/storage_buckets_describe_display_schema_json` | `gcloud storage buckets describe gs://demo-bucket-1 --format=json` | EXACT (1 req) | EXACT | 442.29 | 6.78 | **65.3x** |
| `round3_adversarial_parity/format_config_ini_exact` | `gcloud projects list --limit=1 --format=config(projectId,name)` | EXACT (1 req) | EXACT | 366.53 | 4.19 | **87.5x** |
| `round3_adversarial_parity/format_value_terminator_exact` | `gcloud projects list --limit=2 --format=value[terminator=','](projectId)` | EXACT (1 req) | EXACT | 343.29 | 4.56 | **75.3x** |
| `round3_adversarial_parity/format_table_no_pad_exact` | `gcloud projects list --limit=2 --format=table[no-pad](projectId,name)` | EXACT (1 req) | EXACT | 344.34 | 4.42 | **77.9x** |
| `round3_adversarial_parity/format_table_space_before_proj_exact` | `gcloud projects list --limit=2 --format=table[no-heading] (projectId,name)` | EXACT (1 req) | EXACT | 334.46 | 4.22 | **79.3x** |
| `round3_adversarial_parity/format_json_with_transform_exact` | `gcloud projects list --limit=1 --format=json(projectId.upper())` | EXACT (1 req) | EXACT | 339.26 | 4.47 | **75.9x** |
| `round3_adversarial_parity/format_yesno_positional_exact` | `gcloud services list --limit=2 --format=value(config.name.yesno('Y','N'))` | EXACT (1 req) | EXACT | 351.95 | 4.61 | **76.4x** |
| `round3_adversarial_parity/format_slice_string_chars_exact` | `gcloud projects list --limit=1 --format=value(projectId.slice(0:4))` | EXACT (1 req) | EXACT | 336.29 | 4.42 | **76.0x** |
| `round3_adversarial_parity/format_slice_negative_index_exact` | `gcloud projects list --limit=1 --format=value(projectId.slice(-4:))` | EXACT (1 req) | EXACT | 368.11 | 4.52 | **81.4x** |
| `round3_adversarial_parity/format_bare_table_empty_proj_exit_1` | `gcloud projects list --limit=1 --format=table` | local | EXACT | 286.59 | 1.84 | **155.9x** |
| `round3_adversarial_parity/format_bare_csv_empty_proj_exit_1` | `gcloud projects list --limit=1 --format=csv` | local | EXACT | 361.40 | 3.95 | **91.4x** |
| `round3_adversarial_parity/format_bare_value_empty_proj_exit_1` | `gcloud projects list --limit=1 --format=value` | local | EXACT | 306.38 | 1.84 | **166.7x** |
| `round3_adversarial_parity/filter_mixed_and_or_unparenthesized_exit_1` | `gcloud services list --filter=config.name=a AND config.name=b OR config.name=c` | local | EXACT | 281.15 | 1.93 | **145.5x** |
| `round3_adversarial_parity/filter_double_equals_exit_1` | `gcloud services list --filter=config.name==compute.googleapis.com` | local | EXACT | 301.63 | 1.75 | **171.9x** |
| `round3_adversarial_parity/filter_not_equal_in_list_exit_1` | `gcloud services list --filter=config.name!=(compute.googleapis.com,iam.googleapis.com)` | local | EXACT | 307.27 | 1.73 | **177.2x** |
| `round3_adversarial_parity/filter_invalid_regex_exit_1` | `gcloud services list --filter=config.name~[invalid` | local | EXACT | 282.49 | 1.82 | **154.9x** |
| `round3_adversarial_parity/filter_equals_no_wildcard_glob_exact` | `gcloud services list --filter=config.name=comp* --format=value(config.name)` | EXACT (1 req) | EXACT | 315.80 | 4.60 | **68.7x** |
| `round3_adversarial_parity/unknown_command_help_flag_exit_2` | `gcloud definitely-not-a-command --help` | local | EXACT | 605.86 | 1.52 | **399.4x** |
| `round3_adversarial_parity/unknown_command_short_help_exit_2` | `gcloud definitely-not-a-command -h` | local | EXACT | 594.80 | 1.63 | **364.5x** |
| `round3_adversarial_parity/unknown_topic_exit_2` | `gcloud topic definitely-not-a-topic` | local | EXACT | 331.26 | 1.81 | **182.8x** |
| `round3_adversarial_parity/bare_beta_track_exit_2` | `gcloud beta` | local | EXACT | 568.13 | 1.71 | **332.8x** |
| `round3_adversarial_parity/missing_flag_value_before_next_flag_exit_2` | `gcloud projects list --project --format=json` | local | EXACT | 253.51 | 1.23 | **206.4x** |
| `round3_adversarial_parity/config_set_none_configuration_exit_1` | `gcloud config set core/project demo-proj --configuration=NONE` | local | EXACT | 316.37 | 1.52 | **208.3x** |
| `round3_adversarial_parity/config_list_page_size_rejected_exit_2` | `gcloud config list --page-size=5` | local | EXACT | 259.44 | 1.41 | **184.7x** |
| `round3_adversarial_parity/auth_list_uri_rejected_exit_2` | `gcloud auth list --uri` | local | EXACT | 237.05 | 1.72 | **137.5x** |
| `round3_adversarial_parity/auth_list_filter_account_exact` | `gcloud auth list --filter-account=nonexistent@example.com --format=json` | local | EXACT | 286.90 | 1.64 | **175.5x** |
| `round3_adversarial_parity/topic_configurations_bullets_exact` | `gcloud topic configurations` | local | EXACT | 743.57 | 1.98 | **375.9x** |
| `round3_adversarial_parity/help_config_set_bullets_exact` | `gcloud help config set` | local | EXACT | 724.81 | 2.41 | **300.5x** |
| `round3_adversarial_parity/projects_list_client_side_number_filter_exact` | `gcloud projects list --filter=projectNumber>200000000000 --format=value(projectId)` | EXACT (1 req) | EXACT | 340.49 | 4.55 | **74.8x** |
| `round3_adversarial_parity/edge_cache_removed_location_flag_rejected_exit_2` | `gcloud edge-cache keysets list --location=us-central1 --format=json` | local | EXACT | 322.15 | 2.11 | **152.8x** |
| `round3_adversarial_parity/edge_cache_keysets_list_global_wire_exact` | `gcloud edge-cache keysets list --format=json` | EXACT (1 req) | EXACT | 376.76 | 4.98 | **75.6x** |
| `round3_adversarial_parity/pubsub_lite_operations_list_regional_and_project_num_wire_exact` | `gcloud pubsub lite-operations list --location=us-central1 --format=json` | EXACT (2 req) | EXACT | 354.20 | 6.87 | **51.6x** |
| `round3_adversarial_parity/beyondcorp_operations_list_missing_location_exit_2` | `gcloud beyondcorp operations list --format=json` | local | EXACT | 275.19 | 2.11 | **130.2x** |
| `round3_adversarial_parity/pam_entitlements_list_missing_location_exit_2` | `gcloud pam entitlements list --format=json` | local | EXACT | 285.44 | 2.19 | **130.5x** |
| `round3_adversarial_parity/iam_sa_keys_list_managed_by_user_exact` | `gcloud iam service-accounts keys list --iam-account=runner@demo-proj.iam.gserviceaccount.com --managed-by=user --format=json` | EXACT (1 req) | EXACT | 327.75 | 6.28 | **52.2x** |
| `round3_adversarial_parity/iam_sa_keys_delete_exact` | `gcloud iam service-accounts keys delete abcdef1234567890 --iam-account=runner@demo-proj.iam.gserviceaccount.com --quiet` | EXACT (1 req) | EXACT | 329.71 | 5.71 | **57.8x** |
| `round3_adversarial_parity/projects_add_iam_policy_binding_with_condition_exact` | `gcloud projects add-iam-policy-binding demo-proj --member=serviceAccount:runner@demo-proj.iam.gserviceaccount.com --role=roles/logging.viewer --condition=expression=request.time < timestamp("2027-01-01T00:00:00Z"),title=parity-temp-cond --format=json` | EXACT (2 req) | EXACT | 438.94 | 6.80 | **64.6x** |
| `round3_adversarial_parity/projects_add_iam_policy_binding_basic_role_condition_rejected_exact` | `gcloud projects add-iam-policy-binding demo-proj --member=serviceAccount:runner@demo-proj.iam.gserviceaccount.com --role=roles/viewer --condition=expression=request.time < timestamp("2027-01-01T00:00:00Z"),title=parity-temp-cond` | local | EXACT | 304.31 | 1.76 | **172.8x** |
| `round3_adversarial_parity/projects_remove_iam_policy_binding_exact` | `gcloud projects remove-iam-policy-binding demo-proj --member=user:admin@example.com --role=roles/owner --format=json` | EXACT (2 req) | EXACT | 447.76 | 6.87 | **65.1x** |
| `round3_adversarial_parity/format_unquoted_value_terminator_comma_exit_1` | `gcloud config list --format=value[terminator=,](core.project)` | local | EXACT | 298.86 | 1.47 | **203.0x** |
| `round3_adversarial_parity/dataflow_jobs_list_no_region_warning_exact` | `gcloud dataflow jobs list --format=json` | EXACT (1 req) | EXACT | 358.11 | 4.47 | **80.1x** |
| `round4_adversarial_parity/format_list_two_columns_multiline` | `gcloud config list --format=list(core.project,compute.region)` | local | EXACT | 316.03 | 1.68 | **188.2x** |
| `round4_adversarial_parity/format_text_config_leaf_keys` | `gcloud config list --format=text(core.project,compute.region)` | local | EXACT | 320.87 | 1.80 | **178.0x** |
| `round4_adversarial_parity/format_flattened_config_leaf_keys` | `gcloud config list --format=flattened(core.project,compute.region)` | local | EXACT | 318.61 | 1.75 | **182.0x** |
| `round4_adversarial_parity/format_text_custom_label` | `gcloud config list --format=text(core.project:label=my_proj,compute.region)` | local | EXACT | 293.18 | 1.78 | **164.6x** |
| `round4_adversarial_parity/format_object_python_repr` | `gcloud config list core/project --format=object` | local | EXACT | 285.25 | 1.76 | **161.8x** |
| `round4_adversarial_parity/projection_firstof_chained_upper` | `gcloud config list --format=value(firstof(core.missing, compute.zone).upper())` | local | EXACT | 316.93 | 1.78 | **178.0x** |
| `round4_adversarial_parity/config_list_bare_section_without_slash_exit_1` | `gcloud config list compute` | local | EXACT | 272.53 | 1.61 | **169.7x** |
| `round4_adversarial_parity/info_basic_operating_system_json` | `gcloud info --format=json(basic.operating_system)` | local | EXACT | 371.34 | 2.03 | **183.1x** |
| `round4_adversarial_parity/config_list_empty_format_uses_default` | `gcloud config list --format=` | local | EXACT | 317.08 | 1.63 | **194.5x** |
| `round4_adversarial_parity/filter_grouped_leading_dash_not` | `gcloud projects list --filter=(-name~^Beta) --format=value(projectId)` | EXACT (1 req) | EXACT | 335.86 | 4.61 | **72.8x** |
| `round4_adversarial_parity/format_disable_with_projection` | `gcloud config list --format=disable(core.project)` | local | EXACT | 304.59 | 1.68 | **181.3x** |
| `round4_adversarial_parity/config_list_with_quiet_flag` | `gcloud config list --quiet` | local | EXACT | 315.83 | 1.71 | **185.0x** |
| `round4_adversarial_parity/version_with_extra_flag_matches_python` | `gcloud --version --not-a-real-flag` | local | EXACT | 301.73 | 1.61 | **186.8x** |
| `round4_adversarial_parity/bare_topic_exit_2` | `gcloud topic` | local | EXACT | 291.86 | 2.40 | **121.5x** |
| `round4_adversarial_parity/projects_describe_positional_help` | `gcloud projects describe demo-proj --help` | local | EXACT | 310.45 | 1.86 | **167.0x** |
| `round4_adversarial_parity/projects_list_repeated_sort_by_last_wins` | `gcloud projects list --sort-by=projectId --sort-by=~projectId --format=value(projectId)` | EXACT (1 req) | EXACT | 356.30 | 4.43 | **80.4x** |
| `round4_adversarial_parity/filter_quoted_double_equals_valid` | `gcloud projects list --filter=name="a==b" --format=value(projectId)` | EXACT (1 req) | EXACT | 333.11 | 4.51 | **73.9x** |
| `round4_adversarial_parity/filter_empty_parens_noop` | `gcloud projects list --filter=()` | EXACT (1 req) | EXACT | 330.64 | 4.38 | **75.5x** |
| `round4_adversarial_parity/filter_dangling_or_exit_1` | `gcloud projects list --filter=projectId=demo-proj OR` | local | EXACT | 276.70 | 1.83 | **150.9x** |
| `round5_adversarial_parity/config_set_core_http_timeout` | `gcloud config set core/http_timeout 120` | local | EXACT | 310.98 | 2.27 | **136.7x** |
| `round5_adversarial_parity/config_list_unknown_section_exit_1` | `gcloud config list bogus/` | local | EXACT | 284.53 | 1.68 | **169.7x** |
| `round5_adversarial_parity/beta_version_rejected_exit_2` | `gcloud beta --version` | local | EXACT | 250.25 | 1.35 | **185.1x** |
| `round5_adversarial_parity/alpha_version_invalid_choice_exit_2` | `gcloud alpha version` | local | EXACT | 536.28 | 1.38 | **387.8x** |
| `round5_adversarial_parity/project_short_flag_value_rejected_exit_2` | `gcloud --project -h version` | local | EXACT | 536.08 | 1.12 | **480.4x** |
| `round5_adversarial_parity/format_slice_single_index` | `gcloud projects list --limit=1 --format=value(projectId.slice(1))` | EXACT (1 req) | EXACT | 317.47 | 4.56 | **69.7x** |
| `round5_adversarial_parity/format_default_modifier_box` | `gcloud projects list --limit=1 --format=[box]` | EXACT (1 req) | EXACT | 340.96 | 4.67 | **73.0x** |
| `round5_adversarial_parity/format_flattened_nested_object` | `gcloud config list --format=flattened(core)` | local | EXACT | 313.35 | 1.61 | **194.5x** |
| `round5_adversarial_parity/format_config_export` | `gcloud config list --format=config[export]` | local | EXACT | 309.69 | 1.74 | **177.8x** |
| `round5_adversarial_parity/version_empty_format_default` | `gcloud version --format=` | local | EXACT | 291.44 | 1.63 | **179.2x** |
| `round5_adversarial_parity/filter_utf8_unquoted_non_ascii` | `gcloud config configurations list --filter=name=café --format=json` | local | EXACT | 301.07 | 1.74 | **172.7x** |
| `round5_adversarial_parity/filter_adjacent_trailing_equals_term` | `gcloud config configurations list --filter=name!=foo= name=default --format=value(name)` | local | EXACT | 314.44 | 1.72 | **182.9x** |
| `round5_adversarial_parity/filter_escaped_quote_double_equals` | `gcloud config configurations list --filter=name="a\"==b" --format=json` | local | EXACT | 308.25 | 1.57 | **196.2x** |
| `round5_adversarial_parity/filter_lt_list_rejected_exit_1` | `gcloud projects list --filter=projectId<(1)` | local | EXACT | 290.72 | 1.71 | **170.3x** |
| `round5_adversarial_parity/filter_empty_in_list_matches_zero` | `gcloud projects list --filter=projectId=() --format=json` | EXACT (1 req) | EXACT | 344.55 | 4.48 | **77.0x** |
| `round5_adversarial_parity/firstof_method_chained` | `gcloud config list --format=value(core.firstof(missing, project))` | local | EXACT | 310.94 | 1.72 | **180.6x** |
| `round5_adversarial_parity/meridian_ga_rejected_exit_2` | `gcloud meridian` | local | EXACT | 599.34 | 2.10 | **285.3x** |
| `round5_adversarial_parity/compute_machine_types_memory_gb` | `gcloud compute machine-types list --zones=us-central1-a` | EXACT (1 req) | EXACT | 462.81 | 8.31 | **55.7x** |
| `round6_adversarial_parity/config_set_storage_check_hashes_never` | `gcloud config set storage/check_hashes never` | local | EXACT | 306.02 | 2.28 | **134.1x** |
| `round6_adversarial_parity/config_list_api_endpoint_overrides_unset` | `gcloud config list api_endpoint_overrides/compute` | local | EXACT | 308.26 | 1.91 | **161.5x** |
| `round6_adversarial_parity/config_list_format_bracket_export` | `gcloud config list --format=[export]` | local | EXACT | 317.70 | 1.65 | **192.5x** |
| `round6_adversarial_parity/config_list_format_paren_projection` | `gcloud config list --format=(core.project)` | local | EXACT | 313.50 | 1.76 | **178.0x** |
| `round6_adversarial_parity/projects_table_space_before_paren` | `gcloud projects list --limit=2 --format=table (projectId,name)` | EXACT (1 req) | EXACT | 340.08 | 4.69 | **72.5x** |
| `round6_adversarial_parity/projects_format_no_box_override` | `gcloud projects list --limit=2 --format=table[box,no-box](projectId,name)` | EXACT (1 req) | EXACT | 329.98 | 4.41 | **74.8x** |
| `round6_adversarial_parity/projects_format_title_override` | `gcloud projects list --limit=2 --format=table[box,title='Old',title='Custom'](projectId,name)` | EXACT (1 req) | EXACT | 359.17 | 4.43 | **81.0x** |
| `round6_adversarial_parity/config_configs_flattened_custom_sep` | `gcloud config configurations list --format=flattened[separator='=']` | local | EXACT | 302.18 | 1.64 | **184.5x** |
| `round6_adversarial_parity/alpha_version_help_rejected_exit_2` | `gcloud alpha version --help` | local | EXACT | 543.59 | 1.60 | **340.0x** |
| `round6_adversarial_parity/meridian_help_rejected_exit_2` | `gcloud meridian --help` | local | EXACT | 611.86 | 2.07 | **295.0x** |
| `round6_adversarial_parity/beta_config_list_page_size_rejected_exit_2` | `gcloud beta config list --page-size=5` | local | EXACT | 262.89 | 1.42 | **185.4x** |
| `round6_adversarial_parity/topic_formats_unknown_flag_rejected_exit_2` | `gcloud topic formats --bogus` | local | EXACT | 238.12 | 1.92 | **123.8x** |
| `round6_adversarial_parity/filter_empty_lhs_rejected_exit_1` | `gcloud config configurations list --filter==foo` | local | EXACT | 257.59 | 1.46 | **176.6x** |
| `round6_adversarial_parity/filter_compound_empty_parens_rejected_exit_1` | `gcloud config configurations list --filter=name=default AND ()` | local | EXACT | 278.04 | 1.72 | **162.1x** |
| `round6_adversarial_parity/beta_ids_operations_list_track_isolated_exit_2` | `gcloud beta ids operations list` | local | EXACT | 252.97 | 1.97 | **128.6x** |
| `round7_adversarial_parity/config_list_format_default_is_yaml` | `gcloud config list --format=default` | local | EXACT | 314.31 | 2.80 | **112.3x** |
| `round7_adversarial_parity/config_configurations_list_format_default_is_yaml` | `gcloud config configurations list --format=default` | local | EXACT | 355.45 | 3.05 | **116.5x** |
| `round7_adversarial_parity/config_set_functions_gen2_bogus_rejected` | `gcloud config set functions/gen2 bogus` | local | EXACT | 322.07 | 1.75 | **184.5x** |
| `round7_adversarial_parity/config_set_functions_gen2_true` | `gcloud config set functions/gen2 true` | local | EXACT | 329.17 | 2.44 | **135.1x** |
| `round7_adversarial_parity/config_configurations_activate_none` | `gcloud config configurations activate NONE` | local | EXACT | 345.65 | 2.06 | **167.4x** |
| `round7_adversarial_parity/beta_managed_kafka_alpha_only_help_rejected_exit_2` | `gcloud beta managed-kafka schema-registries subjects describe --help` | local | EXACT | 301.31 | 1.83 | **164.2x** |
| `round7_adversarial_parity/beta_ids_operations_list_help_rejected_exit_2` | `gcloud beta ids operations list --help` | local | EXACT | 251.94 | 1.56 | **161.6x** |
| `round7_adversarial_parity/beta_bogus_help_rejected_exit_2` | `gcloud beta bogus --help` | local | EXACT | 619.82 | 1.62 | **382.8x** |
| `round7_adversarial_parity/filter_bare_eq_parens_rejected_exit_1` | `gcloud config configurations list --filter==()` | local | EXACT | 279.50 | 1.57 | **177.6x** |
| `round7_adversarial_parity/filter_spaced_eq_literal_rhs_valid` | `gcloud config configurations list --filter=name = = default` | local | EXACT | 309.02 | 1.76 | **175.5x** |
| `round7_adversarial_parity/filter_spaced_bang_eq_rejected_exit_1` | `gcloud config configurations list --filter=name ! = default` | local | EXACT | 287.37 | 1.48 | **194.7x** |
| `round7_adversarial_parity/config_configurations_flattened_nopad_sep_projected` | `gcloud config configurations list --format=flattened[no-pad,separator='='](name)` | local | EXACT | 312.29 | 1.73 | **180.9x** |
| `round7_adversarial_parity/config_list_export_then_no_export` | `gcloud config list --format=config[export,no-export]` | local | EXACT | 341.22 | 1.74 | **196.7x** |
| `round7_adversarial_parity/config_list_export_then_unset` | `gcloud config list --format=config[export,unset]` | local | EXACT | 339.69 | 1.63 | **208.7x** |
| `round7_adversarial_parity/projects_list_uri_with_empty_format` | `gcloud projects list --limit=2 --uri --format=` | EXACT (1 req) | EXACT | 341.58 | 4.72 | **72.3x** |
| `round8_adversarial_parity/config_get_universe_domain_default` | `gcloud config get core/universe_domain` | local | EXACT | 290.26 | 1.76 | **164.6x** |
| `round8_adversarial_parity/config_get_section_slash_error` | `gcloud config get core/` | local | EXACT | 265.21 | 1.67 | **158.4x** |
| `round8_adversarial_parity/config_configurations_describe_none` | `gcloud config configurations describe NONE` | local | EXACT | 298.63 | 2.55 | **117.1x** |
| `round8_adversarial_parity/info_configuration_none_json` | `gcloud info --configuration=NONE --format=json(config.paths.active_config_path,config.active_config_name)` | local | EXACT | 325.43 | 1.74 | **186.6x** |
| `round8_adversarial_parity/components_repositories_list_json` | `gcloud components repositories list --format=json` | local | EXACT | 266.76 | 1.51 | **176.7x** |
| `round8_adversarial_parity/filter_base64_double_eq_rhs_valid` | `gcloud config configurations list --filter=name=YWJj==` | local | EXACT | 290.37 | 1.76 | **165.0x** |
| `round8_adversarial_parity/filter_malformed_2char_op_gt_gt_exit_1` | `gcloud config configurations list --filter=name>>5` | local | EXACT | 275.79 | 1.44 | **191.1x** |
| `round8_adversarial_parity/filter_has_two_stars_exit_1` | `gcloud config configurations list --filter=name:d*a*t` | local | EXACT | 285.98 | 1.55 | **184.1x** |
| `round8_adversarial_parity/filter_in_list_eq_prefix_valid` | `gcloud config configurations list --filter=name=(=foo)` | local | EXACT | 303.29 | 1.67 | **181.9x** |
| `round8_adversarial_parity/filter_in_list_or_keyword_valid` | `gcloud config configurations list --filter=name=(default OR other)` | local | EXACT | 297.66 | 1.62 | **183.5x** |
| `round8_adversarial_parity/filter_key_transform_lower_valid` | `gcloud config configurations list --filter=name.lower()=default` | local | EXACT | 292.13 | 1.77 | **165.0x** |
| `round8_adversarial_parity/filter_global_search_ignores_json_keys` | `gcloud config configurations list --filter=is_active --format=value(name)` | local | EXACT | 299.15 | 1.76 | **170.0x** |
| `round8_adversarial_parity/format_json_dot_identity` | `gcloud config list --format=json(.)` | local | EXACT | 313.69 | 1.58 | **198.2x** |
| `round8_adversarial_parity/format_table_proj_then_attrs` | `gcloud config configurations list --format=table(name)[box]` | local | EXACT | 288.31 | 1.76 | **163.5x** |
| `round8_adversarial_parity/version_no_uri_rejected_exit_2` | `gcloud version --no-uri` | local | EXACT | 257.81 | 1.59 | **162.6x** |
| `round8_adversarial_parity/version_sort_by_rejected_exit_2` | `gcloud version --sort-by=name` | local | EXACT | 258.40 | 1.60 | **161.3x** |
| `round8_adversarial_parity/version_filter_rejected_exit_2` | `gcloud version --filter=a=b` | local | EXACT | 275.93 | 1.42 | **194.6x** |
| `round8_adversarial_parity/config_list_no_uri_rejected_exit_2` | `gcloud config list --no-uri` | local | EXACT | 263.07 | 1.45 | **181.4x** |
| `round8_adversarial_parity/beta_storage_ls_rejected_exit_2` | `gcloud beta storage ls` | local | EXACT | 528.35 | 2.35 | **224.4x** |
| `round8_adversarial_parity/emulators_pubsub_ga_rejected_exit_2` | `gcloud emulators pubsub env-init` | local | EXACT | 260.79 | 1.70 | **153.5x** |
| `round8_adversarial_parity/resource_manager_liens_ga_rejected_exit_2` | `gcloud resource-manager liens list` | local | EXACT | 254.21 | 1.99 | **127.9x** |
| `round8_adversarial_parity/alpha_error_reporting_help_rejected_exit_2` | `gcloud alpha error-reporting --help` | local | EXACT | 538.38 | 1.62 | **331.3x** |
| `round8_adversarial_parity/alpha_runtime_config_help_rejected_exit_2` | `gcloud alpha runtime-config --help` | local | EXACT | 575.74 | 1.59 | **362.8x** |
| `round8_adversarial_parity/bare_internal_key_help_rejected_exit_2` | `gcloud __bare__ --help` | local | EXACT | 585.67 | 1.50 | **389.4x** |
| `round9_adversarial_parity/multi_invalid_subformat_exit_1` | `gcloud config list --format=multi(core:format='bogus')` | local | EXACT | 279.30 | 1.52 | **184.2x** |
| `round9_adversarial_parity/multi_missing_key_empty` | `gcloud config list --format=multi(nonexistent:format='table(x)')` | local | EXACT | 314.18 | 1.71 | **183.5x** |
| `round9_adversarial_parity/filter_spaced_rhs_bang` | `gcloud config configurations list --filter=name = hello!world` | local | EXACT | 308.52 | 1.78 | **173.0x** |
| `round9_adversarial_parity/filter_spaced_rhs_double_colon` | `gcloud config configurations list --filter=name = ::1` | local | EXACT | 293.52 | 1.78 | **164.5x** |
| `round9_adversarial_parity/filter_unquoted_and_rhs_exit_1` | `gcloud config configurations list --filter=name=AND` | local | EXACT | 285.94 | 1.46 | **195.8x** |
| `round9_adversarial_parity/filter_operatorless_key_transform_exit_1` | `gcloud config configurations list --filter=name.basename()` | local | EXACT | 271.11 | 1.50 | **180.4x** |
| `round9_adversarial_parity/filter_bool_numeric_ordering` | `gcloud config configurations list --filter=is_active > 0 --format=value(name)` | local | EXACT | 308.63 | 1.81 | **170.7x** |
| `round9_adversarial_parity/format_json_missing_projection_null` | `gcloud config list --format=json(nonexistent)` | local | EXACT | 320.25 | 1.62 | **197.7x** |
| `round9_adversarial_parity/help_unknown_flag_exit_2` | `gcloud help --bogus` | local | EXACT | 242.44 | 1.68 | **144.6x** |
| `round9_adversarial_parity/help_unknown_short_flag_exit_2` | `gcloud help -x` | local | EXACT | 247.13 | 1.36 | **181.6x** |
| `round9_adversarial_parity/group_compute_unknown_flag_exit_2` | `gcloud compute --bogus` | local | EXACT | 244.35 | 9.20 | **26.5x** |
| `round9_adversarial_parity/group_topic_unknown_flag_exit_2` | `gcloud topic --bogus` | local | EXACT | 239.22 | 1.82 | **131.7x** |
| `round9_adversarial_parity/version_short_circuit_unknown_short_flag_exit_0` | `gcloud --version -x` | local | EXACT | 295.75 | 1.56 | **189.6x** |
| `round9_adversarial_parity/version_short_circuit_invalid_verbosity_exit_0` | `gcloud --version --verbosity=invalid` | local | EXACT | 317.82 | 1.56 | **203.3x** |
| `round9_adversarial_parity/beta_emulators_pubsub_env_unset_exit_2` | `gcloud beta emulators pubsub env-unset` | local | EXACT | 341.49 | 1.85 | **184.4x** |
| `round9_adversarial_parity/ai_datasets_list_exit_2` | `gcloud ai datasets list` | local | EXACT | 316.61 | 2.85 | **110.9x** |
| `round9_adversarial_parity/emulators_spanner_env_unset_exit_2` | `gcloud emulators spanner env-unset` | local | EXACT | 336.64 | 1.74 | **193.6x** |
| `round10_adversarial_parity/filter_neq_double_colon_rhs` | `gcloud config configurations list --filter=name!=::1` | local | EXACT | 303.56 | 1.80 | **168.3x** |
| `round10_adversarial_parity/filter_neq_bang_rhs` | `gcloud config configurations list --filter=name!=!ok` | local | EXACT | 296.82 | 1.75 | **170.0x** |
| `round10_adversarial_parity/filter_in_list_comma_or_keyword` | `gcloud config configurations list --filter=name=(default,OR,other)` | local | EXACT | 292.72 | 1.89 | **154.8x** |
| `round10_adversarial_parity/filter_spaced_unary_minus_negation` | `gcloud config configurations list --filter=- name=other --format=value(name)` | local | EXACT | 318.42 | 1.63 | **195.1x** |
| `round10_adversarial_parity/multi_missing_format_attr_exit_1` | `gcloud config list --format=multi(core)` | local | EXACT | 292.17 | 1.49 | **196.7x** |
| `round10_adversarial_parity/config_configurations_describe_all` | `gcloud config configurations describe default --all` | local | EXACT | 329.27 | 2.79 | **118.2x** |
| `round10_adversarial_parity/info_run_diagnostics_and_show_log_mutex_exit_2` | `gcloud info --run-diagnostics --show-log` | local | EXACT | 259.97 | 1.73 | **150.3x** |
| `round10_adversarial_parity/unknown_flag_before_command_no_swallow_exit_2` | `gcloud --bogus projects list` | local | EXACT | 286.73 | 1.90 | **151.2x** |
| `round10_adversarial_parity/double_negated_no_no_activate_exit_2` | `gcloud config configurations create c1 --no-no-activate` | local | EXACT | 328.91 | 1.96 | **168.1x** |
| `round10_adversarial_parity/ghost_configuration_describe_exit_1` | `gcloud --configuration=ghost config configurations describe ghost` | local | EXACT | 285.31 | 1.59 | **178.9x** |
| `round10_adversarial_parity/list_title_format_attr` | `gcloud config configurations list --format=list[title='Configs:'](name)` | local | EXACT | 311.61 | 1.83 | **170.7x** |
| `round10_adversarial_parity/format_duration_iso_8601` | `gcloud config configurations list --format=value(name.duration())` | local | EXACT | 308.98 | 1.64 | **188.9x** |
| `round11_adversarial_parity/bool_flag_explicit_value_exit_2` | `gcloud config list --all=true` | local | EXACT | 259.22 | 1.12 | **230.4x** |
| `round11_adversarial_parity/neg_bool_flag_explicit_value_exit_2` | `gcloud config list --no-all=true` | local | EXACT | 260.68 | 1.13 | **229.9x** |
| `round11_adversarial_parity/version_before_subcommand_exit_0` | `gcloud --version projects list` | local | EXACT | 290.93 | 1.55 | **187.7x** |
| `round11_adversarial_parity/components_list_extra_pos_exit_2` | `gcloud components list extra-pos` | local | EXACT | 253.58 | 1.58 | **160.1x** |
| `round11_adversarial_parity/workflows_describe_positional_as_flag_exit_2` | `gcloud workflows describe --workflow=wf1 --location=us-central1` | local | EXACT | 320.45 | 2.04 | **157.1x** |
| `round11_adversarial_parity/workflows_list_raw_page_token_flag_exit_2` | `gcloud workflows list --location=us-central1 --pageToken=abc` | local | EXACT | 310.92 | 1.91 | **163.0x** |
| `round11_adversarial_parity/dataplex_search_disable_paging_flags_exit_2` | `gcloud dataplex entries search foo --filter=bar` | local | EXACT | 319.89 | 2.74 | **116.7x** |
| `round11_adversarial_parity/healthcare_fhir_stores_ga_requires_version_exit_2` | `gcloud healthcare fhir-stores create s1 --dataset=d1 --location=us-central1` | local | EXACT | 319.37 | 3.29 | **97.1x** |
| `round11_adversarial_parity/healthcare_fhir_stores_ga_rejects_alpha_flag_exit_2` | `gcloud healthcare fhir-stores create s1 --dataset=d1 --location=us-central1 --version=r4 --enable-history-modifications` | local | EXACT | 371.00 | 3.82 | **97.2x** |
| `round11_adversarial_parity/ml_video_detect_labels_common_yaml_exit_2` | `gcloud ml video detect-labels` | local | EXACT | 280.22 | 2.31 | **121.2x** |
| `round11_adversarial_parity/info_basic_architecture_id_exact` | `gcloud info --format=value(basic.architecture.id)` | local | EXACT | 309.28 | 1.89 | **163.6x** |
| `round11_adversarial_parity/format_multi_separator_and_attrs_exact` | `gcloud config configurations list --format=multi[separator='---
'](name:label=NAME:format='value(.)')` | local | EXACT | 310.09 | 1.65 | **188.3x** |
| `round11_adversarial_parity/format_float_non_numeric_and_slice_invalid_exact` | `gcloud config configurations list --format=value(name.float(), name.slice(abc:def))` | local | EXACT | 307.20 | 1.70 | **181.2x** |
| `round11_adversarial_parity/filter_firstof_and_dangling_op_exact` | `gcloud config configurations list --filter=firstof(name, is_active)=default --format=value(name)` | local | EXACT | 314.47 | 1.79 | **175.2x** |
| `round12_adversarial_parity/version_before_beta_track_exit_0` | `gcloud --version beta` | local | EXACT | 286.14 | 1.50 | **191.0x** |
| `round12_adversarial_parity/short_v_before_alpha_track_exit_0` | `gcloud -v alpha` | local | EXACT | 292.69 | 1.56 | **187.6x** |
| `round12_adversarial_parity/beta_help_alpha_exit_0` | `gcloud beta help alpha` | local | EXACT | 633.57 | 1.67 | **380.1x** |
| `round12_adversarial_parity/storage_ls_rejects_limit_exit_2` | `gcloud storage ls --limit=1` | local | EXACT | 436.79 | 2.05 | **213.0x** |
| `round12_adversarial_parity/logging_read_rejects_page_size_exit_2` | `gcloud logging read --page-size=5` | local | EXACT | 266.37 | 1.86 | **143.2x** |
| `round12_adversarial_parity/iam_sa_list_rejects_page_size_exit_2` | `gcloud iam service-accounts list --page-size=5` | local | EXACT | 262.26 | 2.91 | **90.0x** |
| `round12_adversarial_parity/services_list_rejects_uri_exit_2` | `gcloud services list --uri` | local | EXACT | 249.95 | 1.91 | **131.1x** |
| `round12_adversarial_parity/scheduler_update_http_rejects_no_uri_exit_2` | `gcloud scheduler jobs update http j1 --no-uri` | local | EXACT | 324.04 | 1.98 | **163.9x** |
| `round12_adversarial_parity/workflows_describe_extra_pos_exit_2` | `gcloud workflows describe wf1 EXTRA --location=us-central1` | local | EXACT | 292.65 | 2.15 | **136.3x** |
| `round12_adversarial_parity/ml_video_detect_labels_extra_pos_exit_2` | `gcloud ml video detect-labels gs://b/o EXTRA` | local | EXACT | 274.00 | 2.70 | **101.4x** |
| `round12_adversarial_parity/workflows_describe_rejects_raw_name_flag_exit_2` | `gcloud workflows describe wf1 --location=us-central1 --name=foo` | local | EXACT | 298.84 | 2.13 | **140.5x** |
| `round12_adversarial_parity/workflows_deploy_rejects_bad_dict_arg_exit_2` | `gcloud workflows deploy wf1 --location=us-central1 --labels=notakv` | local | EXACT | 260.17 | 2.16 | **120.6x** |
| `round12_adversarial_parity/workflows_deploy_rejects_empty_dict_key_exit_2` | `gcloud workflows deploy wf1 --location=us-central1 --labels==val` | local | EXACT | 260.52 | 2.12 | **122.7x** |
| `round12_adversarial_parity/acm_perimeters_rejects_raw_enum_choice_exit_2` | `gcloud access-context-manager perimeters create p1 --title=t --policy=123 --perimeter-type=PERIMETER_TYPE_REGULAR` | local | EXACT | 413.15 | 3.06 | **135.2x** |
| `round12_adversarial_parity/workflows_deploy_rejects_bogus_choice_exit_2` | `gcloud workflows deploy wf1 --location=us-central1 --call-log-level=bogus` | local | EXACT | 258.35 | 2.31 | **112.0x** |
| `round12_adversarial_parity/config_auth_disable_ssl_validation_valid` | `gcloud config get-value auth/disable_ssl_validation` | local | EXACT | 270.80 | 1.69 | **160.3x** |
| `round12_adversarial_parity/config_core_disable_ssl_validation_invalid_exit_1` | `gcloud config get-value core/disable_ssl_validation` | local | EXACT | 271.43 | 1.59 | **170.8x** |
| `round12_adversarial_parity/config_sql_region_invalid_exit_1` | `gcloud config get-value sql/region` | local | EXACT | 266.92 | 1.69 | **157.7x** |
| `round12_adversarial_parity/format_multiple_attribute_blocks_exact` | `gcloud config configurations list --format=table[box][no-heading](name)` | local | EXACT | 294.69 | 1.70 | **173.2x** |
| `round12_adversarial_parity/format_empty_comma_columns_exit_1` | `gcloud config configurations list --format=table(,)` | local | EXACT | 285.14 | 1.49 | **191.0x** |
| `round12_adversarial_parity/filter_not_without_space_exact` | `gcloud config configurations list --filter=NOT(name=nonexistent) --format=value(name)` | local | EXACT | 295.74 | 1.74 | **170.1x** |
| `round12_adversarial_parity/projects_create_mutex_org_folder_exit_2` | `gcloud projects create p1 --organization=1 --folder=2` | local | EXACT | 277.62 | 1.90 | **146.1x** |
| `round12_adversarial_parity/compute_disks_list_mutex_zones_regions_exit_2` | `gcloud compute disks list --zones=us-central1-a --regions=us-central1` | local | EXACT | 276.91 | 5.35 | **51.7x** |
| `round12_adversarial_parity/compute_addresses_list_mutex_global_regions_exit_2` | `gcloud compute addresses list --global --regions=us-central1` | local | EXACT | 271.95 | 5.21 | **52.2x** |
| `round12_adversarial_parity/spanner_instances_create_mutex_nodes_pu_exit_2` | `gcloud spanner instances create i1 --config=c1 --description=d --nodes=1 --processing-units=100` | local | EXACT | 287.21 | 1.98 | **144.8x** |
| `round13_adversarial_parity/config_bogus_api_endpoint_override_exit_1` | `gcloud config get-value api_endpoint_overrides/nonexistent_fake_api` | local | EXACT | 272.95 | 1.76 | **155.2x** |
| `round13_adversarial_parity/config_proxy_type_invalid_choice_exit_1` | `gcloud config set proxy/type bogus_proto` | local | EXACT | 303.03 | 1.70 | **178.0x** |
| `round13_adversarial_parity/config_max_log_days_negative_exit_1` | `gcloud config set core/max_log_days -5` | local | EXACT | 313.92 | 1.66 | **189.0x** |
| `round13_adversarial_parity/config_configurations_list_limit_unlimited_exact` | `gcloud config configurations list --limit=unlimited` | local | EXACT | 295.56 | 1.65 | **179.7x** |
| `round13_adversarial_parity/config_configurations_list_rejects_page_size_exit_2` | `gcloud config configurations list --page-size=unlimited` | local | EXACT | 273.13 | 1.39 | **196.6x** |
| `round13_adversarial_parity/projects_list_extra_positional_exit_2` | `gcloud projects list unexpected-positional` | local | EXACT | 279.21 | 1.80 | **155.5x** |
| `round13_adversarial_parity/beta_help_projects_exit_0` | `gcloud beta help projects` | local | EXACT | 353.85 | 1.82 | **194.5x** |
| `round13_adversarial_parity/filter_implicit_and_with_or_exact` | `gcloud config configurations list --filter=name=default is_active=true OR name=other --format=value(name)` | local | EXACT | 301.10 | 1.79 | **167.9x** |
| `round13_adversarial_parity/filter_empty_in_list_comma_exit_1` | `gcloud config configurations list --filter=name=(,)` | local | EXACT | 286.02 | 1.51 | **188.8x** |
| `round13_adversarial_parity/filter_trailing_in_list_comma_exit_1` | `gcloud config configurations list --filter=name=(default,)` | local | EXACT | 266.03 | 1.63 | **162.9x** |
| `round13_adversarial_parity/format_huge_array_index_no_panic_exact` | `gcloud config configurations list --format=json(name[9223372036854775807].yesno(no='x'))` | local | EXACT | 319.11 | 1.80 | **177.7x** |
| `round13_adversarial_parity/format_sub_backref_exact` | `gcloud config configurations list --format=value(name.sub('^(def)(.*)$', '\1-\2'))` | local | EXACT | 305.44 | 1.85 | **164.8x** |
| `round13_adversarial_parity/container_clusters_list_mutex_zone_region_exit_2` | `gcloud container clusters list --zone=us-central1-a --region=us-central1` | local | EXACT | 291.15 | 2.96 | **98.3x** |
| `round13_adversarial_parity/services_list_mutex_available_enabled_exit_2` | `gcloud services list --available --enabled` | local | EXACT | 243.88 | 1.76 | **138.2x** |
| `round13_adversarial_parity/iam_roles_describe_predefined_with_project_exit_1` | `gcloud iam roles describe roles/viewer --project=p1` | local | EXACT | 265.75 | 3.00 | **88.4x** |
| `round13_adversarial_parity/logging_read_mutex_org_project_exit_2` | `gcloud logging read --organization=1 --project=p1` | local | EXACT | 247.07 | 2.00 | **123.7x** |
| `round13_adversarial_parity/logging_read_partial_view_flags_exit_2` | `gcloud logging read --location=global` | local | EXACT | 253.54 | 1.91 | **132.7x** |
| `round13_adversarial_parity/projects_remove_iam_all_with_condition_none_exit_2` | `gcloud projects remove-iam-policy-binding p1 --member=user:a@b.c --role=roles/viewer --all --condition=None` | local | EXACT | 275.13 | 1.82 | **151.2x** |
| `round13_adversarial_parity/spanner_databases_create_invalid_dialect_exit_2` | `gcloud spanner databases create db1 --instance=i1 --database-dialect=BOGUS` | local | EXACT | 310.74 | 1.97 | **157.7x** |
| `round13_adversarial_parity/spanner_instances_create_invalid_edition_exit_2` | `gcloud spanner instances create i1 --config=c --description=d --edition=BOGUS` | local | EXACT | 300.14 | 1.97 | **152.1x** |
| `round14_adversarial_parity/format_count_transform_exact` | `gcloud config configurations list --format=json(name.count())` | local | EXACT | 298.20 | 1.67 | **179.0x** |
| `round14_adversarial_parity/format_float_uppercase_G_exact` | `gcloud config configurations list --format=value(is_active.yesno(yes='123456', no='0').float(precision=3, spec=G))` | local | EXACT | 316.84 | 1.88 | **168.2x** |
| `round14_adversarial_parity/format_duration_positional_start_exact` | `gcloud config configurations list --format=value(is_active.yesno(yes='90061', no='0').duration(2))` | local | EXACT | 294.75 | 1.68 | **175.3x** |
| `round14_adversarial_parity/format_duration_keyword_parts_exact` | `gcloud config configurations list --format=value(is_active.yesno(yes='90061', no='0').duration(parts=2))` | local | EXACT | 300.85 | 1.72 | **174.8x** |
| `round14_adversarial_parity/format_size_non_numeric_exact` | `gcloud config configurations list --format=value(name.size())` | local | EXACT | 288.35 | 1.75 | **164.9x** |
| `round14_adversarial_parity/format_sub_ignorecase_exact` | `gcloud config configurations list --format=value(name.sub('DEFAULT', 'ok', ignorecase=true))` | local | EXACT | 324.84 | 2.09 | **155.2x** |
| `round14_adversarial_parity/format_unknown_transform_rejected_exit_1` | `gcloud config configurations list --format=table(name.not_a_real_transform())` | local | EXACT | 271.90 | 1.50 | **181.5x** |
| `round14_adversarial_parity/format_empty_comma_slot_rejected_exit_1` | `gcloud config configurations list --format=value(name,,is_active)` | local | EXACT | 283.86 | 1.46 | **194.7x** |
| `round14_adversarial_parity/format_flattened_no_pad_sep_exact` | `gcloud config configurations list --format=flattened[no-pad,separator=':'](name)` | local | EXACT | 310.02 | 1.62 | **191.3x** |
| `round14_adversarial_parity/format_config_title_exact` | `gcloud config configurations list --format=config[title='My Title'](name)` | local | EXACT | 299.40 | 1.61 | **185.5x** |
| `round14_adversarial_parity/filter_unknown_transform_rejected_exit_1` | `gcloud config configurations list --filter=name.not_a_real_transform()=default` | local | EXACT | 267.39 | 1.55 | **172.6x** |
| `round14_adversarial_parity/config_set_empty_choice_rejected_exit_1` | `gcloud config set proxy/type ` | local | EXACT | 334.29 | 1.59 | **210.6x** |
| `round14_adversarial_parity/config_set_invalid_project_rejected_exit_1` | `gcloud config set core/project BAD_PROJECT!` | local | EXACT | 309.59 | 1.71 | **181.6x** |
| `round14_adversarial_parity/config_set_endpoint_no_trailing_slash_exit_1` | `gcloud config set api_endpoint_overrides/compute https://example.com` | local | EXACT | 324.19 | 1.70 | **190.8x** |
| `round14_adversarial_parity/iam_roles_describe_bare_custom_no_parent_exit_1` | `gcloud iam roles describe mycustomrole` | local | EXACT | 284.95 | 2.90 | **98.2x** |
| `round14_adversarial_parity/projects_create_no_args_exit_1` | `gcloud projects create` | local | EXACT | 281.85 | 1.88 | **149.8x** |
| `round14_adversarial_parity/dns_record_sets_type_without_name_exit_2` | `gcloud dns record-sets list --zone=z1 --type=A --project=p1` | local | EXACT | 246.54 | 1.89 | **130.4x** |
| `round14_adversarial_parity/spanner_instances_create_edition_unspecified_exit_2` | `gcloud spanner instances create i1 --config=c --description=d --edition=edition-unspecified --project=p1` | local | EXACT | 295.45 | 2.04 | **144.8x** |
| `round14_adversarial_parity/pubsub_sub_create_bad_retention_exit_2` | `gcloud pubsub subscriptions create s1 --topic=t1 --message-retention-duration=bogus --project=p1` | local | EXACT | 288.46 | 1.93 | **149.4x** |
| `round14_adversarial_parity/storage_ls_bare_non_gs_url_exit_1` | `gcloud storage ls mybucket` | local | EXACT | 429.89 | 2.03 | **211.4x** |
| `round14_adversarial_parity/identity_groups_search_page_size_unlimited_exit_2` | `gcloud identity groups search --organization=123 --labels=a=b --page-size=unlimited` | local | EXACT | 285.08 | 2.03 | **140.4x** |
| `round14_adversarial_parity/pubsub_topics_set_iam_policy_missing_file_exit_2` | `gcloud pubsub topics set-iam-policy my-topic --project=p1` | local | EXACT | 259.63 | 2.41 | **107.9x** |
| `round15_adversarial_parity/repeated_limit_first_bad_exit_2` | `gcloud projects list --limit=bogus --limit=1` | local | EXACT | 260.03 | 1.83 | **142.2x** |
| `round15_adversarial_parity/misplaced_subcmd_flag_before_leaf_exit_2` | `gcloud projects --limit=1 list` | local | EXACT | 263.33 | 1.78 | **147.7x** |
| `round15_adversarial_parity/non_negatable_bool_flag_exit_2` | `gcloud storage ls --no-all-versions` | local | EXACT | 442.09 | 2.49 | **177.7x** |
| `round15_adversarial_parity/filter_spaced_op_exact` | `gcloud config configurations list --filter=name =default --format=value(name)` | local | EXACT | 296.14 | 1.75 | **169.1x** |
| `round15_adversarial_parity/format_diff_exact` | `gcloud config configurations list --format=diff(name)` | local | EXACT | 303.60 | 1.79 | **169.8x** |
| `round15_adversarial_parity/format_table_all_box_exact` | `gcloud config configurations list --format=table[all-box](name,is_active)` | local | EXACT | 306.21 | 1.73 | **177.0x** |
| `round15_adversarial_parity/format_trailoff_transform_exact` | `gcloud config configurations list --format=value(name.trailoff(4))` | local | EXACT | 302.68 | 1.60 | **188.6x** |
| `round15_adversarial_parity/format_encode_decode_base64_exact` | `gcloud config configurations list --format=value(name.encode(base64).decode(base64))` | local | EXACT | 290.81 | 1.72 | **169.1x** |
| `round15_adversarial_parity/format_regex_transform_exact` | `gcloud config configurations list --format=value(name.regex('^def'))` | local | EXACT | 292.75 | 1.79 | **163.8x** |
| `round15_adversarial_parity/format_size_exact_int_auto_scale` | `gcloud config configurations list --format=value(is_active.yesno(yes='1024', no='0').size())` | local | EXACT | 295.64 | 1.88 | **157.3x** |
| `round15_adversarial_parity/format_size_positional_units_in` | `gcloud config configurations list --format=value(is_active.yesno(yes='2', no='0').size('', 1, 'GiB', 'MiB'))` | local | EXACT | 320.87 | 1.84 | **174.4x** |
| `round15_adversarial_parity/format_multi_falsy_skipped` | `gcloud config configurations list --format=multi(name:format="value(.)",properties.core.project:format="value(.)")` | local | EXACT | 308.99 | 1.64 | **188.9x** |
| `round15_adversarial_parity/format_flattened_projected_null_exact` | `gcloud config configurations list --format=flattened(name,properties.core.nonexistent_key)` | local | EXACT | 321.26 | 1.66 | **193.1x** |
| `round15_adversarial_parity/config_set_build_timeout_bad_exit_1` | `gcloud config set builds/timeout not-a-duration` | local | EXACT | 337.72 | 1.67 | **202.6x** |
| `round15_adversarial_parity/config_set_byte_amount_bad_exit_1` | `gcloud config set storage/parallel_composite_upload_threshold 10ZZZ` | local | EXACT | 354.90 | 1.62 | **219.6x** |
| `round15_adversarial_parity/config_set_acm_org_non_digit_exit_1` | `gcloud config set access_context_manager/organization not-digits` | local | EXACT | 314.37 | 1.59 | **197.2x** |
| `round15_adversarial_parity/compute_instances_list_empty_zones_exit_2` | `gcloud compute instances list --project=p1 --zones=` | local | EXACT | 290.86 | 5.42 | **53.7x** |
| `round15_adversarial_parity/storage_cat_invalid_range_exit_2` | `gcloud storage cat gs://b/o --range=bogus` | local | EXACT | 445.74 | 1.96 | **227.2x** |
| `round15_adversarial_parity/projects_create_bad_labels_exit_2` | `gcloud projects create p1 --labels=noequals` | local | EXACT | 271.08 | 1.73 | **157.1x** |
| `round15_adversarial_parity/dataproc_clusters_list_missing_region_exit_1` | `gcloud dataproc clusters list --project=p1` | local | EXACT | 306.22 | 1.98 | **154.7x** |
| `round15_adversarial_parity/redis_instances_list_missing_region_exit_1` | `gcloud redis instances list --project=p1` | local | EXACT | 303.94 | 2.09 | **145.6x** |
| `round15_adversarial_parity/ai_models_list_missing_region_exit_1` | `gcloud ai models list --project=p1` | local | EXACT | 320.93 | 2.13 | **150.5x** |
| `round15_adversarial_parity/auth_print_access_token_lifetime_zero_exit_1` | `gcloud auth print-access-token --lifetime=0 --impersonate-service-account=a@b.iam.gserviceaccount.com` | local | EXACT | 296.54 | 1.56 | **190.3x** |
