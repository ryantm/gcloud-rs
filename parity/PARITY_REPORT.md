# gcloud-rs Byte-for-Byte Parity & Benchmark Report

- **Upstream Google Cloud SDK**: `594.0.0` (`python/3.14.10`)
- **Parity Pass Rate**: **369/369** (100.0%)
- **Wire Byte-for-Byte Exact**: **187/187**
- **Speedup vs Python gcloud**: **median 94.6x** (mean 151.2x, max 540.9x; median Python `411.12ms` vs Rust `4.67ms`)

| Suite / Case | Command | Wire Parity | Output Parity | Python (ms) | Rust (ms) | Speedup |
|---|---|---|---|---:|---:|---:|
| `config/set_project` | `gcloud config set project demo-proj` | local | EXACT | 402.05 | 4.08 | **98.6x** |
| `config/get_value_project` | `gcloud config get-value project` | local | EXACT | 339.09 | 1.70 | **199.6x** |
| `config/get_project` | `gcloud config get core/project` | local | EXACT | 349.09 | 1.59 | **219.7x** |
| `config/get_value_unset` | `gcloud config get-value compute/zone` | local | EXACT | 352.73 | 1.49 | **236.4x** |
| `config/unset_project` | `gcloud config unset project` | local | EXACT | 342.42 | 3.44 | **99.6x** |
| `config/list_properties` | `gcloud config list` | local | EXACT | 398.50 | 1.71 | **233.3x** |
| `config/list_properties_json` | `gcloud config list --format=json` | local | EXACT | 390.18 | 1.59 | **245.9x** |
| `config/configurations_list` | `gcloud config configurations list` | local | EXACT | 377.28 | 1.80 | **209.6x** |
| `config/configurations_create` | `gcloud config configurations create staging` | local | EXACT | 400.14 | 1.82 | **219.9x** |
| `config/configurations_create_no_activate` | `gcloud config configurations create staging --no-activate` | local | EXACT | 397.83 | 1.72 | **231.4x** |
| `auth/print_access_token_from_file` | `gcloud auth print-access-token` | local | EXACT | 384.70 | 1.54 | **249.3x** |
| `auth/auth_list_empty` | `gcloud auth list` | local | EXACT | 371.08 | 1.47 | **253.0x** |
| `projects/list_default_table` | `gcloud projects list` | EXACT (1 req) | EXACT | 420.86 | 5.39 | **78.1x** |
| `projects/list_json` | `gcloud projects list --format=json` | EXACT (1 req) | EXACT | 426.09 | 5.53 | **77.1x** |
| `projects/list_value_projection` | `gcloud projects list --format=value(projectId,projectNumber)` | EXACT (1 req) | EXACT | 426.99 | 5.18 | **82.5x** |
| `projects/list_filter` | `gcloud projects list --filter=projectId=demo-proj` | EXACT (1 req) | EXACT | 415.39 | 5.04 | **82.4x** |
| `projects/list_sort_and_limit` | `gcloud projects list --sort-by=~projectId --limit=2` | EXACT (1 req) | EXACT | 430.05 | 5.27 | **81.6x** |
| `projects/list_paginated` | `gcloud projects list --page-size=2` | EXACT (1 req) | EXACT | 410.48 | 5.56 | **73.9x** |
| `projects/describe_project` | `gcloud projects describe demo-proj` | EXACT (1 req) | EXACT | 430.10 | 6.24 | **68.9x** |
| `projects/describe_project_json` | `gcloud projects describe demo-proj --format=json` | EXACT (1 req) | EXACT | 419.42 | 4.62 | **90.7x** |
| `projects/get_iam_policy` | `gcloud projects get-iam-policy demo-proj` | EXACT (1 req) | EXACT | 470.05 | 6.04 | **77.8x** |
| `projects/organizations_list` | `gcloud organizations list` | EXACT (1 req) | EXACT | 449.66 | 5.33 | **84.4x** |
| `projects/organizations_describe` | `gcloud organizations describe 111222333444` | EXACT (1 req) | EXACT | 420.48 | 5.59 | **75.2x** |
| `projects/folders_list` | `gcloud resource-manager folders list --organization=111222333444` | EXACT (1 req) | EXACT | 419.10 | 5.51 | **76.0x** |
| `projects/folders_describe` | `gcloud resource-manager folders describe 444555666` | EXACT (1 req) | EXACT | 430.60 | 6.12 | **70.4x** |
| `compute/instances_list` | `gcloud compute instances list` | EXACT (1 req) | EXACT | 650.57 | 8.05 | **80.8x** |
| `compute/instances_list_zonal` | `gcloud compute instances list --zones=us-central1-a` | EXACT (1 req) | EXACT | 599.08 | 8.77 | **68.3x** |
| `compute/instances_describe` | `gcloud compute instances describe web-1 --zone=us-central1-a` | EXACT (1 req) | EXACT | 596.94 | 9.22 | **64.7x** |
| `compute/zones_list` | `gcloud compute zones list` | EXACT (1 req) | EXACT | 614.83 | 8.14 | **75.5x** |
| `compute/zones_describe` | `gcloud compute zones describe us-central1-a` | EXACT (1 req) | EXACT | 582.67 | 8.03 | **72.6x** |
| `compute/regions_list` | `gcloud compute regions list` | EXACT (1 req) | EXACT | 603.32 | 8.11 | **74.4x** |
| `compute/networks_list` | `gcloud compute networks list` | EXACT (1 req) | EXACT | 636.13 | 8.02 | **79.4x** |
| `compute/networks_describe` | `gcloud compute networks describe default` | EXACT (1 req) | EXACT | 585.31 | 8.72 | **67.2x** |
| `compute/firewall_rules_describe` | `gcloud compute firewall-rules describe default-allow-ssh` | EXACT (1 req) | EXACT | 584.29 | 8.31 | **70.3x** |
| `compute/project_info_describe` | `gcloud compute project-info describe` | EXACT (1 req) | EXACT | 583.89 | 9.23 | **63.3x** |
| `iam_services_billing/iam_sa_list` | `gcloud iam service-accounts list` | EXACT (1 req) | EXACT | 414.77 | 6.83 | **60.7x** |
| `iam_services_billing/iam_sa_describe` | `gcloud iam service-accounts describe runner@demo-proj.iam.gserviceaccount.com` | EXACT (1 req) | EXACT | 409.30 | 7.27 | **56.3x** |
| `iam_services_billing/iam_sa_keys_list` | `gcloud iam service-accounts keys list --iam-account=runner@demo-proj.iam.gserviceaccount.com` | EXACT (1 req) | EXACT | 416.90 | 6.14 | **67.8x** |
| `iam_services_billing/iam_roles_describe` | `gcloud iam roles describe roles/viewer` | EXACT (1 req) | EXACT | 419.16 | 7.07 | **59.3x** |
| `iam_services_billing/services_list` | `gcloud services list` | EXACT (1 req) | EXACT | 415.71 | 5.05 | **82.3x** |
| `iam_services_billing/billing_accounts_list` | `gcloud billing accounts list` | EXACT (1 req) | EXACT | 414.68 | 4.49 | **92.3x** |
| `iam_services_billing/billing_accounts_describe` | `gcloud billing accounts describe 012345-6789AB-CDEF01` | EXACT (1 req) | EXACT | 421.93 | 6.03 | **70.0x** |
| `iam_services_billing/billing_projects_describe` | `gcloud billing projects describe demo-proj` | EXACT (1 req) | EXACT | 413.62 | 6.41 | **64.5x** |
| `cloud_services/pubsub_topics_list` | `gcloud pubsub topics list` | EXACT (1 req) | EXACT | 444.55 | 6.78 | **65.6x** |
| `cloud_services/pubsub_topics_describe` | `gcloud pubsub topics describe events` | EXACT (1 req) | EXACT | 429.93 | 6.20 | **69.3x** |
| `cloud_services/pubsub_subscriptions_list` | `gcloud pubsub subscriptions list` | EXACT (1 req) | EXACT | 433.07 | 6.16 | **70.4x** |
| `cloud_services/secrets_list` | `gcloud secrets list` | EXACT (1 req) | EXACT | 416.64 | 5.69 | **73.2x** |
| `cloud_services/secrets_describe` | `gcloud secrets describe db-password` | EXACT (1 req) | EXACT | 447.02 | 6.52 | **68.6x** |
| `cloud_services/secrets_versions_list` | `gcloud secrets versions list db-password` | EXACT (1 req) | EXACT | 432.39 | 5.44 | **79.5x** |
| `cloud_services/secrets_versions_access` | `gcloud secrets versions access 1 --secret=db-password` | EXACT (1 req) | EXACT | 423.25 | 5.67 | **74.6x** |
| `cloud_services/dns_zones_list` | `gcloud dns managed-zones list` | EXACT (1 req) | EXACT | 412.13 | 5.19 | **79.5x** |
| `cloud_services/dns_zones_describe` | `gcloud dns managed-zones describe example-zone` | EXACT (1 req) | EXACT | 406.57 | 6.60 | **61.6x** |
| `cloud_services/kms_keyrings_list` | `gcloud kms keyrings list --location=global` | EXACT (1 req) | EXACT | 429.21 | 5.20 | **82.6x** |
| `cloud_services/kms_keys_list` | `gcloud kms keys list --location=global --keyring=prod-ring` | EXACT (1 req) | EXACT | 418.34 | 5.61 | **74.5x** |
| `cloud_services/sql_instances_list` | `gcloud sql instances list` | EXACT (1 req) | EXACT | 423.16 | 5.40 | **78.4x** |
| `cloud_services/sql_instances_describe` | `gcloud sql instances describe prod-pg` | EXACT (1 req) | EXACT | 428.55 | 6.22 | **68.9x** |
| `cloud_services/sql_databases_list` | `gcloud sql databases list --instance=prod-pg` | EXACT (1 req) | EXACT | 436.04 | 5.39 | **80.8x** |
| `cloud_services/artifacts_repos_list` | `gcloud artifacts repositories list --location=us-central1` | EXACT (1 req) | EXACT | 496.89 | 5.54 | **89.7x** |
| `cloud_services/builds_list` | `gcloud builds list` | EXACT (1 req) | EXACT | 509.17 | 5.61 | **90.7x** |
| `cloud_services/builds_describe` | `gcloud builds describe b-1001` | EXACT (1 req) | EXACT | 486.86 | 7.09 | **68.6x** |
| `cloud_services/container_clusters_list` | `gcloud container clusters list` | EXACT (1 req) | EXACT | 589.91 | 6.28 | **94.0x** |
| `cloud_services/container_clusters_describe` | `gcloud container clusters describe prod-cluster --region=us-central1` | EXACT (1 req) | EXACT | 596.17 | 6.96 | **85.7x** |
| `cloud_services/logging_logs_list` | `gcloud logging logs list` | EXACT (1 req) | EXACT | 416.23 | 5.46 | **76.2x** |
| `cloud_services/logging_sinks_list` | `gcloud logging sinks list` | EXACT (1 req) | EXACT | 426.96 | 5.28 | **80.9x** |
| `mutations_formats_errors/format_csv` | `gcloud projects list --format=csv(projectId,name)` | EXACT (1 req) | EXACT | 436.43 | 5.87 | **74.4x** |
| `mutations_formats_errors/format_yaml` | `gcloud projects list --format=yaml` | EXACT (1 req) | EXACT | 419.64 | 6.75 | **62.2x** |
| `mutations_formats_errors/format_none` | `gcloud projects list --format=none` | EXACT (1 req) | EXACT | 430.45 | 5.46 | **78.9x** |
| `mutations_formats_errors/compute_zones_uri` | `gcloud compute zones list --uri` | EXACT (1 req) | EXACT | 592.78 | 7.60 | **78.0x** |
| `mutations_formats_errors/compute_instances_filter_running` | `gcloud compute instances list --filter=status=RUNNING` | EXACT (1 req) | EXACT | 600.09 | 8.20 | **73.2x** |
| `mutations_formats_errors/compute_networks_json` | `gcloud compute networks list --format=json` | EXACT (1 req) | EXACT | 640.43 | 7.57 | **84.6x** |
| `mutations_formats_errors/pubsub_topics_create` | `gcloud pubsub topics create new-topic` | EXACT (1 req) | EXACT | 497.90 | 6.60 | **75.5x** |
| `mutations_formats_errors/pubsub_topics_delete` | `gcloud pubsub topics delete events` | EXACT (1 req) | EXACT | 422.27 | 5.51 | **76.6x** |
| `mutations_formats_errors/pubsub_topics_publish` | `gcloud pubsub topics publish events --message=hello-rust` | EXACT (1 req) | EXACT | 476.51 | 6.57 | **72.5x** |
| `mutations_formats_errors/iam_sa_create` | `gcloud iam service-accounts create ci-bot --display-name=CI Bot` | EXACT (1 req) | EXACT | 446.97 | 6.59 | **67.8x** |
| `mutations_formats_errors/iam_sa_delete` | `gcloud iam service-accounts delete runner@demo-proj.iam.gserviceaccount.com --quiet` | EXACT (1 req) | EXACT | 408.25 | 6.17 | **66.1x** |
| `mutations_formats_errors/projects_delete_quiet` | `gcloud projects delete beta-proj --quiet` | EXACT (1 req) | EXACT | 435.83 | 5.29 | **82.4x** |
| `mutations_formats_errors/projects_undelete` | `gcloud projects undelete demo-proj` | EXACT (1 req) | EXACT | 465.73 | 5.33 | **87.4x** |
| `mutations_formats_errors/error_404_project_not_found` | `gcloud projects describe does-not-exist-proj` | EXACT (1 req) | EXACT | 381.82 | 5.28 | **72.3x** |
| `declarative_yaml/workflows_list_declarative` | `gcloud workflows list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 419.98 | 5.33 | **78.7x** |
| `declarative_yaml/workflows_describe_declarative` | `gcloud workflows describe my-wf --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 406.78 | 5.21 | **78.2x** |
| `declarative_yaml/active_directory_domains_list_declarative` | `gcloud active-directory domains list --format=json` | EXACT (1 req) | EXACT | 410.21 | 6.12 | **67.0x** |
| `data_services/spanner_instances_list` | `gcloud spanner instances list --format=json` | EXACT (1 req) | EXACT | 417.15 | 5.49 | **76.0x** |
| `data_services/spanner_instances_describe` | `gcloud spanner instances describe prod-spanner` | EXACT (1 req) | EXACT | 422.73 | 6.43 | **65.7x** |
| `data_services/spanner_databases_list` | `gcloud spanner databases list --instance=prod-spanner --format=json` | EXACT (1 req) | EXACT | 431.14 | 5.22 | **82.6x** |
| `data_services/spanner_databases_describe` | `gcloud spanner databases describe orders --instance=prod-spanner` | EXACT (1 req) | EXACT | 424.51 | 5.91 | **71.8x** |
| `data_services/bigtable_instances_list` | `gcloud bigtable instances list --format=json` | EXACT (1 req) | EXACT | 421.88 | 5.48 | **77.0x** |
| `data_services/bigtable_instances_describe` | `gcloud bigtable instances describe bt-prod` | EXACT (1 req) | EXACT | 415.46 | 6.15 | **67.5x** |
| `data_services/bigtable_clusters_list` | `gcloud bigtable clusters list --format=json` | EXACT (1 req) | EXACT | 440.34 | 5.39 | **81.8x** |
| `data_services/firestore_databases_list` | `gcloud firestore databases list --format=json` | EXACT (1 req) | EXACT | 419.83 | 5.39 | **77.8x** |
| `data_services/firestore_databases_describe` | `gcloud firestore databases describe --database=(default)` | EXACT (1 req) | EXACT | 415.07 | 6.04 | **68.7x** |
| `data_services/alloydb_clusters_list` | `gcloud alloydb clusters list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 414.44 | 4.71 | **87.9x** |
| `data_services/alloydb_clusters_describe` | `gcloud alloydb clusters describe alloy-1 --region=us-central1` | EXACT (1 req) | EXACT | 432.60 | 7.31 | **59.2x** |
| `data_services/dataproc_clusters_list` | `gcloud dataproc clusters list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 467.50 | 5.47 | **85.4x** |
| `data_services/dataproc_clusters_describe` | `gcloud dataproc clusters describe spark-1 --region=us-central1` | EXACT (1 req) | EXACT | 415.90 | 5.79 | **71.9x** |
| `data_services/composer_environments_list` | `gcloud composer environments list --locations=us-central1 --format=json` | EXACT (1 req) | EXACT | 450.38 | 5.04 | **89.3x** |
| `data_services/scheduler_jobs_list` | `gcloud scheduler jobs list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 446.05 | 5.33 | **83.6x** |
| `data_services/scheduler_jobs_describe` | `gcloud scheduler jobs describe daily-backup --location=us-central1` | EXACT (1 req) | EXACT | 451.57 | 6.46 | **69.9x** |
| `platform_ai_security/tasks_queues_list` | `gcloud tasks queues list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 444.84 | 5.41 | **82.3x** |
| `platform_ai_security/tasks_queues_describe` | `gcloud tasks queues describe email-queue --location=us-central1` | EXACT (1 req) | EXACT | 426.71 | 7.59 | **56.2x** |
| `platform_ai_security/monitoring_policies_list` | `gcloud monitoring policies list --format=json` | EXACT (1 req) | EXACT | 436.68 | 5.60 | **78.0x** |
| `platform_ai_security/monitoring_channels_list_beta` | `gcloud beta monitoring channels list --format=json` | EXACT (1 req) | EXACT | 425.41 | 5.78 | **73.6x** |
| `platform_ai_security/deploy_pipelines_list` | `gcloud deploy delivery-pipelines list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 436.49 | 4.67 | **93.6x** |
| `platform_ai_security/eventarc_triggers_list` | `gcloud eventarc triggers list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 410.98 | 5.16 | **79.6x** |
| `platform_ai_security/redis_instances_list` | `gcloud redis instances list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 439.15 | 5.36 | **82.0x** |
| `platform_ai_security/redis_instances_describe` | `gcloud redis instances describe cache-1 --region=us-central1` | EXACT (1 req) | EXACT | 434.56 | 6.26 | **69.5x** |
| `platform_ai_security/memcache_instances_list` | `gcloud memcache instances list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 430.22 | 5.06 | **85.0x** |
| `platform_ai_security/filestore_instances_describe` | `gcloud filestore instances describe nfs-1 --zone=us-central1-a` | EXACT (1 req) | EXACT | 437.07 | 5.28 | **82.8x** |
| `platform_ai_security/app_describe` | `gcloud app describe` | EXACT (1 req) | EXACT | 449.81 | 6.17 | **72.9x** |
| `platform_ai_security/ai_custom_jobs_list` | `gcloud ai custom-jobs list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 503.79 | 5.48 | **92.0x** |
| `platform_ai_security/ai_models_list` | `gcloud ai models list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 488.93 | 5.54 | **88.2x** |
| `platform_ai_security/ai_endpoints_list` | `gcloud ai endpoints list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 490.02 | 5.74 | **85.3x** |
| `platform_ai_security/org_policies_list` | `gcloud org-policies list --project=demo-proj --format=json` | EXACT (1 req) | EXACT | 436.81 | 6.00 | **72.8x** |
| `platform_ai_security/privateca_pools_list` | `gcloud privateca pools list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 420.22 | 5.33 | **78.8x** |
| `platform_ai_security/api_gateway_apis_list` | `gcloud api-gateway apis list --format=json` | EXACT (1 req) | EXACT | 434.42 | 4.28 | **101.5x** |
| `storage_and_tracks/beta_projects_list` | `gcloud beta projects list` | EXACT (1 req) | EXACT | 425.65 | 5.51 | **77.3x** |
| `storage_and_tracks/alpha_projects_describe` | `gcloud alpha projects describe demo-proj` | EXACT (1 req) | EXACT | 419.40 | 6.46 | **65.0x** |
| `storage_and_tracks/beta_compute_zones_list` | `gcloud beta compute zones list` | EXACT (1 req) | EXACT | 639.57 | 8.32 | **76.8x** |
| `storage_and_tracks/container_clusters_get_credentials` | `gcloud container clusters get-credentials prod-cluster --region=us-central1` | EXACT (1 req) | EXACT | 593.41 | 7.36 | **80.7x** |
| `real_world_fidelity/iam_sa_list_proto3_json` | `gcloud iam service-accounts list --format=json` | EXACT (1 req) | EXACT | 422.79 | 6.16 | **68.7x** |
| `real_world_fidelity/iam_sa_list_proto3_table` | `gcloud iam service-accounts list` | EXACT (1 req) | EXACT | 420.05 | 6.71 | **62.6x** |
| `real_world_fidelity/logging_logs_list_json` | `gcloud logging logs list --format=json` | EXACT (1 req) | EXACT | 408.01 | 5.29 | **77.1x** |
| `real_world_fidelity/org_policies_list_missing_scope` | `gcloud org-policies list --format=json` | local | EXACT | 303.91 | 1.76 | **172.6x** |
| `real_world_fidelity/projects_describe_retry_429` | `gcloud projects describe flaky-429-proj --format=json` | EXACT (2 req) | EXACT | 1419.23 | 1005.90 | **1.4x** |
| `real_world_fidelity/projects_describe_retry_503` | `gcloud projects describe flaky-503-proj --format=json` | EXACT (2 req) | EXACT | 2459.72 | 1005.03 | **2.4x** |
| `real_world_fidelity/billing_project_describe_disabled` | `gcloud billing projects describe billing-disabled-proj --format=json` | EXACT (1 req) | EXACT | 410.88 | 5.28 | **77.8x** |
| `real_world_fidelity/kms_keyrings_billing_disabled_400` | `gcloud kms keyrings list --project=billing-disabled-proj --location=global --format=json` | EXACT (1 req) | EXACT | 421.06 | 5.46 | **77.1x** |
| `real_world_fidelity/alloydb_clusters_billing_disabled_403` | `gcloud alloydb clusters list --project=billing-disabled-proj --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 399.45 | 5.63 | **71.0x** |
| `pagination_auth_formats/services_list_paginated_2req_keepalive` | `gcloud services list --page-size=1 --format=json` | EXACT (2 req) | EXACT | 402.82 | 4.86 | **82.9x** |
| `pagination_auth_formats/services_list_paginated_early_limit` | `gcloud services list --page-size=1 --limit=1 --format=json` | EXACT (1 req) | EXACT | 392.00 | 5.31 | **73.8x** |
| `pagination_auth_formats/projects_list_paginated_all` | `gcloud projects list --page-size=2 --format=json` | EXACT (1 req) | EXACT | 411.12 | 5.33 | **77.2x** |
| `pagination_auth_formats/projects_list_paginated_early_limit` | `gcloud projects list --page-size=2 --limit=2 --format=json` | EXACT (1 req) | EXACT | 423.00 | 4.90 | **86.3x** |
| `pagination_auth_formats/pubsub_list_with_quota_project_header` | `gcloud pubsub topics list --format=json` | EXACT (1 req) | EXACT | 418.91 | 6.96 | **60.2x** |
| `pagination_auth_formats/format_value_multi_col` | `gcloud projects list --format=value(projectId,name)` | EXACT (1 req) | EXACT | 417.48 | 5.47 | **76.3x** |
| `pagination_auth_formats/format_csv_multi_col` | `gcloud projects list --format=csv(projectId,name)` | EXACT (1 req) | EXACT | 418.28 | 5.05 | **82.8x** |
| `pagination_auth_formats/format_list_bullet` | `gcloud projects list --format=list(projectId)` | EXACT (1 req) | EXACT | 429.81 | 5.66 | **75.9x** |
| `pagination_auth_formats/format_text_key_val` | `gcloud projects describe demo-proj --format=text(projectId,name)` | EXACT (1 req) | EXACT | 404.99 | 5.31 | **76.3x** |
| `pagination_auth_formats/format_flattened` | `gcloud projects describe demo-proj --format=flattened(projectId,name)` | EXACT (1 req) | EXACT | 411.36 | 6.22 | **66.1x** |
| `pagination_auth_formats/format_get_single` | `gcloud projects describe demo-proj --format=get(projectId)` | EXACT (1 req) | EXACT | 420.11 | 5.27 | **79.7x** |
| `pagination_auth_formats/sort_by_reverse_project_id` | `gcloud projects list --sort-by=~projectId --format=value(projectId)` | EXACT (1 req) | EXACT | 406.14 | 5.60 | **72.5x** |
| `pagination_auth_formats/filter_compound_or` | `gcloud projects list --filter=projectId=alpha-proj OR projectId=beta-proj --format=value(projectId)` | EXACT (1 req) | EXACT | 415.44 | 5.07 | **81.9x** |
| `pagination_auth_formats/compute_instances_flatten_nics` | `gcloud compute instances list --flatten=networkInterfaces[] --format=value(name,networkInterfaces.networkIP)` | EXACT (1 req) | EXACT | 663.87 | 7.46 | **89.0x** |
| `discrepancy_report_fixes/unrecognized_flag_rejected_exit_2` | `gcloud projects list --not-a-real-flag` | local | EXACT | 330.84 | 1.83 | **180.6x** |
| `discrepancy_report_fixes/compute_routers_list_aggregated` | `gcloud compute routers list --format=json` | EXACT (1 req) | EXACT | 568.85 | 7.34 | **77.5x** |
| `discrepancy_report_fixes/artifacts_repos_list_all_locations` | `gcloud artifacts repositories list --format=json` | EXACT (2 req) | EXACT | 520.24 | 8.17 | **63.7x** |
| `discrepancy_report_fixes/storage_ls_empty_project_exits_1` | `gcloud storage ls --project=empty-storage-proj` | EXACT (1 req) | EXACT | 555.72 | 5.68 | **97.9x** |
| `discrepancy_report_fixes/monitoring_channels_ga_rejected_exit_2` | `gcloud monitoring channels list --format=json` | local | EXACT | 310.82 | 2.74 | **113.3x** |
| `discrepancy_report_fixes/config_get_value_unknown_prop_exit_1` | `gcloud config get-value core/nonexistent_prop` | local | EXACT | 329.10 | 1.58 | **207.9x** |
| `discrepancy_report_fixes/projects_get_iam_policy_urlsafe_etag` | `gcloud projects get-iam-policy demo-proj --format=json` | EXACT (1 req) | EXACT | 427.23 | 5.13 | **83.3x** |
| `discrepancy_report_fixes/artifacts_locations_list_projected_json` | `gcloud artifacts locations list --format=json` | EXACT (1 req) | EXACT | 485.47 | 5.33 | **91.1x** |
| `discrepancy_report_fixes/compute_project_info_quota_floats` | `gcloud compute project-info describe --format=json` | EXACT (1 req) | EXACT | 600.82 | 7.31 | **82.2x** |
| `discrepancy_report_fixes/format_table_unicode_box` | `gcloud compute zones list --format=table[box](name,status)` | EXACT (1 req) | EXACT | 626.29 | 7.62 | **82.2x** |
| `discrepancy_report_fixes/format_flattened_bare_sorted_aligned` | `gcloud projects describe demo-proj --format=flattened` | EXACT (1 req) | EXACT | 417.75 | 5.45 | **76.6x** |
| `version_help_errors/version_flag_exact` | `gcloud --version` | local | EXACT | 361.58 | 1.41 | **257.2x** |
| `version_help_errors/version_cmd_exact` | `gcloud version` | local | EXACT | 356.41 | 1.46 | **244.6x** |
| `version_help_errors/version_json_exact` | `gcloud version --format=json` | local | EXACT | 359.61 | 1.41 | **255.9x** |
| `version_help_errors/projects_list_help_exact` | `gcloud projects list --help` | local | EXACT | 384.54 | 1.85 | **207.9x** |
| `version_help_errors/projects_describe_help_exact` | `gcloud projects describe --help` | local | EXACT | 359.96 | 1.92 | **187.7x** |
| `version_help_errors/projects_group_help_exact` | `gcloud projects --help` | local | EXACT | 434.76 | 1.86 | **233.4x** |
| `version_help_errors/help_subcommand_projects_list_exact` | `gcloud help projects list` | local | EXACT | 396.90 | 2.21 | **179.2x** |
| `version_help_errors/storage_buckets_list_help_exact` | `gcloud storage buckets list --help` | local | EXACT | 547.94 | 3.00 | **182.3x** |
| `version_help_errors/bare_gcloud_exit_2` | `gcloud ` | local | EXACT | 683.91 | 1.46 | **468.8x** |
| `version_help_errors/invalid_top_level_command_exit_2` | `gcloud not-a-real-command` | local | EXACT | 712.16 | 1.66 | **429.3x** |
| `version_help_errors/projects_describe_missing_arg_exit_2_exact` | `gcloud projects describe` | local | EXACT | 310.23 | 1.91 | **162.2x** |
| `version_help_errors/projects_missing_subcmd_exit_2_exact` | `gcloud projects` | local | EXACT | 428.74 | 2.08 | **206.1x** |
| `version_help_errors/config_missing_subcmd_exit_2_exact` | `gcloud config` | local | EXACT | 393.07 | 1.86 | **211.0x** |
| `version_help_errors/projects_invalid_subcmd_exit_2_exact` | `gcloud projects not-a-real-subcmd` | local | EXACT | 456.37 | 2.07 | **220.7x** |
| `version_help_errors/empty_list_stderr_storage_buckets` | `gcloud storage buckets list --project=empty-storage-proj` | EXACT (1 req) | EXACT | 595.80 | 5.44 | **109.4x** |
| `version_help_errors/empty_list_stderr_config_configurations_filtered` | `gcloud config configurations list --filter=name=nonexistent-xyz` | local | EXACT | 362.74 | 1.63 | **222.9x** |
| `deep_parity_extensions/compute_regions_list_quota_table` | `gcloud compute regions list` | EXACT (1 req) | EXACT | 618.62 | 8.55 | **72.3x** |
| `deep_parity_extensions/iam_roles_describe_long_yaml_wrap` | `gcloud iam roles describe roles/editor` | EXACT (1 req) | EXACT | 403.07 | 6.62 | **60.9x** |
| `deep_parity_extensions/config_list_all_core_section` | `gcloud config list --all core/` | local | EXACT | 386.19 | 1.71 | **226.5x** |
| `deep_parity_extensions/config_list_all_core_json` | `gcloud config list --all core/ --format=json` | local | EXACT | 374.21 | 1.72 | **218.2x** |
| `deep_parity_extensions/config_list_all_compute_section` | `gcloud config list --all compute/` | local | EXACT | 409.38 | 1.90 | **215.3x** |
| `deep_parity_extensions/config_list_all_missing_slash_exit_1` | `gcloud config list --all core` | local | EXACT | 333.98 | 1.54 | **217.3x** |
| `deep_parity_extensions/config_set_unknown_prop_exit_1` | `gcloud config set core/nonexistent_prop foo` | local | EXACT | 392.35 | 1.96 | **200.4x** |
| `deep_parity_extensions/config_unset_unknown_prop_exit_1` | `gcloud config unset core/nonexistent_prop` | local | EXACT | 340.91 | 1.56 | **218.5x** |
| `deep_parity_extensions/config_set_missing_args_exit_2` | `gcloud config set` | local | EXACT | 377.57 | 1.40 | **269.5x** |
| `deep_parity_extensions/config_unset_missing_args_exit_2` | `gcloud config unset` | local | EXACT | 320.11 | 1.49 | **215.4x** |
| `deep_parity_extensions/config_get_missing_args_exit_2` | `gcloud config get` | local | EXACT | 311.40 | 1.55 | **200.4x** |
| `deep_parity_extensions/config_configurations_describe_missing_exit_1` | `gcloud config configurations describe nonexistent_cfg` | local | EXACT | 331.81 | 1.42 | **233.3x** |
| `deep_parity_extensions/topic_formats_exact` | `gcloud topic formats` | local | EXACT | 468.13 | 1.97 | **238.2x** |
| `deep_parity_extensions/topic_filters_exact` | `gcloud topic filters` | local | EXACT | 488.39 | 1.95 | **250.2x** |
| `deep_parity_extensions/short_help_projects_list` | `gcloud projects list -h` | local | EXACT | 311.02 | 2.22 | **140.3x** |
| `deep_parity_extensions/short_help_projects_group` | `gcloud projects -h` | local | EXACT | 391.29 | 1.50 | **260.7x** |
| `deep_parity_extensions/short_help_projects_describe` | `gcloud projects describe -h` | local | EXACT | 318.74 | 1.76 | **181.4x** |
| `deep_parity_extensions/short_help_config_set` | `gcloud config set -h` | local | EXACT | 363.25 | 2.54 | **142.8x** |
| `deep_parity_extensions/projects_list_regex_filter` | `gcloud projects list --filter=projectId~^demo- --format=value(projectId)` | EXACT (1 req) | EXACT | 427.82 | 5.41 | **79.0x** |
| `deep_parity_extensions/projects_list_no_user_output_enabled` | `gcloud projects list --no-user-output-enabled` | EXACT (1 req) | EXACT | 392.65 | 5.56 | **70.6x** |
| `deep_parity_extensions/config_list_no_user_output_enabled` | `gcloud config list --no-user-output-enabled` | local | EXACT | 371.27 | 1.49 | **249.2x** |
| `deep_parity_extensions/projects_list_text_projected_exact` | `gcloud projects list --format=text(projectId,name)` | EXACT (1 req) | EXACT | 418.75 | 5.36 | **78.2x** |
| `deep_parity_extensions/projects_list_flattened_projected_exact` | `gcloud projects list --format=flattened(projectId,name)` | EXACT (1 req) | EXACT | 421.96 | 5.51 | **76.6x** |
| `deep_parity_extensions/info_basic_version_value` | `gcloud info --format=value(basic.version)` | local | EXACT | 374.05 | 1.55 | **241.8x** |
| `deep_parity_extensions/info_config_active_name_value` | `gcloud info --format=value(config.active_config_name)` | local | EXACT | 376.91 | 1.67 | **225.4x** |
| `deep_parity_extensions/info_config_universe_domain_value` | `gcloud info --format=value(config.universe_domain)` | local | EXACT | 389.57 | 1.88 | **206.8x** |
| `adversarial_and_emulator_parity/unknown_short_flag_exit_2` | `gcloud projects list -z` | local | EXACT | 320.97 | 1.82 | **176.6x** |
| `adversarial_and_emulator_parity/invalid_verbosity_exit_2` | `gcloud projects list --verbosity=bogus` | local | EXACT | 320.54 | 1.93 | **166.0x** |
| `adversarial_and_emulator_parity/limit_on_non_list_exit_2` | `gcloud projects describe demo-proj --limit=1` | local | EXACT | 324.70 | 1.76 | **184.6x** |
| `adversarial_and_emulator_parity/invalid_filter_unbalanced_paren_exit_1` | `gcloud projects list --filter=(projectId=demo-proj` | local | EXACT | 333.90 | 1.72 | **194.1x** |
| `adversarial_and_emulator_parity/invalid_format_unknown_exit_1` | `gcloud projects list --format=bogusformat()` | local | EXACT | 372.95 | 1.81 | **205.9x** |
| `adversarial_and_emulator_parity/filter_spaced_operator_exact` | `gcloud services list --filter=config.name = compute.googleapis.com --format=value(config.name)` | EXACT (1 req) | EXACT | 414.58 | 6.75 | **61.4x** |
| `adversarial_and_emulator_parity/filter_wildcard_colon_exact` | `gcloud services list --filter=config.name:comp* --format=value(config.name)` | EXACT (1 req) | EXACT | 392.48 | 5.53 | **71.0x** |
| `adversarial_and_emulator_parity/filter_regex_escape_digits_exact` | `gcloud projects list --filter=projectNumber ~ "^123\d+" --format=value(projectId)` | EXACT (1 req) | EXACT | 428.22 | 5.34 | **80.2x** |
| `adversarial_and_emulator_parity/filter_in_list_syntax_exact` | `gcloud services list --filter=config.name=(compute.googleapis.com, iam.googleapis.com) --format=value(config.name)` | EXACT (1 req) | EXACT | 420.45 | 5.37 | **78.3x** |
| `adversarial_and_emulator_parity/filter_negative_literal_after_op_exact` | `gcloud services list --filter=config.name = compute.googleapis.com AND config.name != -compute --format=value(config.name)` | EXACT (1 req) | EXACT | 424.35 | 4.88 | **86.9x** |
| `adversarial_and_emulator_parity/format_json_projection_exact` | `gcloud projects list --limit=2 --format=json(projectId,name)` | EXACT (1 req) | EXACT | 402.56 | 5.36 | **75.0x** |
| `adversarial_and_emulator_parity/format_yaml_projection_exact` | `gcloud projects list --limit=1 --format=yaml(projectId)` | EXACT (1 req) | EXACT | 410.17 | 6.37 | **64.4x** |
| `adversarial_and_emulator_parity/format_boxed_table_with_title_exact` | `gcloud projects list --limit=2 --format=table[box,title='Projects'](projectId,name)` | EXACT (1 req) | EXACT | 420.16 | 5.28 | **79.6x** |
| `adversarial_and_emulator_parity/format_quoted_bracket_in_title_exact` | `gcloud projects list --limit=1 --format=table[title='a]b'](projectId)` | EXACT (1 req) | EXACT | 397.42 | 4.80 | **82.8x** |
| `adversarial_and_emulator_parity/config_list_single_property_exact` | `gcloud config list core/project` | local | EXACT | 404.37 | 1.72 | **234.7x** |
| `adversarial_and_emulator_parity/config_list_unset_single_property_exact` | `gcloud config list core/project` | local | EXACT | 368.21 | 1.61 | **229.3x** |
| `adversarial_and_emulator_parity/config_list_unqualified_property_exact` | `gcloud config list project` | local | EXACT | 408.44 | 1.68 | **243.3x** |
| `adversarial_and_emulator_parity/config_list_no_all_exact` | `gcloud config list --no-all` | local | EXACT | 394.59 | 2.00 | **196.9x** |
| `adversarial_and_emulator_parity/config_list_no_quiet_exit_2` | `gcloud config list --no-quiet` | local | EXACT | 326.46 | 2.00 | **163.0x** |
| `adversarial_and_emulator_parity/config_set_invalid_bool_exit_1` | `gcloud config set core/disable_usage_reporting notabool` | local | EXACT | 380.39 | 1.61 | **235.7x** |
| `adversarial_and_emulator_parity/config_configurations_delete_missing_arg_exit_2` | `gcloud config configurations delete` | local | EXACT | 333.71 | 1.45 | **230.0x** |
| `adversarial_and_emulator_parity/spanner_instances_list_default_table_exact` | `gcloud spanner instances list` | EXACT (1 req) | EXACT | 429.07 | 5.33 | **80.5x** |
| `adversarial_and_emulator_parity/spanner_databases_list_default_table_exact` | `gcloud spanner databases list --instance=prod-spanner` | EXACT (1 req) | EXACT | 426.09 | 6.31 | **67.6x** |
| `adversarial_and_emulator_parity/beta_compute_zones_list_api_version_exact` | `gcloud beta compute zones list --limit=2 --format=json` | EXACT (1 req) | EXACT | 573.67 | 8.72 | **65.8x** |
| `adversarial_and_emulator_parity/iam_roles_list_project_flag_exact` | `gcloud iam roles list --project=demo-proj --format=json` | EXACT (1 req) | EXACT | 414.60 | 6.15 | **67.4x** |
| `adversarial_and_emulator_parity/storage_buckets_list_display_schema_json` | `gcloud storage buckets list --format=json` | EXACT (1 req) | EXACT | 590.95 | 6.25 | **94.6x** |
| `adversarial_and_emulator_parity/storage_buckets_describe_display_schema_json` | `gcloud storage buckets describe gs://demo-bucket-1 --format=json` | EXACT (1 req) | EXACT | 548.79 | 5.97 | **91.9x** |
| `round3_adversarial_parity/format_config_ini_exact` | `gcloud projects list --limit=1 --format=config(projectId,name)` | EXACT (1 req) | EXACT | 426.16 | 5.07 | **84.0x** |
| `round3_adversarial_parity/format_value_terminator_exact` | `gcloud projects list --limit=2 --format=value[terminator=','](projectId)` | EXACT (1 req) | EXACT | 423.97 | 5.20 | **81.6x** |
| `round3_adversarial_parity/format_table_no_pad_exact` | `gcloud projects list --limit=2 --format=table[no-pad](projectId,name)` | EXACT (1 req) | EXACT | 421.21 | 4.81 | **87.6x** |
| `round3_adversarial_parity/format_table_space_before_proj_exact` | `gcloud projects list --limit=2 --format=table[no-heading] (projectId,name)` | EXACT (1 req) | EXACT | 423.56 | 5.17 | **81.9x** |
| `round3_adversarial_parity/format_json_with_transform_exact` | `gcloud projects list --limit=1 --format=json(projectId.upper())` | EXACT (1 req) | EXACT | 409.49 | 4.90 | **83.5x** |
| `round3_adversarial_parity/format_yesno_positional_exact` | `gcloud services list --limit=2 --format=value(config.name.yesno('Y','N'))` | EXACT (1 req) | EXACT | 403.64 | 5.58 | **72.3x** |
| `round3_adversarial_parity/format_slice_string_chars_exact` | `gcloud projects list --limit=1 --format=value(projectId.slice(0:4))` | EXACT (1 req) | EXACT | 423.80 | 5.37 | **79.0x** |
| `round3_adversarial_parity/format_slice_negative_index_exact` | `gcloud projects list --limit=1 --format=value(projectId.slice(-4:))` | EXACT (1 req) | EXACT | 434.87 | 5.26 | **82.7x** |
| `round3_adversarial_parity/format_bare_table_empty_proj_exit_1` | `gcloud projects list --limit=1 --format=table` | local | EXACT | 376.87 | 1.73 | **217.3x** |
| `round3_adversarial_parity/format_bare_csv_empty_proj_exit_1` | `gcloud projects list --limit=1 --format=csv` | local | EXACT | 366.37 | 1.71 | **214.3x** |
| `round3_adversarial_parity/format_bare_value_empty_proj_exit_1` | `gcloud projects list --limit=1 --format=value` | local | EXACT | 396.87 | 2.58 | **153.6x** |
| `round3_adversarial_parity/filter_mixed_and_or_unparenthesized_exit_1` | `gcloud services list --filter=config.name=a AND config.name=b OR config.name=c` | local | EXACT | 372.44 | 1.81 | **206.0x** |
| `round3_adversarial_parity/filter_double_equals_exit_1` | `gcloud services list --filter=config.name==compute.googleapis.com` | local | EXACT | 373.91 | 1.76 | **211.8x** |
| `round3_adversarial_parity/filter_not_equal_in_list_exit_1` | `gcloud services list --filter=config.name!=(compute.googleapis.com,iam.googleapis.com)` | local | EXACT | 380.16 | 2.02 | **188.1x** |
| `round3_adversarial_parity/filter_invalid_regex_exit_1` | `gcloud services list --filter=config.name~[invalid` | local | EXACT | 364.46 | 2.04 | **179.0x** |
| `round3_adversarial_parity/filter_equals_no_wildcard_glob_exact` | `gcloud services list --filter=config.name=comp* --format=value(config.name)` | EXACT (1 req) | EXACT | 412.37 | 5.72 | **72.0x** |
| `round3_adversarial_parity/unknown_command_help_flag_exit_2` | `gcloud definitely-not-a-command --help` | local | EXACT | 717.84 | 1.62 | **443.1x** |
| `round3_adversarial_parity/unknown_command_short_help_exit_2` | `gcloud definitely-not-a-command -h` | local | EXACT | 752.76 | 1.67 | **452.1x** |
| `round3_adversarial_parity/unknown_topic_exit_2` | `gcloud topic definitely-not-a-topic` | local | EXACT | 406.01 | 1.95 | **208.5x** |
| `round3_adversarial_parity/bare_beta_track_exit_2` | `gcloud beta` | local | EXACT | 679.66 | 1.93 | **351.8x** |
| `round3_adversarial_parity/missing_flag_value_before_next_flag_exit_2` | `gcloud projects list --project --format=json` | local | EXACT | 319.91 | 1.10 | **290.3x** |
| `round3_adversarial_parity/config_set_none_configuration_exit_1` | `gcloud config set core/project demo-proj --configuration=NONE` | local | EXACT | 393.67 | 1.49 | **264.2x** |
| `round3_adversarial_parity/config_list_page_size_rejected_exit_2` | `gcloud config list --page-size=5` | local | EXACT | 326.36 | 1.74 | **187.6x** |
| `round3_adversarial_parity/auth_list_uri_rejected_exit_2` | `gcloud auth list --uri` | local | EXACT | 303.99 | 1.45 | **209.8x** |
| `round3_adversarial_parity/auth_list_filter_account_exact` | `gcloud auth list --filter-account=nonexistent@example.com --format=json` | local | EXACT | 368.90 | 1.57 | **234.8x** |
| `round3_adversarial_parity/topic_configurations_bullets_exact` | `gcloud topic configurations` | local | EXACT | 964.23 | 2.61 | **369.7x** |
| `round3_adversarial_parity/help_config_set_bullets_exact` | `gcloud help config set` | local | EXACT | 949.76 | 2.75 | **345.1x** |
| `round3_adversarial_parity/projects_list_client_side_number_filter_exact` | `gcloud projects list --filter=projectNumber>200000000000 --format=value(projectId)` | EXACT (1 req) | EXACT | 405.93 | 5.02 | **80.8x** |
| `round3_adversarial_parity/edge_cache_removed_location_flag_rejected_exit_2` | `gcloud edge-cache keysets list --location=us-central1 --format=json` | local | EXACT | 405.51 | 2.40 | **169.0x** |
| `round3_adversarial_parity/edge_cache_keysets_list_global_wire_exact` | `gcloud edge-cache keysets list --format=json` | EXACT (1 req) | EXACT | 450.21 | 5.77 | **78.0x** |
| `round3_adversarial_parity/pubsub_lite_operations_list_regional_and_project_num_wire_exact` | `gcloud pubsub lite-operations list --location=us-central1 --format=json` | EXACT (2 req) | EXACT | 443.73 | 9.10 | **48.8x** |
| `round3_adversarial_parity/beyondcorp_operations_list_missing_location_exit_2` | `gcloud beyondcorp operations list --format=json` | local | EXACT | 325.39 | 2.11 | **154.3x** |
| `round3_adversarial_parity/pam_entitlements_list_missing_location_exit_2` | `gcloud pam entitlements list --format=json` | local | EXACT | 367.98 | 2.01 | **183.1x** |
| `round3_adversarial_parity/iam_sa_keys_list_managed_by_user_exact` | `gcloud iam service-accounts keys list --iam-account=runner@demo-proj.iam.gserviceaccount.com --managed-by=user --format=json` | EXACT (1 req) | EXACT | 418.33 | 5.62 | **74.4x** |
| `round3_adversarial_parity/iam_sa_keys_delete_exact` | `gcloud iam service-accounts keys delete abcdef1234567890 --iam-account=runner@demo-proj.iam.gserviceaccount.com --quiet` | EXACT (1 req) | EXACT | 384.74 | 6.16 | **62.5x** |
| `round3_adversarial_parity/projects_add_iam_policy_binding_with_condition_exact` | `gcloud projects add-iam-policy-binding demo-proj --member=serviceAccount:runner@demo-proj.iam.gserviceaccount.com --role=roles/logging.viewer --condition=expression=request.time < timestamp("2027-01-01T00:00:00Z"),title=parity-temp-cond --format=json` | EXACT (2 req) | EXACT | 514.78 | 8.33 | **61.8x** |
| `round3_adversarial_parity/projects_add_iam_policy_binding_basic_role_condition_rejected_exact` | `gcloud projects add-iam-policy-binding demo-proj --member=serviceAccount:runner@demo-proj.iam.gserviceaccount.com --role=roles/viewer --condition=expression=request.time < timestamp("2027-01-01T00:00:00Z"),title=parity-temp-cond` | local | EXACT | 365.91 | 1.81 | **202.4x** |
| `round3_adversarial_parity/projects_remove_iam_policy_binding_exact` | `gcloud projects remove-iam-policy-binding demo-proj --member=user:admin@example.com --role=roles/owner --format=json` | EXACT (2 req) | EXACT | 492.16 | 8.00 | **61.6x** |
| `round3_adversarial_parity/format_unquoted_value_terminator_comma_exit_1` | `gcloud config list --format=value[terminator=,](core.project)` | local | EXACT | 368.86 | 1.38 | **266.5x** |
| `round3_adversarial_parity/dataflow_jobs_list_no_region_warning_exact` | `gcloud dataflow jobs list --format=json` | EXACT (1 req) | EXACT | 423.25 | 4.80 | **88.1x** |
| `round4_adversarial_parity/format_list_two_columns_multiline` | `gcloud config list --format=list(core.project,compute.region)` | local | EXACT | 376.88 | 1.71 | **220.5x** |
| `round4_adversarial_parity/format_text_config_leaf_keys` | `gcloud config list --format=text(core.project,compute.region)` | local | EXACT | 373.84 | 1.58 | **236.5x** |
| `round4_adversarial_parity/format_flattened_config_leaf_keys` | `gcloud config list --format=flattened(core.project,compute.region)` | local | EXACT | 383.33 | 1.41 | **272.4x** |
| `round4_adversarial_parity/format_text_custom_label` | `gcloud config list --format=text(core.project:label=my_proj,compute.region)` | local | EXACT | 374.77 | 1.82 | **206.3x** |
| `round4_adversarial_parity/format_object_python_repr` | `gcloud config list core/project --format=object` | local | EXACT | 349.74 | 1.64 | **213.8x** |
| `round4_adversarial_parity/projection_firstof_chained_upper` | `gcloud config list --format=value(firstof(core.missing, compute.zone).upper())` | local | EXACT | 375.86 | 1.53 | **244.9x** |
| `round4_adversarial_parity/config_list_bare_section_without_slash_exit_1` | `gcloud config list compute` | local | EXACT | 331.84 | 1.75 | **189.5x** |
| `round4_adversarial_parity/info_basic_operating_system_json` | `gcloud info --format=json(basic.operating_system)` | local | EXACT | 380.73 | 1.65 | **230.6x** |
| `round4_adversarial_parity/config_list_empty_format_uses_default` | `gcloud config list --format=` | local | EXACT | 378.15 | 1.57 | **240.7x** |
| `round4_adversarial_parity/filter_grouped_leading_dash_not` | `gcloud projects list --filter=(-name~^Beta) --format=value(projectId)` | EXACT (1 req) | EXACT | 405.67 | 5.41 | **75.0x** |
| `round4_adversarial_parity/format_disable_with_projection` | `gcloud config list --format=disable(core.project)` | local | EXACT | 367.84 | 1.52 | **242.3x** |
| `round4_adversarial_parity/config_list_with_quiet_flag` | `gcloud config list --quiet` | local | EXACT | 393.51 | 1.50 | **262.2x** |
| `round4_adversarial_parity/version_with_extra_flag_matches_python` | `gcloud --version --not-a-real-flag` | local | EXACT | 380.60 | 1.33 | **287.0x** |
| `round4_adversarial_parity/bare_topic_exit_2` | `gcloud topic` | local | EXACT | 356.72 | 3.30 | **108.1x** |
| `round4_adversarial_parity/projects_describe_positional_help` | `gcloud projects describe demo-proj --help` | local | EXACT | 377.85 | 1.90 | **199.2x** |
| `round4_adversarial_parity/projects_list_repeated_sort_by_last_wins` | `gcloud projects list --sort-by=projectId --sort-by=~projectId --format=value(projectId)` | EXACT (1 req) | EXACT | 417.17 | 5.28 | **79.0x** |
| `round4_adversarial_parity/filter_quoted_double_equals_valid` | `gcloud projects list --filter=name="a==b" --format=value(projectId)` | EXACT (1 req) | EXACT | 403.64 | 5.04 | **80.0x** |
| `round4_adversarial_parity/filter_empty_parens_noop` | `gcloud projects list --filter=()` | EXACT (1 req) | EXACT | 443.48 | 5.19 | **85.5x** |
| `round4_adversarial_parity/filter_dangling_or_exit_1` | `gcloud projects list --filter=projectId=demo-proj OR` | local | EXACT | 333.11 | 1.79 | **185.6x** |
| `round5_adversarial_parity/config_set_core_http_timeout` | `gcloud config set core/http_timeout 120` | local | EXACT | 376.03 | 2.63 | **142.8x** |
| `round5_adversarial_parity/config_list_unknown_section_exit_1` | `gcloud config list bogus/` | local | EXACT | 334.00 | 1.46 | **229.4x** |
| `round5_adversarial_parity/beta_version_rejected_exit_2` | `gcloud beta --version` | local | EXACT | 301.78 | 1.30 | **232.1x** |
| `round5_adversarial_parity/alpha_version_invalid_choice_exit_2` | `gcloud alpha version` | local | EXACT | 638.09 | 1.55 | **411.4x** |
| `round5_adversarial_parity/project_short_flag_value_rejected_exit_2` | `gcloud --project -h version` | local | EXACT | 638.77 | 1.18 | **540.9x** |
| `round5_adversarial_parity/format_slice_single_index` | `gcloud projects list --limit=1 --format=value(projectId.slice(1))` | EXACT (1 req) | EXACT | 415.81 | 5.28 | **78.8x** |
| `round5_adversarial_parity/format_default_modifier_box` | `gcloud projects list --limit=1 --format=[box]` | EXACT (1 req) | EXACT | 427.56 | 5.22 | **82.0x** |
| `round5_adversarial_parity/format_flattened_nested_object` | `gcloud config list --format=flattened(core)` | local | EXACT | 395.83 | 1.59 | **249.6x** |
| `round5_adversarial_parity/format_config_export` | `gcloud config list --format=config[export]` | local | EXACT | 387.55 | 1.57 | **247.0x** |
| `round5_adversarial_parity/version_empty_format_default` | `gcloud version --format=` | local | EXACT | 341.27 | 1.50 | **228.1x** |
| `round5_adversarial_parity/filter_utf8_unquoted_non_ascii` | `gcloud config configurations list --filter=name=café --format=json` | local | EXACT | 375.69 | 1.64 | **228.5x** |
| `round5_adversarial_parity/filter_adjacent_trailing_equals_term` | `gcloud config configurations list --filter=name!=foo= name=default --format=value(name)` | local | EXACT | 362.55 | 1.50 | **242.2x** |
| `round5_adversarial_parity/filter_escaped_quote_double_equals` | `gcloud config configurations list --filter=name="a\"==b" --format=json` | local | EXACT | 360.57 | 1.68 | **214.6x** |
| `round5_adversarial_parity/filter_lt_list_rejected_exit_1` | `gcloud projects list --filter=projectId<(1)` | local | EXACT | 341.08 | 1.55 | **220.3x** |
| `round5_adversarial_parity/filter_empty_in_list_matches_zero` | `gcloud projects list --filter=projectId=() --format=json` | EXACT (1 req) | EXACT | 417.69 | 5.12 | **81.6x** |
| `round5_adversarial_parity/firstof_method_chained` | `gcloud config list --format=value(core.firstof(missing, project))` | local | EXACT | 397.95 | 1.52 | **262.2x** |
| `round5_adversarial_parity/meridian_ga_rejected_exit_2` | `gcloud meridian` | local | EXACT | 707.73 | 1.85 | **382.8x** |
| `round5_adversarial_parity/compute_machine_types_memory_gb` | `gcloud compute machine-types list --zones=us-central1-a` | EXACT (1 req) | EXACT | 569.21 | 7.77 | **73.2x** |
| `round6_adversarial_parity/config_set_storage_check_hashes_never` | `gcloud config set storage/check_hashes never` | local | EXACT | 377.13 | 2.70 | **139.9x** |
| `round6_adversarial_parity/config_list_api_endpoint_overrides_unset` | `gcloud config list api_endpoint_overrides/compute` | local | EXACT | 370.10 | 1.76 | **210.8x** |
| `round6_adversarial_parity/config_list_format_bracket_export` | `gcloud config list --format=[export]` | local | EXACT | 383.36 | 1.50 | **256.4x** |
| `round6_adversarial_parity/config_list_format_paren_projection` | `gcloud config list --format=(core.project)` | local | EXACT | 387.50 | 1.65 | **234.4x** |
| `round6_adversarial_parity/projects_table_space_before_paren` | `gcloud projects list --limit=2 --format=table (projectId,name)` | EXACT (1 req) | EXACT | 435.25 | 5.13 | **84.8x** |
| `round6_adversarial_parity/projects_format_no_box_override` | `gcloud projects list --limit=2 --format=table[box,no-box](projectId,name)` | EXACT (1 req) | EXACT | 413.22 | 6.09 | **67.8x** |
| `round6_adversarial_parity/projects_format_title_override` | `gcloud projects list --limit=2 --format=table[box,title='Old',title='Custom'](projectId,name)` | EXACT (1 req) | EXACT | 436.82 | 4.97 | **87.9x** |
| `round6_adversarial_parity/config_configs_flattened_custom_sep` | `gcloud config configurations list --format=flattened[separator='=']` | local | EXACT | 363.94 | 1.62 | **224.9x** |
| `round6_adversarial_parity/alpha_version_help_rejected_exit_2` | `gcloud alpha version --help` | local | EXACT | 673.81 | 1.68 | **401.1x** |
| `round6_adversarial_parity/meridian_help_rejected_exit_2` | `gcloud meridian --help` | local | EXACT | 726.41 | 1.96 | **370.4x** |
| `round6_adversarial_parity/beta_config_list_page_size_rejected_exit_2` | `gcloud beta config list --page-size=5` | local | EXACT | 311.40 | 1.39 | **223.5x** |
| `round6_adversarial_parity/topic_formats_unknown_flag_rejected_exit_2` | `gcloud topic formats --bogus` | local | EXACT | 307.67 | 2.25 | **136.6x** |
| `round6_adversarial_parity/filter_empty_lhs_rejected_exit_1` | `gcloud config configurations list --filter==foo` | local | EXACT | 335.59 | 1.44 | **233.0x** |
| `round6_adversarial_parity/filter_compound_empty_parens_rejected_exit_1` | `gcloud config configurations list --filter=name=default AND ()` | local | EXACT | 341.75 | 1.37 | **249.3x** |
| `round6_adversarial_parity/beta_ids_operations_list_track_isolated_exit_2` | `gcloud beta ids operations list` | local | EXACT | 306.69 | 1.58 | **193.9x** |
| `round7_adversarial_parity/config_list_format_default_is_yaml` | `gcloud config list --format=default` | local | EXACT | 380.83 | 2.44 | **156.3x** |
| `round7_adversarial_parity/config_configurations_list_format_default_is_yaml` | `gcloud config configurations list --format=default` | local | EXACT | 432.38 | 3.17 | **136.4x** |
| `round7_adversarial_parity/config_set_functions_gen2_bogus_rejected` | `gcloud config set functions/gen2 bogus` | local | EXACT | 389.18 | 1.66 | **235.0x** |
| `round7_adversarial_parity/config_set_functions_gen2_true` | `gcloud config set functions/gen2 true` | local | EXACT | 387.64 | 2.65 | **146.5x** |
| `round7_adversarial_parity/config_configurations_activate_none` | `gcloud config configurations activate NONE` | local | EXACT | 389.48 | 1.47 | **264.2x** |
| `round7_adversarial_parity/beta_managed_kafka_alpha_only_help_rejected_exit_2` | `gcloud beta managed-kafka schema-registries subjects describe --help` | local | EXACT | 373.94 | 1.77 | **210.8x** |
| `round7_adversarial_parity/beta_ids_operations_list_help_rejected_exit_2` | `gcloud beta ids operations list --help` | local | EXACT | 297.87 | 1.70 | **175.5x** |
| `round7_adversarial_parity/beta_bogus_help_rejected_exit_2` | `gcloud beta bogus --help` | local | EXACT | 726.45 | 1.53 | **473.3x** |
| `round7_adversarial_parity/filter_bare_eq_parens_rejected_exit_1` | `gcloud config configurations list --filter==()` | local | EXACT | 339.75 | 1.67 | **203.9x** |
| `round7_adversarial_parity/filter_spaced_eq_literal_rhs_valid` | `gcloud config configurations list --filter=name = = default` | local | EXACT | 359.59 | 1.66 | **217.1x** |
| `round7_adversarial_parity/filter_spaced_bang_eq_rejected_exit_1` | `gcloud config configurations list --filter=name ! = default` | local | EXACT | 361.94 | 1.47 | **246.7x** |
| `round7_adversarial_parity/config_configurations_flattened_nopad_sep_projected` | `gcloud config configurations list --format=flattened[no-pad,separator='='](name)` | local | EXACT | 364.75 | 1.69 | **215.8x** |
| `round7_adversarial_parity/config_list_export_then_no_export` | `gcloud config list --format=config[export,no-export]` | local | EXACT | 381.40 | 1.62 | **235.3x** |
| `round7_adversarial_parity/config_list_export_then_unset` | `gcloud config list --format=config[export,unset]` | local | EXACT | 392.05 | 1.52 | **257.4x** |
| `round7_adversarial_parity/projects_list_uri_with_empty_format` | `gcloud projects list --limit=2 --uri --format=` | EXACT (1 req) | EXACT | 394.62 | 5.30 | **74.5x** |
| `round8_adversarial_parity/config_get_universe_domain_default` | `gcloud config get core/universe_domain` | local | EXACT | 357.80 | 1.89 | **188.9x** |
| `round8_adversarial_parity/config_get_section_slash_error` | `gcloud config get core/` | local | EXACT | 325.68 | 1.49 | **219.2x** |
| `round8_adversarial_parity/config_configurations_describe_none` | `gcloud config configurations describe NONE` | local | EXACT | 349.70 | 2.48 | **141.0x** |
| `round8_adversarial_parity/info_configuration_none_json` | `gcloud info --configuration=NONE --format=json(config.paths.active_config_path,config.active_config_name)` | local | EXACT | 380.90 | 1.93 | **197.8x** |
| `round8_adversarial_parity/components_repositories_list_json` | `gcloud components repositories list --format=json` | local | EXACT | 326.69 | 1.56 | **209.8x** |
| `round8_adversarial_parity/filter_base64_double_eq_rhs_valid` | `gcloud config configurations list --filter=name=YWJj==` | local | EXACT | 372.81 | 1.68 | **221.4x** |
| `round8_adversarial_parity/filter_malformed_2char_op_gt_gt_exit_1` | `gcloud config configurations list --filter=name>>5` | local | EXACT | 327.40 | 1.56 | **210.4x** |
| `round8_adversarial_parity/filter_has_two_stars_exit_1` | `gcloud config configurations list --filter=name:d*a*t` | local | EXACT | 338.93 | 1.46 | **232.8x** |
| `round8_adversarial_parity/filter_in_list_eq_prefix_valid` | `gcloud config configurations list --filter=name=(=foo)` | local | EXACT | 379.89 | 1.76 | **215.2x** |
| `round8_adversarial_parity/filter_in_list_or_keyword_valid` | `gcloud config configurations list --filter=name=(default OR other)` | local | EXACT | 353.69 | 1.71 | **207.0x** |
| `round8_adversarial_parity/filter_key_transform_lower_valid` | `gcloud config configurations list --filter=name.lower()=default` | local | EXACT | 369.72 | 1.67 | **221.8x** |
| `round8_adversarial_parity/filter_global_search_ignores_json_keys` | `gcloud config configurations list --filter=is_active --format=value(name)` | local | EXACT | 361.65 | 1.94 | **186.6x** |
| `round8_adversarial_parity/format_json_dot_identity` | `gcloud config list --format=json(.)` | local | EXACT | 369.94 | 1.85 | **200.3x** |
| `round8_adversarial_parity/format_table_proj_then_attrs` | `gcloud config configurations list --format=table(name)[box]` | local | EXACT | 368.03 | 1.67 | **220.2x** |
| `round8_adversarial_parity/version_no_uri_rejected_exit_2` | `gcloud version --no-uri` | local | EXACT | 330.57 | 1.43 | **231.3x** |
| `round8_adversarial_parity/version_sort_by_rejected_exit_2` | `gcloud version --sort-by=name` | local | EXACT | 326.14 | 1.52 | **214.3x** |
| `round8_adversarial_parity/version_filter_rejected_exit_2` | `gcloud version --filter=a=b` | local | EXACT | 325.13 | 1.43 | **227.2x** |
| `round8_adversarial_parity/config_list_no_uri_rejected_exit_2` | `gcloud config list --no-uri` | local | EXACT | 344.24 | 1.35 | **254.2x** |
| `round8_adversarial_parity/beta_storage_ls_rejected_exit_2` | `gcloud beta storage ls` | local | EXACT | 644.46 | 2.49 | **259.0x** |
| `round8_adversarial_parity/emulators_pubsub_ga_rejected_exit_2` | `gcloud emulators pubsub env-init` | local | EXACT | 332.32 | 2.29 | **144.8x** |
| `round8_adversarial_parity/resource_manager_liens_ga_rejected_exit_2` | `gcloud resource-manager liens list` | local | EXACT | 326.73 | 2.60 | **125.8x** |
| `round8_adversarial_parity/alpha_error_reporting_help_rejected_exit_2` | `gcloud alpha error-reporting --help` | local | EXACT | 655.71 | 1.83 | **358.3x** |
| `round8_adversarial_parity/alpha_runtime_config_help_rejected_exit_2` | `gcloud alpha runtime-config --help` | local | EXACT | 646.14 | 1.89 | **341.5x** |
| `round8_adversarial_parity/bare_internal_key_help_rejected_exit_2` | `gcloud __bare__ --help` | local | EXACT | 730.98 | 1.66 | **439.8x** |
| `round9_adversarial_parity/multi_invalid_subformat_exit_1` | `gcloud config list --format=multi(core:format='bogus')` | local | EXACT | 357.63 | 1.46 | **244.4x** |
| `round9_adversarial_parity/multi_missing_key_empty` | `gcloud config list --format=multi(nonexistent:format='table(x)')` | local | EXACT | 381.77 | 1.57 | **243.8x** |
| `round9_adversarial_parity/filter_spaced_rhs_bang` | `gcloud config configurations list --filter=name = hello!world` | local | EXACT | 375.47 | 1.59 | **236.0x** |
| `round9_adversarial_parity/filter_spaced_rhs_double_colon` | `gcloud config configurations list --filter=name = ::1` | local | EXACT | 379.08 | 1.61 | **235.2x** |
| `round9_adversarial_parity/filter_unquoted_and_rhs_exit_1` | `gcloud config configurations list --filter=name=AND` | local | EXACT | 315.60 | 1.48 | **213.1x** |
| `round9_adversarial_parity/filter_operatorless_key_transform_exit_1` | `gcloud config configurations list --filter=name.basename()` | local | EXACT | 336.91 | 1.46 | **230.9x** |
| `round9_adversarial_parity/filter_bool_numeric_ordering` | `gcloud config configurations list --filter=is_active > 0 --format=value(name)` | local | EXACT | 365.05 | 1.52 | **239.5x** |
| `round9_adversarial_parity/format_json_missing_projection_null` | `gcloud config list --format=json(nonexistent)` | local | EXACT | 368.12 | 1.51 | **244.4x** |
| `round9_adversarial_parity/help_unknown_flag_exit_2` | `gcloud help --bogus` | local | EXACT | 308.95 | 1.47 | **209.6x** |
| `round9_adversarial_parity/help_unknown_short_flag_exit_2` | `gcloud help -x` | local | EXACT | 301.49 | 1.33 | **227.0x** |
| `round9_adversarial_parity/group_compute_unknown_flag_exit_2` | `gcloud compute --bogus` | local | EXACT | 308.89 | 7.71 | **40.1x** |
| `round9_adversarial_parity/group_topic_unknown_flag_exit_2` | `gcloud topic --bogus` | local | EXACT | 296.93 | 1.96 | **151.9x** |
| `round9_adversarial_parity/version_short_circuit_unknown_short_flag_exit_0` | `gcloud --version -x` | local | EXACT | 353.17 | 1.45 | **243.2x** |
| `round9_adversarial_parity/version_short_circuit_invalid_verbosity_exit_0` | `gcloud --version --verbosity=invalid` | local | EXACT | 367.25 | 1.45 | **253.6x** |
| `round9_adversarial_parity/beta_emulators_pubsub_env_unset_exit_2` | `gcloud beta emulators pubsub env-unset` | local | EXACT | 416.58 | 1.73 | **240.4x** |
| `round9_adversarial_parity/ai_datasets_list_exit_2` | `gcloud ai datasets list` | local | EXACT | 397.56 | 3.76 | **105.8x** |
| `round9_adversarial_parity/emulators_spanner_env_unset_exit_2` | `gcloud emulators spanner env-unset` | local | EXACT | 412.86 | 1.71 | **241.7x** |
