# gcloud-rs Byte-for-Byte Parity & Benchmark Report

- **Upstream Google Cloud SDK**: `595.0.0` (`python/3.14.10`)
- **Parity Pass Rate**: **485/485** (100.0%)
- **Wire Byte-for-Byte Exact**: **187/187**
- **Speedup vs Python gcloud**: **median 164.0x** (mean 153.5x, max 523.4x; median Python `382.37ms` vs Rust `2.09ms`)

| Suite / Case | Command | Wire Parity | Output Parity | Python (ms) | Rust (ms) | Speedup |
|---|---|---|---|---:|---:|---:|
| `config/set_project` | `gcloud config set project demo-proj` | local | EXACT | 379.18 | 14.61 | **26.0x** |
| `config/get_value_project` | `gcloud config get-value project` | local | EXACT | 318.65 | 1.75 | **182.1x** |
| `config/get_project` | `gcloud config get core/project` | local | EXACT | 323.92 | 1.92 | **168.5x** |
| `config/get_value_unset` | `gcloud config get-value compute/zone` | local | EXACT | 316.58 | 1.78 | **177.6x** |
| `config/unset_project` | `gcloud config unset project` | local | EXACT | 313.48 | 2.78 | **112.7x** |
| `config/list_properties` | `gcloud config list` | local | EXACT | 360.92 | 1.62 | **223.2x** |
| `config/list_properties_json` | `gcloud config list --format=json` | local | EXACT | 365.07 | 1.78 | **204.7x** |
| `config/configurations_list` | `gcloud config configurations list` | local | EXACT | 354.13 | 1.88 | **188.4x** |
| `config/configurations_create` | `gcloud config configurations create staging` | local | EXACT | 361.83 | 2.63 | **137.7x** |
| `config/configurations_create_no_activate` | `gcloud config configurations create staging --no-activate` | local | EXACT | 356.08 | 2.18 | **163.3x** |
| `auth/print_access_token_from_file` | `gcloud auth print-access-token` | local | EXACT | 371.70 | 2.11 | **176.1x** |
| `auth/auth_list_empty` | `gcloud auth list` | local | EXACT | 645.71 | 1.73 | **372.4x** |
| `projects/list_default_table` | `gcloud projects list` | EXACT (1 req) | EXACT | 423.56 | 5.29 | **80.0x** |
| `projects/list_json` | `gcloud projects list --format=json` | EXACT (1 req) | EXACT | 413.99 | 5.14 | **80.5x** |
| `projects/list_value_projection` | `gcloud projects list --format=value(projectId,projectNumber)` | EXACT (1 req) | EXACT | 430.70 | 5.09 | **84.6x** |
| `projects/list_filter` | `gcloud projects list --filter=projectId=demo-proj` | EXACT (1 req) | EXACT | 921.71 | 5.39 | **170.9x** |
| `projects/list_sort_and_limit` | `gcloud projects list --sort-by=~projectId --limit=2` | EXACT (1 req) | EXACT | 498.11 | 5.29 | **94.2x** |
| `projects/list_paginated` | `gcloud projects list --page-size=2` | EXACT (1 req) | EXACT | 676.89 | 5.24 | **129.1x** |
| `projects/describe_project` | `gcloud projects describe demo-proj` | EXACT (1 req) | EXACT | 567.38 | 6.17 | **92.0x** |
| `projects/describe_project_json` | `gcloud projects describe demo-proj --format=json` | EXACT (1 req) | EXACT | 412.44 | 5.24 | **78.8x** |
| `projects/get_iam_policy` | `gcloud projects get-iam-policy demo-proj` | EXACT (1 req) | EXACT | 437.85 | 6.32 | **69.3x** |
| `projects/organizations_list` | `gcloud organizations list` | EXACT (1 req) | EXACT | 425.84 | 5.14 | **82.9x** |
| `projects/organizations_describe` | `gcloud organizations describe 111222333444` | EXACT (1 req) | EXACT | 376.94 | 6.10 | **61.8x** |
| `projects/folders_list` | `gcloud resource-manager folders list --organization=111222333444` | EXACT (1 req) | EXACT | 404.84 | 5.31 | **76.3x** |
| `projects/folders_describe` | `gcloud resource-manager folders describe 444555666` | EXACT (1 req) | EXACT | 399.79 | 6.28 | **63.7x** |
| `compute/instances_list` | `gcloud compute instances list` | EXACT (1 req) | EXACT | 612.33 | 10.03 | **61.1x** |
| `compute/instances_list_zonal` | `gcloud compute instances list --zones=us-central1-a` | EXACT (1 req) | EXACT | 574.50 | 10.16 | **56.5x** |
| `compute/instances_describe` | `gcloud compute instances describe web-1 --zone=us-central1-a` | EXACT (1 req) | EXACT | 582.55 | 10.95 | **53.2x** |
| `compute/zones_list` | `gcloud compute zones list` | EXACT (1 req) | EXACT | 606.02 | 9.44 | **64.2x** |
| `compute/zones_describe` | `gcloud compute zones describe us-central1-a` | EXACT (1 req) | EXACT | 558.77 | 10.83 | **51.6x** |
| `compute/regions_list` | `gcloud compute regions list` | EXACT (1 req) | EXACT | 634.56 | 9.90 | **64.1x** |
| `compute/networks_list` | `gcloud compute networks list` | EXACT (1 req) | EXACT | 625.92 | 10.08 | **62.1x** |
| `compute/networks_describe` | `gcloud compute networks describe default` | EXACT (1 req) | EXACT | 572.90 | 10.60 | **54.1x** |
| `compute/firewall_rules_describe` | `gcloud compute firewall-rules describe default-allow-ssh` | EXACT (1 req) | EXACT | 557.04 | 10.32 | **54.0x** |
| `compute/project_info_describe` | `gcloud compute project-info describe` | EXACT (1 req) | EXACT | 611.02 | 10.46 | **58.4x** |
| `iam_services_billing/iam_sa_list` | `gcloud iam service-accounts list` | EXACT (1 req) | EXACT | 405.69 | 6.78 | **59.8x** |
| `iam_services_billing/iam_sa_describe` | `gcloud iam service-accounts describe runner@demo-proj.iam.gserviceaccount.com` | EXACT (1 req) | EXACT | 399.54 | 7.45 | **53.6x** |
| `iam_services_billing/iam_sa_keys_list` | `gcloud iam service-accounts keys list --iam-account=runner@demo-proj.iam.gserviceaccount.com` | EXACT (1 req) | EXACT | 416.74 | 6.72 | **62.0x** |
| `iam_services_billing/iam_roles_describe` | `gcloud iam roles describe roles/viewer` | EXACT (1 req) | EXACT | 396.10 | 7.49 | **52.9x** |
| `iam_services_billing/services_list` | `gcloud services list` | EXACT (1 req) | EXACT | 384.00 | 5.13 | **74.8x** |
| `iam_services_billing/billing_accounts_list` | `gcloud billing accounts list` | EXACT (1 req) | EXACT | 377.65 | 5.33 | **70.9x** |
| `iam_services_billing/billing_accounts_describe` | `gcloud billing accounts describe 012345-6789AB-CDEF01` | EXACT (1 req) | EXACT | 376.47 | 6.21 | **60.6x** |
| `iam_services_billing/billing_projects_describe` | `gcloud billing projects describe demo-proj` | EXACT (1 req) | EXACT | 402.74 | 6.34 | **63.5x** |
| `cloud_services/pubsub_topics_list` | `gcloud pubsub topics list` | EXACT (1 req) | EXACT | 398.04 | 6.38 | **62.4x** |
| `cloud_services/pubsub_topics_describe` | `gcloud pubsub topics describe events` | EXACT (1 req) | EXACT | 410.63 | 6.35 | **64.7x** |
| `cloud_services/pubsub_subscriptions_list` | `gcloud pubsub subscriptions list` | EXACT (1 req) | EXACT | 418.81 | 6.35 | **65.9x** |
| `cloud_services/secrets_list` | `gcloud secrets list` | EXACT (1 req) | EXACT | 402.55 | 5.32 | **75.6x** |
| `cloud_services/secrets_describe` | `gcloud secrets describe db-password` | EXACT (1 req) | EXACT | 387.31 | 6.26 | **61.8x** |
| `cloud_services/secrets_versions_list` | `gcloud secrets versions list db-password` | EXACT (1 req) | EXACT | 404.62 | 5.24 | **77.2x** |
| `cloud_services/secrets_versions_access` | `gcloud secrets versions access 1 --secret=db-password` | EXACT (1 req) | EXACT | 445.43 | 5.12 | **87.0x** |
| `cloud_services/dns_zones_list` | `gcloud dns managed-zones list` | EXACT (1 req) | EXACT | 400.37 | 5.38 | **74.4x** |
| `cloud_services/dns_zones_describe` | `gcloud dns managed-zones describe example-zone` | EXACT (1 req) | EXACT | 405.77 | 6.50 | **62.4x** |
| `cloud_services/kms_keyrings_list` | `gcloud kms keyrings list --location=global` | EXACT (1 req) | EXACT | 397.47 | 5.48 | **72.5x** |
| `cloud_services/kms_keys_list` | `gcloud kms keys list --location=global --keyring=prod-ring` | EXACT (1 req) | EXACT | 383.35 | 5.51 | **69.6x** |
| `cloud_services/sql_instances_list` | `gcloud sql instances list` | EXACT (1 req) | EXACT | 437.21 | 5.42 | **80.7x** |
| `cloud_services/sql_instances_describe` | `gcloud sql instances describe prod-pg` | EXACT (1 req) | EXACT | 401.45 | 6.24 | **64.3x** |
| `cloud_services/sql_databases_list` | `gcloud sql databases list --instance=prod-pg` | EXACT (1 req) | EXACT | 395.56 | 5.35 | **74.0x** |
| `cloud_services/artifacts_repos_list` | `gcloud artifacts repositories list --location=us-central1` | EXACT (1 req) | EXACT | 397.06 | 5.58 | **71.1x** |
| `cloud_services/builds_list` | `gcloud builds list` | EXACT (1 req) | EXACT | 452.91 | 5.52 | **82.0x** |
| `cloud_services/builds_describe` | `gcloud builds describe b-1001` | EXACT (1 req) | EXACT | 462.65 | 6.40 | **72.2x** |
| `cloud_services/container_clusters_list` | `gcloud container clusters list` | EXACT (1 req) | EXACT | 550.54 | 6.58 | **83.7x** |
| `cloud_services/container_clusters_describe` | `gcloud container clusters describe prod-cluster --region=us-central1` | EXACT (1 req) | EXACT | 584.53 | 7.27 | **80.4x** |
| `cloud_services/logging_logs_list` | `gcloud logging logs list` | EXACT (1 req) | EXACT | 403.15 | 5.34 | **75.5x** |
| `cloud_services/logging_sinks_list` | `gcloud logging sinks list` | EXACT (1 req) | EXACT | 432.87 | 5.23 | **82.7x** |
| `mutations_formats_errors/format_csv` | `gcloud projects list --format=csv(projectId,name)` | EXACT (1 req) | EXACT | 424.04 | 5.16 | **82.2x** |
| `mutations_formats_errors/format_yaml` | `gcloud projects list --format=yaml` | EXACT (1 req) | EXACT | 411.23 | 7.37 | **55.8x** |
| `mutations_formats_errors/format_none` | `gcloud projects list --format=none` | EXACT (1 req) | EXACT | 427.48 | 5.21 | **82.1x** |
| `mutations_formats_errors/compute_zones_uri` | `gcloud compute zones list --uri` | EXACT (1 req) | EXACT | 639.44 | 15.09 | **42.4x** |
| `mutations_formats_errors/compute_instances_filter_running` | `gcloud compute instances list --filter=status=RUNNING` | EXACT (1 req) | EXACT | 599.15 | 9.95 | **60.2x** |
| `mutations_formats_errors/compute_networks_json` | `gcloud compute networks list --format=json` | EXACT (1 req) | EXACT | 671.72 | 9.81 | **68.5x** |
| `mutations_formats_errors/pubsub_topics_create` | `gcloud pubsub topics create new-topic` | EXACT (1 req) | EXACT | 480.98 | 6.50 | **74.0x** |
| `mutations_formats_errors/pubsub_topics_delete` | `gcloud pubsub topics delete events` | EXACT (1 req) | EXACT | 426.79 | 5.60 | **76.2x** |
| `mutations_formats_errors/pubsub_topics_publish` | `gcloud pubsub topics publish events --message=hello-rust` | EXACT (1 req) | EXACT | 457.13 | 6.48 | **70.6x** |
| `mutations_formats_errors/iam_sa_create` | `gcloud iam service-accounts create ci-bot --display-name=CI Bot` | EXACT (1 req) | EXACT | 447.68 | 6.84 | **65.5x** |
| `mutations_formats_errors/iam_sa_delete` | `gcloud iam service-accounts delete runner@demo-proj.iam.gserviceaccount.com --quiet` | EXACT (1 req) | EXACT | 383.31 | 6.93 | **55.3x** |
| `mutations_formats_errors/projects_delete_quiet` | `gcloud projects delete beta-proj --quiet` | EXACT (1 req) | EXACT | 436.76 | 5.44 | **80.3x** |
| `mutations_formats_errors/projects_undelete` | `gcloud projects undelete demo-proj` | EXACT (1 req) | EXACT | 451.36 | 5.20 | **86.9x** |
| `mutations_formats_errors/error_404_project_not_found` | `gcloud projects describe does-not-exist-proj` | EXACT (1 req) | EXACT | 360.90 | 5.09 | **70.8x** |
| `declarative_yaml/workflows_list_declarative` | `gcloud workflows list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 386.10 | 5.45 | **70.9x** |
| `declarative_yaml/workflows_describe_declarative` | `gcloud workflows describe my-wf --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 410.58 | 5.46 | **75.3x** |
| `declarative_yaml/active_directory_domains_list_declarative` | `gcloud active-directory domains list --format=json` | EXACT (1 req) | EXACT | 408.71 | 5.50 | **74.4x** |
| `data_services/spanner_instances_list` | `gcloud spanner instances list --format=json` | EXACT (1 req) | EXACT | 414.06 | 5.58 | **74.2x** |
| `data_services/spanner_instances_describe` | `gcloud spanner instances describe prod-spanner` | EXACT (1 req) | EXACT | 426.48 | 6.61 | **64.5x** |
| `data_services/spanner_databases_list` | `gcloud spanner databases list --instance=prod-spanner --format=json` | EXACT (1 req) | EXACT | 409.88 | 5.57 | **73.6x** |
| `data_services/spanner_databases_describe` | `gcloud spanner databases describe orders --instance=prod-spanner` | EXACT (1 req) | EXACT | 424.57 | 6.31 | **67.3x** |
| `data_services/bigtable_instances_list` | `gcloud bigtable instances list --format=json` | EXACT (1 req) | EXACT | 395.93 | 5.55 | **71.3x** |
| `data_services/bigtable_instances_describe` | `gcloud bigtable instances describe bt-prod` | EXACT (1 req) | EXACT | 389.93 | 6.39 | **61.0x** |
| `data_services/bigtable_clusters_list` | `gcloud bigtable clusters list --format=json` | EXACT (1 req) | EXACT | 564.19 | 5.38 | **104.8x** |
| `data_services/firestore_databases_list` | `gcloud firestore databases list --format=json` | EXACT (1 req) | EXACT | 364.82 | 5.45 | **66.9x** |
| `data_services/firestore_databases_describe` | `gcloud firestore databases describe --database=(default)` | EXACT (1 req) | EXACT | 510.74 | 6.32 | **80.9x** |
| `data_services/alloydb_clusters_list` | `gcloud alloydb clusters list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 428.87 | 5.21 | **82.3x** |
| `data_services/alloydb_clusters_describe` | `gcloud alloydb clusters describe alloy-1 --region=us-central1` | EXACT (1 req) | EXACT | 421.61 | 6.57 | **64.1x** |
| `data_services/dataproc_clusters_list` | `gcloud dataproc clusters list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 426.09 | 5.39 | **79.1x** |
| `data_services/dataproc_clusters_describe` | `gcloud dataproc clusters describe spark-1 --region=us-central1` | EXACT (1 req) | EXACT | 415.74 | 6.51 | **63.9x** |
| `data_services/composer_environments_list` | `gcloud composer environments list --locations=us-central1 --format=json` | EXACT (1 req) | EXACT | 445.53 | 5.43 | **82.1x** |
| `data_services/scheduler_jobs_list` | `gcloud scheduler jobs list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 426.09 | 5.46 | **78.1x** |
| `data_services/scheduler_jobs_describe` | `gcloud scheduler jobs describe daily-backup --location=us-central1` | EXACT (1 req) | EXACT | 455.76 | 6.23 | **73.1x** |
| `platform_ai_security/tasks_queues_list` | `gcloud tasks queues list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 429.96 | 5.10 | **84.3x** |
| `platform_ai_security/tasks_queues_describe` | `gcloud tasks queues describe email-queue --location=us-central1` | EXACT (1 req) | EXACT | 413.26 | 6.24 | **66.3x** |
| `platform_ai_security/monitoring_policies_list` | `gcloud monitoring policies list --format=json` | EXACT (1 req) | EXACT | 454.94 | 5.24 | **86.9x** |
| `platform_ai_security/monitoring_channels_list_beta` | `gcloud beta monitoring channels list --format=json` | EXACT (1 req) | EXACT | 423.29 | 5.29 | **80.0x** |
| `platform_ai_security/deploy_pipelines_list` | `gcloud deploy delivery-pipelines list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 438.25 | 5.54 | **79.1x** |
| `platform_ai_security/eventarc_triggers_list` | `gcloud eventarc triggers list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 382.51 | 5.20 | **73.6x** |
| `platform_ai_security/redis_instances_list` | `gcloud redis instances list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 424.20 | 5.54 | **76.5x** |
| `platform_ai_security/redis_instances_describe` | `gcloud redis instances describe cache-1 --region=us-central1` | EXACT (1 req) | EXACT | 421.12 | 6.50 | **64.8x** |
| `platform_ai_security/memcache_instances_list` | `gcloud memcache instances list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 406.62 | 5.38 | **75.6x** |
| `platform_ai_security/filestore_instances_describe` | `gcloud filestore instances describe nfs-1 --zone=us-central1-a` | EXACT (1 req) | EXACT | 560.95 | 6.19 | **90.7x** |
| `platform_ai_security/app_describe` | `gcloud app describe` | EXACT (1 req) | EXACT | 477.35 | 6.10 | **78.3x** |
| `platform_ai_security/ai_custom_jobs_list` | `gcloud ai custom-jobs list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 486.28 | 5.49 | **88.6x** |
| `platform_ai_security/ai_models_list` | `gcloud ai models list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 483.78 | 5.59 | **86.6x** |
| `platform_ai_security/ai_endpoints_list` | `gcloud ai endpoints list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 481.16 | 5.60 | **85.9x** |
| `platform_ai_security/org_policies_list` | `gcloud org-policies list --project=demo-proj --format=json` | EXACT (1 req) | EXACT | 376.50 | 5.29 | **71.1x** |
| `platform_ai_security/privateca_pools_list` | `gcloud privateca pools list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 385.62 | 5.37 | **71.8x** |
| `platform_ai_security/api_gateway_apis_list` | `gcloud api-gateway apis list --format=json` | EXACT (1 req) | EXACT | 425.65 | 5.22 | **81.5x** |
| `storage_and_tracks/beta_projects_list` | `gcloud beta projects list` | EXACT (1 req) | EXACT | 496.01 | 5.24 | **94.7x** |
| `storage_and_tracks/alpha_projects_describe` | `gcloud alpha projects describe demo-proj` | EXACT (1 req) | EXACT | 699.00 | 6.41 | **109.0x** |
| `storage_and_tracks/beta_compute_zones_list` | `gcloud beta compute zones list` | EXACT (1 req) | EXACT | 691.83 | 9.79 | **70.7x** |
| `storage_and_tracks/container_clusters_get_credentials` | `gcloud container clusters get-credentials prod-cluster --region=us-central1` | EXACT (1 req) | EXACT | 587.58 | 7.37 | **79.8x** |
| `real_world_fidelity/iam_sa_list_proto3_json` | `gcloud iam service-accounts list --format=json` | EXACT (1 req) | EXACT | 390.43 | 6.58 | **59.3x** |
| `real_world_fidelity/iam_sa_list_proto3_table` | `gcloud iam service-accounts list` | EXACT (1 req) | EXACT | 409.55 | 6.61 | **61.9x** |
| `real_world_fidelity/logging_logs_list_json` | `gcloud logging logs list --format=json` | EXACT (1 req) | EXACT | 431.85 | 5.44 | **79.4x** |
| `real_world_fidelity/org_policies_list_missing_scope` | `gcloud org-policies list --format=json` | local | EXACT | 310.25 | 1.90 | **163.5x** |
| `real_world_fidelity/projects_describe_retry_429` | `gcloud projects describe flaky-429-proj --format=json` | EXACT (2 req) | EXACT | 1441.31 | 1006.51 | **1.4x** |
| `real_world_fidelity/projects_describe_retry_503` | `gcloud projects describe flaky-503-proj --format=json` | EXACT (2 req) | EXACT | 2094.45 | 1006.30 | **2.1x** |
| `real_world_fidelity/billing_project_describe_disabled` | `gcloud billing projects describe billing-disabled-proj --format=json` | EXACT (1 req) | EXACT | 405.86 | 5.30 | **76.6x** |
| `real_world_fidelity/kms_keyrings_billing_disabled_400` | `gcloud kms keyrings list --project=billing-disabled-proj --location=global --format=json` | EXACT (1 req) | EXACT | 622.32 | 5.77 | **107.9x** |
| `real_world_fidelity/alloydb_clusters_billing_disabled_403` | `gcloud alloydb clusters list --project=billing-disabled-proj --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 390.52 | 5.52 | **70.8x** |
| `pagination_auth_formats/services_list_paginated_2req_keepalive` | `gcloud services list --page-size=1 --format=json` | EXACT (2 req) | EXACT | 429.75 | 5.71 | **75.3x** |
| `pagination_auth_formats/services_list_paginated_early_limit` | `gcloud services list --page-size=1 --limit=1 --format=json` | EXACT (1 req) | EXACT | 465.33 | 5.37 | **86.7x** |
| `pagination_auth_formats/projects_list_paginated_all` | `gcloud projects list --page-size=2 --format=json` | EXACT (1 req) | EXACT | 456.46 | 5.29 | **86.3x** |
| `pagination_auth_formats/projects_list_paginated_early_limit` | `gcloud projects list --page-size=2 --limit=2 --format=json` | EXACT (1 req) | EXACT | 412.49 | 5.28 | **78.2x** |
| `pagination_auth_formats/pubsub_list_with_quota_project_header` | `gcloud pubsub topics list --format=json` | EXACT (1 req) | EXACT | 401.98 | 5.40 | **74.4x** |
| `pagination_auth_formats/format_value_multi_col` | `gcloud projects list --format=value(projectId,name)` | EXACT (1 req) | EXACT | 394.29 | 5.37 | **73.5x** |
| `pagination_auth_formats/format_csv_multi_col` | `gcloud projects list --format=csv(projectId,name)` | EXACT (1 req) | EXACT | 414.42 | 5.36 | **77.3x** |
| `pagination_auth_formats/format_list_bullet` | `gcloud projects list --format=list(projectId)` | EXACT (1 req) | EXACT | 406.13 | 5.38 | **75.5x** |
| `pagination_auth_formats/format_text_key_val` | `gcloud projects describe demo-proj --format=text(projectId,name)` | EXACT (1 req) | EXACT | 415.69 | 5.27 | **78.9x** |
| `pagination_auth_formats/format_flattened` | `gcloud projects describe demo-proj --format=flattened(projectId,name)` | EXACT (1 req) | EXACT | 373.87 | 5.25 | **71.2x** |
| `pagination_auth_formats/format_get_single` | `gcloud projects describe demo-proj --format=get(projectId)` | EXACT (1 req) | EXACT | 382.42 | 5.05 | **75.7x** |
| `pagination_auth_formats/sort_by_reverse_project_id` | `gcloud projects list --sort-by=~projectId --format=value(projectId)` | EXACT (1 req) | EXACT | 411.78 | 5.25 | **78.5x** |
| `pagination_auth_formats/filter_compound_or` | `gcloud projects list --filter=projectId=alpha-proj OR projectId=beta-proj --format=value(projectId)` | EXACT (1 req) | EXACT | 395.97 | 5.45 | **72.6x** |
| `pagination_auth_formats/compute_instances_flatten_nics` | `gcloud compute instances list --flatten=networkInterfaces[] --format=value(name,networkInterfaces.networkIP)` | EXACT (1 req) | EXACT | 669.16 | 10.15 | **65.9x** |
| `discrepancy_report_fixes/unrecognized_flag_rejected_exit_2` | `gcloud projects list --not-a-real-flag` | local | EXACT | 330.38 | 2.04 | **162.0x** |
| `discrepancy_report_fixes/compute_routers_list_aggregated` | `gcloud compute routers list --format=json` | EXACT (1 req) | EXACT | 558.36 | 9.81 | **56.9x** |
| `discrepancy_report_fixes/artifacts_repos_list_all_locations` | `gcloud artifacts repositories list --format=json` | EXACT (2 req) | EXACT | 447.08 | 9.26 | **48.3x** |
| `discrepancy_report_fixes/storage_ls_empty_project_exits_1` | `gcloud storage ls --project=empty-storage-proj` | EXACT (1 req) | EXACT | 527.03 | 5.52 | **95.5x** |
| `discrepancy_report_fixes/monitoring_channels_ga_rejected_exit_2` | `gcloud monitoring channels list --format=json` | local | EXACT | 296.60 | 2.16 | **137.6x** |
| `discrepancy_report_fixes/config_get_value_unknown_prop_exit_1` | `gcloud config get-value core/nonexistent_prop` | local | EXACT | 319.37 | 1.63 | **195.6x** |
| `discrepancy_report_fixes/projects_get_iam_policy_urlsafe_etag` | `gcloud projects get-iam-policy demo-proj --format=json` | EXACT (1 req) | EXACT | 449.84 | 5.34 | **84.2x** |
| `discrepancy_report_fixes/artifacts_locations_list_projected_json` | `gcloud artifacts locations list --format=json` | EXACT (1 req) | EXACT | 411.55 | 5.45 | **75.6x** |
| `discrepancy_report_fixes/compute_project_info_quota_floats` | `gcloud compute project-info describe --format=json` | EXACT (1 req) | EXACT | 568.63 | 9.55 | **59.5x** |
| `discrepancy_report_fixes/format_table_unicode_box` | `gcloud compute zones list --format=table[box](name,status)` | EXACT (1 req) | EXACT | 608.28 | 9.88 | **61.5x** |
| `discrepancy_report_fixes/format_flattened_bare_sorted_aligned` | `gcloud projects describe demo-proj --format=flattened` | EXACT (1 req) | EXACT | 445.64 | 5.26 | **84.6x** |
| `version_help_errors/version_flag_exact` | `gcloud --version` | local | EXACT | 360.47 | 1.50 | **241.1x** |
| `version_help_errors/version_cmd_exact` | `gcloud version` | local | EXACT | 396.29 | 1.62 | **245.1x** |
| `version_help_errors/version_json_exact` | `gcloud version --format=json` | local | EXACT | 348.84 | 1.49 | **234.3x** |
| `version_help_errors/projects_list_help_exact` | `gcloud projects list --help` | local | EXACT | 386.34 | 1.95 | **197.7x** |
| `version_help_errors/projects_describe_help_exact` | `gcloud projects describe --help` | local | EXACT | 371.29 | 2.07 | **179.5x** |
| `version_help_errors/projects_group_help_exact` | `gcloud projects --help` | local | EXACT | 454.60 | 2.03 | **224.1x** |
| `version_help_errors/help_subcommand_projects_list_exact` | `gcloud help projects list` | local | EXACT | 395.84 | 1.85 | **214.3x** |
| `version_help_errors/storage_buckets_list_help_exact` | `gcloud storage buckets list --help` | local | EXACT | 561.51 | 3.17 | **177.4x** |
| `version_help_errors/bare_gcloud_exit_2` | `gcloud ` | local | EXACT | 688.80 | 1.53 | **449.9x** |
| `version_help_errors/invalid_top_level_command_exit_2` | `gcloud not-a-real-command` | local | EXACT | 741.95 | 1.63 | **454.6x** |
| `version_help_errors/projects_describe_missing_arg_exit_2_exact` | `gcloud projects describe` | local | EXACT | 314.31 | 2.08 | **151.3x** |
| `version_help_errors/projects_missing_subcmd_exit_2_exact` | `gcloud projects` | local | EXACT | 428.99 | 2.07 | **207.3x** |
| `version_help_errors/config_missing_subcmd_exit_2_exact` | `gcloud config` | local | EXACT | 390.95 | 1.96 | **199.5x** |
| `version_help_errors/projects_invalid_subcmd_exit_2_exact` | `gcloud projects not-a-real-subcmd` | local | EXACT | 452.85 | 1.76 | **257.4x** |
| `version_help_errors/empty_list_stderr_storage_buckets` | `gcloud storage buckets list --project=empty-storage-proj` | EXACT (1 req) | EXACT | 546.03 | 5.48 | **99.6x** |
| `version_help_errors/empty_list_stderr_config_configurations_filtered` | `gcloud config configurations list --filter=name=nonexistent-xyz` | local | EXACT | 412.43 | 1.92 | **214.4x** |
| `deep_parity_extensions/compute_regions_list_quota_table` | `gcloud compute regions list` | EXACT (1 req) | EXACT | 641.82 | 10.00 | **64.2x** |
| `deep_parity_extensions/iam_roles_describe_long_yaml_wrap` | `gcloud iam roles describe roles/editor` | EXACT (1 req) | EXACT | 411.07 | 7.62 | **53.9x** |
| `deep_parity_extensions/config_list_all_core_section` | `gcloud config list --all core/` | local | EXACT | 448.19 | 1.91 | **235.1x** |
| `deep_parity_extensions/config_list_all_core_json` | `gcloud config list --all core/ --format=json` | local | EXACT | 382.37 | 2.09 | **183.0x** |
| `deep_parity_extensions/config_list_all_compute_section` | `gcloud config list --all compute/` | local | EXACT | 369.18 | 1.85 | **199.4x** |
| `deep_parity_extensions/config_list_all_missing_slash_exit_1` | `gcloud config list --all core` | local | EXACT | 331.96 | 1.76 | **188.5x** |
| `deep_parity_extensions/config_set_unknown_prop_exit_1` | `gcloud config set core/nonexistent_prop foo` | local | EXACT | 366.31 | 1.68 | **218.7x** |
| `deep_parity_extensions/config_unset_unknown_prop_exit_1` | `gcloud config unset core/nonexistent_prop` | local | EXACT | 301.18 | 1.68 | **179.8x** |
| `deep_parity_extensions/config_set_missing_args_exit_2` | `gcloud config set` | local | EXACT | 363.24 | 1.68 | **216.9x** |
| `deep_parity_extensions/config_unset_missing_args_exit_2` | `gcloud config unset` | local | EXACT | 299.66 | 1.56 | **192.0x** |
| `deep_parity_extensions/config_get_missing_args_exit_2` | `gcloud config get` | local | EXACT | 297.46 | 1.64 | **180.9x** |
| `deep_parity_extensions/config_configurations_describe_missing_exit_1` | `gcloud config configurations describe nonexistent_cfg` | local | EXACT | 322.18 | 1.79 | **180.0x** |
| `deep_parity_extensions/topic_formats_exact` | `gcloud topic formats` | local | EXACT | 457.42 | 1.80 | **254.1x** |
| `deep_parity_extensions/topic_filters_exact` | `gcloud topic filters` | local | EXACT | 480.05 | 2.02 | **237.6x** |
| `deep_parity_extensions/short_help_projects_list` | `gcloud projects list -h` | local | EXACT | 325.90 | 1.93 | **169.0x** |
| `deep_parity_extensions/short_help_projects_group` | `gcloud projects -h` | local | EXACT | 360.01 | 1.90 | **189.1x** |
| `deep_parity_extensions/short_help_projects_describe` | `gcloud projects describe -h` | local | EXACT | 304.56 | 1.93 | **157.9x** |
| `deep_parity_extensions/short_help_config_set` | `gcloud config set -h` | local | EXACT | 344.86 | 2.41 | **142.9x** |
| `deep_parity_extensions/projects_list_regex_filter` | `gcloud projects list --filter=projectId~^demo- --format=value(projectId)` | EXACT (1 req) | EXACT | 387.71 | 5.31 | **73.0x** |
| `deep_parity_extensions/projects_list_no_user_output_enabled` | `gcloud projects list --no-user-output-enabled` | EXACT (1 req) | EXACT | 415.57 | 5.25 | **79.1x** |
| `deep_parity_extensions/config_list_no_user_output_enabled` | `gcloud config list --no-user-output-enabled` | local | EXACT | 349.99 | 1.62 | **216.6x** |
| `deep_parity_extensions/projects_list_text_projected_exact` | `gcloud projects list --format=text(projectId,name)` | EXACT (1 req) | EXACT | 466.96 | 5.44 | **85.8x** |
| `deep_parity_extensions/projects_list_flattened_projected_exact` | `gcloud projects list --format=flattened(projectId,name)` | EXACT (1 req) | EXACT | 437.39 | 5.28 | **82.8x** |
| `deep_parity_extensions/info_basic_version_value` | `gcloud info --format=value(basic.version)` | local | EXACT | 341.77 | 1.92 | **178.0x** |
| `deep_parity_extensions/info_config_active_name_value` | `gcloud info --format=value(config.active_config_name)` | local | EXACT | 350.77 | 1.80 | **195.2x** |
| `deep_parity_extensions/info_config_universe_domain_value` | `gcloud info --format=value(config.universe_domain)` | local | EXACT | 360.44 | 1.91 | **189.2x** |
| `adversarial_and_emulator_parity/unknown_short_flag_exit_2` | `gcloud projects list -z` | local | EXACT | 306.32 | 1.78 | **172.0x** |
| `adversarial_and_emulator_parity/invalid_verbosity_exit_2` | `gcloud projects list --verbosity=bogus` | local | EXACT | 306.23 | 1.79 | **170.8x** |
| `adversarial_and_emulator_parity/limit_on_non_list_exit_2` | `gcloud projects describe demo-proj --limit=1` | local | EXACT | 308.28 | 1.75 | **175.9x** |
| `adversarial_and_emulator_parity/invalid_filter_unbalanced_paren_exit_1` | `gcloud projects list --filter=(projectId=demo-proj` | local | EXACT | 347.05 | 1.99 | **174.6x** |
| `adversarial_and_emulator_parity/invalid_format_unknown_exit_1` | `gcloud projects list --format=bogusformat()` | local | EXACT | 349.95 | 1.95 | **179.7x** |
| `adversarial_and_emulator_parity/filter_spaced_operator_exact` | `gcloud services list --filter=config.name = compute.googleapis.com --format=value(config.name)` | EXACT (1 req) | EXACT | 380.02 | 5.28 | **72.0x** |
| `adversarial_and_emulator_parity/filter_wildcard_colon_exact` | `gcloud services list --filter=config.name:comp* --format=value(config.name)` | EXACT (1 req) | EXACT | 378.58 | 6.07 | **62.4x** |
| `adversarial_and_emulator_parity/filter_regex_escape_digits_exact` | `gcloud projects list --filter=projectNumber ~ "^123\d+" --format=value(projectId)` | EXACT (1 req) | EXACT | 438.43 | 5.83 | **75.2x** |
| `adversarial_and_emulator_parity/filter_in_list_syntax_exact` | `gcloud services list --filter=config.name=(compute.googleapis.com, iam.googleapis.com) --format=value(config.name)` | EXACT (1 req) | EXACT | 390.34 | 5.56 | **70.2x** |
| `adversarial_and_emulator_parity/filter_negative_literal_after_op_exact` | `gcloud services list --filter=config.name = compute.googleapis.com AND config.name != -compute --format=value(config.name)` | EXACT (1 req) | EXACT | 386.41 | 5.30 | **72.9x** |
| `adversarial_and_emulator_parity/format_json_projection_exact` | `gcloud projects list --limit=2 --format=json(projectId,name)` | EXACT (1 req) | EXACT | 432.44 | 5.16 | **83.9x** |
| `adversarial_and_emulator_parity/format_yaml_projection_exact` | `gcloud projects list --limit=1 --format=yaml(projectId)` | EXACT (1 req) | EXACT | 434.38 | 6.24 | **69.7x** |
| `adversarial_and_emulator_parity/format_boxed_table_with_title_exact` | `gcloud projects list --limit=2 --format=table[box,title='Projects'](projectId,name)` | EXACT (1 req) | EXACT | 402.56 | 5.17 | **77.9x** |
| `adversarial_and_emulator_parity/format_quoted_bracket_in_title_exact` | `gcloud projects list --limit=1 --format=table[title='a]b'](projectId)` | EXACT (1 req) | EXACT | 390.78 | 5.24 | **74.6x** |
| `adversarial_and_emulator_parity/config_list_single_property_exact` | `gcloud config list core/project` | local | EXACT | 383.90 | 1.78 | **215.1x** |
| `adversarial_and_emulator_parity/config_list_unset_single_property_exact` | `gcloud config list core/project` | local | EXACT | 375.85 | 1.93 | **194.3x** |
| `adversarial_and_emulator_parity/config_list_unqualified_property_exact` | `gcloud config list project` | local | EXACT | 390.39 | 1.74 | **223.8x** |
| `adversarial_and_emulator_parity/config_list_no_all_exact` | `gcloud config list --no-all` | local | EXACT | 387.78 | 1.83 | **212.4x** |
| `adversarial_and_emulator_parity/config_list_no_quiet_exit_2` | `gcloud config list --no-quiet` | local | EXACT | 333.57 | 1.84 | **181.6x** |
| `adversarial_and_emulator_parity/config_set_invalid_bool_exit_1` | `gcloud config set core/disable_usage_reporting notabool` | local | EXACT | 408.83 | 1.78 | **229.7x** |
| `adversarial_and_emulator_parity/config_configurations_delete_missing_arg_exit_2` | `gcloud config configurations delete` | local | EXACT | 340.79 | 1.48 | **230.9x** |
| `adversarial_and_emulator_parity/spanner_instances_list_default_table_exact` | `gcloud spanner instances list` | EXACT (1 req) | EXACT | 420.05 | 5.34 | **78.7x** |
| `adversarial_and_emulator_parity/spanner_databases_list_default_table_exact` | `gcloud spanner databases list --instance=prod-spanner` | EXACT (1 req) | EXACT | 433.21 | 5.32 | **81.5x** |
| `adversarial_and_emulator_parity/beta_compute_zones_list_api_version_exact` | `gcloud beta compute zones list --limit=2 --format=json` | EXACT (1 req) | EXACT | 671.47 | 10.05 | **66.8x** |
| `adversarial_and_emulator_parity/iam_roles_list_project_flag_exact` | `gcloud iam roles list --project=demo-proj --format=json` | EXACT (1 req) | EXACT | 428.21 | 7.07 | **60.6x** |
| `adversarial_and_emulator_parity/storage_buckets_list_display_schema_json` | `gcloud storage buckets list --format=json` | EXACT (1 req) | EXACT | 538.22 | 5.38 | **100.0x** |
| `adversarial_and_emulator_parity/storage_buckets_describe_display_schema_json` | `gcloud storage buckets describe gs://demo-bucket-1 --format=json` | EXACT (1 req) | EXACT | 550.70 | 5.48 | **100.5x** |
| `round3_adversarial_parity/format_config_ini_exact` | `gcloud projects list --limit=1 --format=config(projectId,name)` | EXACT (1 req) | EXACT | 414.98 | 5.17 | **80.2x** |
| `round3_adversarial_parity/format_value_terminator_exact` | `gcloud projects list --limit=2 --format=value[terminator=','](projectId)` | EXACT (1 req) | EXACT | 439.71 | 5.41 | **81.3x** |
| `round3_adversarial_parity/format_table_no_pad_exact` | `gcloud projects list --limit=2 --format=table[no-pad](projectId,name)` | EXACT (1 req) | EXACT | 435.60 | 5.60 | **77.8x** |
| `round3_adversarial_parity/format_table_space_before_proj_exact` | `gcloud projects list --limit=2 --format=table[no-heading] (projectId,name)` | EXACT (1 req) | EXACT | 473.39 | 5.56 | **85.2x** |
| `round3_adversarial_parity/format_json_with_transform_exact` | `gcloud projects list --limit=1 --format=json(projectId.upper())` | EXACT (1 req) | EXACT | 461.02 | 5.58 | **82.7x** |
| `round3_adversarial_parity/format_yesno_positional_exact` | `gcloud services list --limit=2 --format=value(config.name.yesno('Y','N'))` | EXACT (1 req) | EXACT | 439.83 | 5.86 | **75.1x** |
| `round3_adversarial_parity/format_slice_string_chars_exact` | `gcloud projects list --limit=1 --format=value(projectId.slice(0:4))` | EXACT (1 req) | EXACT | 448.07 | 5.67 | **79.1x** |
| `round3_adversarial_parity/format_slice_negative_index_exact` | `gcloud projects list --limit=1 --format=value(projectId.slice(-4:))` | EXACT (1 req) | EXACT | 440.99 | 5.39 | **81.8x** |
| `round3_adversarial_parity/format_bare_table_empty_proj_exit_1` | `gcloud projects list --limit=1 --format=table` | local | EXACT | 387.73 | 1.81 | **214.1x** |
| `round3_adversarial_parity/format_bare_csv_empty_proj_exit_1` | `gcloud projects list --limit=1 --format=csv` | local | EXACT | 391.34 | 2.00 | **195.3x** |
| `round3_adversarial_parity/format_bare_value_empty_proj_exit_1` | `gcloud projects list --limit=1 --format=value` | local | EXACT | 388.82 | 1.96 | **198.7x** |
| `round3_adversarial_parity/filter_mixed_and_or_unparenthesized_exit_1` | `gcloud services list --filter=config.name=a AND config.name=b OR config.name=c` | local | EXACT | 373.69 | 1.90 | **196.4x** |
| `round3_adversarial_parity/filter_double_equals_exit_1` | `gcloud services list --filter=config.name==compute.googleapis.com` | local | EXACT | 373.27 | 2.00 | **187.1x** |
| `round3_adversarial_parity/filter_not_equal_in_list_exit_1` | `gcloud services list --filter=config.name!=(compute.googleapis.com,iam.googleapis.com)` | local | EXACT | 369.09 | 2.03 | **182.0x** |
| `round3_adversarial_parity/filter_invalid_regex_exit_1` | `gcloud services list --filter=config.name~[invalid` | local | EXACT | 350.21 | 2.05 | **170.7x** |
| `round3_adversarial_parity/filter_equals_no_wildcard_glob_exact` | `gcloud services list --filter=config.name=comp* --format=value(config.name)` | EXACT (1 req) | EXACT | 401.50 | 5.35 | **75.1x** |
| `round3_adversarial_parity/unknown_command_help_flag_exit_2` | `gcloud definitely-not-a-command --help` | local | EXACT | 751.07 | 1.53 | **490.3x** |
| `round3_adversarial_parity/unknown_command_short_help_exit_2` | `gcloud definitely-not-a-command -h` | local | EXACT | 716.49 | 1.53 | **468.6x** |
| `round3_adversarial_parity/unknown_topic_exit_2` | `gcloud topic definitely-not-a-topic` | local | EXACT | 404.01 | 1.86 | **217.6x** |
| `round3_adversarial_parity/bare_beta_track_exit_2` | `gcloud beta` | local | EXACT | 671.95 | 1.66 | **406.0x** |
| `round3_adversarial_parity/missing_flag_value_before_next_flag_exit_2` | `gcloud projects list --project --format=json` | local | EXACT | 322.22 | 1.03 | **311.3x** |
| `round3_adversarial_parity/config_set_none_configuration_exit_1` | `gcloud config set core/project demo-proj --configuration=NONE` | local | EXACT | 388.77 | 1.82 | **213.5x** |
| `round3_adversarial_parity/config_list_page_size_rejected_exit_2` | `gcloud config list --page-size=5` | local | EXACT | 313.49 | 1.53 | **204.9x** |
| `round3_adversarial_parity/auth_list_uri_rejected_exit_2` | `gcloud auth list --uri` | local | EXACT | 288.63 | 1.97 | **146.9x** |
| `round3_adversarial_parity/auth_list_filter_account_exact` | `gcloud auth list --filter-account=nonexistent@example.com --format=json` | local | EXACT | 325.95 | 1.83 | **178.3x** |
| `round3_adversarial_parity/topic_configurations_bullets_exact` | `gcloud topic configurations` | local | EXACT | 897.76 | 2.07 | **433.3x** |
| `round3_adversarial_parity/help_config_set_bullets_exact` | `gcloud help config set` | local | EXACT | 902.07 | 2.65 | **340.0x** |
| `round3_adversarial_parity/projects_list_client_side_number_filter_exact` | `gcloud projects list --filter=projectNumber>200000000000 --format=value(projectId)` | EXACT (1 req) | EXACT | 418.45 | 5.29 | **79.2x** |
| `round3_adversarial_parity/edge_cache_removed_location_flag_rejected_exit_2` | `gcloud edge-cache keysets list --location=us-central1 --format=json` | local | EXACT | 381.71 | 2.34 | **163.1x** |
| `round3_adversarial_parity/edge_cache_keysets_list_global_wire_exact` | `gcloud edge-cache keysets list --format=json` | EXACT (1 req) | EXACT | 463.89 | 5.76 | **80.5x** |
| `round3_adversarial_parity/pubsub_lite_operations_list_regional_and_project_num_wire_exact` | `gcloud pubsub lite-operations list --location=us-central1 --format=json` | EXACT (2 req) | EXACT | 459.42 | 8.52 | **53.9x** |
| `round3_adversarial_parity/beyondcorp_operations_list_missing_location_exit_2` | `gcloud beyondcorp operations list --format=json` | local | EXACT | 313.48 | 2.29 | **136.8x** |
| `round3_adversarial_parity/pam_entitlements_list_missing_location_exit_2` | `gcloud pam entitlements list --format=json` | local | EXACT | 350.46 | 2.19 | **160.4x** |
| `round3_adversarial_parity/iam_sa_keys_list_managed_by_user_exact` | `gcloud iam service-accounts keys list --iam-account=runner@demo-proj.iam.gserviceaccount.com --managed-by=user --format=json` | EXACT (1 req) | EXACT | 373.50 | 6.73 | **55.5x** |
| `round3_adversarial_parity/iam_sa_keys_delete_exact` | `gcloud iam service-accounts keys delete abcdef1234567890 --iam-account=runner@demo-proj.iam.gserviceaccount.com --quiet` | EXACT (1 req) | EXACT | 371.18 | 6.60 | **56.3x** |
| `round3_adversarial_parity/projects_add_iam_policy_binding_with_condition_exact` | `gcloud projects add-iam-policy-binding demo-proj --member=serviceAccount:runner@demo-proj.iam.gserviceaccount.com --role=roles/logging.viewer --condition=expression=request.time < timestamp("2027-01-01T00:00:00Z"),title=parity-temp-cond --format=json` | EXACT (2 req) | EXACT | 510.43 | 8.55 | **59.7x** |
| `round3_adversarial_parity/projects_add_iam_policy_binding_basic_role_condition_rejected_exact` | `gcloud projects add-iam-policy-binding demo-proj --member=serviceAccount:runner@demo-proj.iam.gserviceaccount.com --role=roles/viewer --condition=expression=request.time < timestamp("2027-01-01T00:00:00Z"),title=parity-temp-cond` | local | EXACT | 365.83 | 1.90 | **192.5x** |
| `round3_adversarial_parity/projects_remove_iam_policy_binding_exact` | `gcloud projects remove-iam-policy-binding demo-proj --member=user:admin@example.com --role=roles/owner --format=json` | EXACT (2 req) | EXACT | 521.53 | 8.64 | **60.4x** |
| `round3_adversarial_parity/format_unquoted_value_terminator_comma_exit_1` | `gcloud config list --format=value[terminator=,](core.project)` | local | EXACT | 377.50 | 1.54 | **245.6x** |
| `round3_adversarial_parity/dataflow_jobs_list_no_region_warning_exact` | `gcloud dataflow jobs list --format=json` | EXACT (1 req) | EXACT | 422.20 | 5.18 | **81.5x** |
| `round4_adversarial_parity/format_list_two_columns_multiline` | `gcloud config list --format=list(core.project,compute.region)` | local | EXACT | 356.74 | 1.70 | **209.7x** |
| `round4_adversarial_parity/format_text_config_leaf_keys` | `gcloud config list --format=text(core.project,compute.region)` | local | EXACT | 354.31 | 1.85 | **191.1x** |
| `round4_adversarial_parity/format_flattened_config_leaf_keys` | `gcloud config list --format=flattened(core.project,compute.region)` | local | EXACT | 372.36 | 1.82 | **204.8x** |
| `round4_adversarial_parity/format_text_custom_label` | `gcloud config list --format=text(core.project:label=my_proj,compute.region)` | local | EXACT | 365.56 | 1.73 | **211.3x** |
| `round4_adversarial_parity/format_object_python_repr` | `gcloud config list core/project --format=object` | local | EXACT | 331.27 | 1.81 | **182.7x** |
| `round4_adversarial_parity/projection_firstof_chained_upper` | `gcloud config list --format=value(firstof(core.missing, compute.zone).upper())` | local | EXACT | 385.66 | 1.72 | **224.6x** |
| `round4_adversarial_parity/config_list_bare_section_without_slash_exit_1` | `gcloud config list compute` | local | EXACT | 340.75 | 1.63 | **208.7x** |
| `round4_adversarial_parity/info_basic_operating_system_json` | `gcloud info --format=json(basic.operating_system)` | local | EXACT | 381.12 | 1.91 | **199.5x** |
| `round4_adversarial_parity/config_list_empty_format_uses_default` | `gcloud config list --format=` | local | EXACT | 368.73 | 1.78 | **207.3x** |
| `round4_adversarial_parity/filter_grouped_leading_dash_not` | `gcloud projects list --filter=(-name~^Beta) --format=value(projectId)` | EXACT (1 req) | EXACT | 427.61 | 5.45 | **78.5x** |
| `round4_adversarial_parity/format_disable_with_projection` | `gcloud config list --format=disable(core.project)` | local | EXACT | 356.72 | 1.63 | **219.1x** |
| `round4_adversarial_parity/config_list_with_quiet_flag` | `gcloud config list --quiet` | local | EXACT | 374.99 | 1.60 | **234.5x** |
| `round4_adversarial_parity/version_with_extra_flag_matches_python` | `gcloud --version --not-a-real-flag` | local | EXACT | 336.71 | 1.50 | **223.7x** |
| `round4_adversarial_parity/bare_topic_exit_2` | `gcloud topic` | local | EXACT | 346.54 | 2.73 | **127.2x** |
| `round4_adversarial_parity/projects_describe_positional_help` | `gcloud projects describe demo-proj --help` | local | EXACT | 386.34 | 1.93 | **200.5x** |
| `round4_adversarial_parity/projects_list_repeated_sort_by_last_wins` | `gcloud projects list --sort-by=projectId --sort-by=~projectId --format=value(projectId)` | EXACT (1 req) | EXACT | 398.02 | 5.35 | **74.3x** |
| `round4_adversarial_parity/filter_quoted_double_equals_valid` | `gcloud projects list --filter=name="a==b" --format=value(projectId)` | EXACT (1 req) | EXACT | 384.19 | 5.10 | **75.3x** |
| `round4_adversarial_parity/filter_empty_parens_noop` | `gcloud projects list --filter=()` | EXACT (1 req) | EXACT | 422.94 | 5.20 | **81.4x** |
| `round4_adversarial_parity/filter_dangling_or_exit_1` | `gcloud projects list --filter=projectId=demo-proj OR` | local | EXACT | 326.43 | 1.79 | **182.1x** |
| `round5_adversarial_parity/config_set_core_http_timeout` | `gcloud config set core/http_timeout 120` | local | EXACT | 367.69 | 2.31 | **159.2x** |
| `round5_adversarial_parity/config_list_unknown_section_exit_1` | `gcloud config list bogus/` | local | EXACT | 326.70 | 1.87 | **174.9x** |
| `round5_adversarial_parity/beta_version_rejected_exit_2` | `gcloud beta --version` | local | EXACT | 304.45 | 1.45 | **210.4x** |
| `round5_adversarial_parity/alpha_version_invalid_choice_exit_2` | `gcloud alpha version` | local | EXACT | 671.00 | 1.44 | **467.3x** |
| `round5_adversarial_parity/project_short_flag_value_rejected_exit_2` | `gcloud --project -h version` | local | EXACT | 649.07 | 1.24 | **523.4x** |
| `round5_adversarial_parity/format_slice_single_index` | `gcloud projects list --limit=1 --format=value(projectId.slice(1))` | EXACT (1 req) | EXACT | 406.68 | 6.05 | **67.2x** |
| `round5_adversarial_parity/format_default_modifier_box` | `gcloud projects list --limit=1 --format=[box]` | EXACT (1 req) | EXACT | 405.66 | 5.24 | **77.4x** |
| `round5_adversarial_parity/format_flattened_nested_object` | `gcloud config list --format=flattened(core)` | local | EXACT | 365.01 | 1.63 | **224.2x** |
| `round5_adversarial_parity/format_config_export` | `gcloud config list --format=config[export]` | local | EXACT | 372.30 | 1.69 | **220.8x** |
| `round5_adversarial_parity/version_empty_format_default` | `gcloud version --format=` | local | EXACT | 357.30 | 1.48 | **241.4x** |
| `round5_adversarial_parity/filter_utf8_unquoted_non_ascii` | `gcloud config configurations list --filter=name=café --format=json` | local | EXACT | 362.95 | 1.65 | **219.4x** |
| `round5_adversarial_parity/filter_adjacent_trailing_equals_term` | `gcloud config configurations list --filter=name!=foo= name=default --format=value(name)` | local | EXACT | 347.63 | 1.67 | **208.5x** |
| `round5_adversarial_parity/filter_escaped_quote_double_equals` | `gcloud config configurations list --filter=name="a\"==b" --format=json` | local | EXACT | 343.18 | 1.71 | **200.8x** |
| `round5_adversarial_parity/filter_lt_list_rejected_exit_1` | `gcloud projects list --filter=projectId<(1)` | local | EXACT | 330.95 | 1.90 | **174.3x** |
| `round5_adversarial_parity/filter_empty_in_list_matches_zero` | `gcloud projects list --filter=projectId=() --format=json` | EXACT (1 req) | EXACT | 400.64 | 5.21 | **76.8x** |
| `round5_adversarial_parity/firstof_method_chained` | `gcloud config list --format=value(core.firstof(missing, project))` | local | EXACT | 370.25 | 1.68 | **220.5x** |
| `round5_adversarial_parity/meridian_ga_rejected_exit_2` | `gcloud meridian` | local | EXACT | 735.20 | 2.17 | **338.2x** |
| `round5_adversarial_parity/compute_machine_types_memory_gb` | `gcloud compute machine-types list --zones=us-central1-a` | EXACT (1 req) | EXACT | 567.67 | 9.51 | **59.7x** |
| `round6_adversarial_parity/config_set_storage_check_hashes_never` | `gcloud config set storage/check_hashes never` | local | EXACT | 363.42 | 2.13 | **170.5x** |
| `round6_adversarial_parity/config_list_api_endpoint_overrides_unset` | `gcloud config list api_endpoint_overrides/compute` | local | EXACT | 375.63 | 1.90 | **197.4x** |
| `round6_adversarial_parity/config_list_format_bracket_export` | `gcloud config list --format=[export]` | local | EXACT | 390.19 | 1.78 | **219.7x** |
| `round6_adversarial_parity/config_list_format_paren_projection` | `gcloud config list --format=(core.project)` | local | EXACT | 387.59 | 1.70 | **227.7x** |
| `round6_adversarial_parity/projects_table_space_before_paren` | `gcloud projects list --limit=2 --format=table (projectId,name)` | EXACT (1 req) | EXACT | 397.53 | 5.34 | **74.4x** |
| `round6_adversarial_parity/projects_format_no_box_override` | `gcloud projects list --limit=2 --format=table[box,no-box](projectId,name)` | EXACT (1 req) | EXACT | 402.19 | 5.34 | **75.3x** |
| `round6_adversarial_parity/projects_format_title_override` | `gcloud projects list --limit=2 --format=table[box,title='Old',title='Custom'](projectId,name)` | EXACT (1 req) | EXACT | 399.89 | 5.32 | **75.2x** |
| `round6_adversarial_parity/config_configs_flattened_custom_sep` | `gcloud config configurations list --format=flattened[separator='=']` | local | EXACT | 362.42 | 1.77 | **205.1x** |
| `round6_adversarial_parity/alpha_version_help_rejected_exit_2` | `gcloud alpha version --help` | local | EXACT | 659.11 | 1.56 | **423.3x** |
| `round6_adversarial_parity/meridian_help_rejected_exit_2` | `gcloud meridian --help` | local | EXACT | 748.75 | 2.18 | **343.3x** |
| `round6_adversarial_parity/beta_config_list_page_size_rejected_exit_2` | `gcloud beta config list --page-size=5` | local | EXACT | 314.92 | 1.70 | **185.7x** |
| `round6_adversarial_parity/topic_formats_unknown_flag_rejected_exit_2` | `gcloud topic formats --bogus` | local | EXACT | 288.73 | 2.21 | **130.9x** |
| `round6_adversarial_parity/filter_empty_lhs_rejected_exit_1` | `gcloud config configurations list --filter==foo` | local | EXACT | 322.00 | 1.73 | **185.8x** |
| `round6_adversarial_parity/filter_compound_empty_parens_rejected_exit_1` | `gcloud config configurations list --filter=name=default AND ()` | local | EXACT | 315.51 | 1.67 | **188.6x** |
| `round6_adversarial_parity/beta_ids_operations_list_track_isolated_exit_2` | `gcloud beta ids operations list` | local | EXACT | 299.88 | 1.79 | **167.3x** |
| `round7_adversarial_parity/config_list_format_default_is_yaml` | `gcloud config list --format=default` | local | EXACT | 376.30 | 2.96 | **127.0x** |
| `round7_adversarial_parity/config_configurations_list_format_default_is_yaml` | `gcloud config configurations list --format=default` | local | EXACT | 401.61 | 3.39 | **118.4x** |
| `round7_adversarial_parity/config_set_functions_gen2_bogus_rejected` | `gcloud config set functions/gen2 bogus` | local | EXACT | 373.64 | 1.83 | **203.6x** |
| `round7_adversarial_parity/config_set_functions_gen2_true` | `gcloud config set functions/gen2 true` | local | EXACT | 353.53 | 2.37 | **149.3x** |
| `round7_adversarial_parity/config_configurations_activate_none` | `gcloud config configurations activate NONE` | local | EXACT | 376.37 | 2.02 | **186.6x** |
| `round7_adversarial_parity/beta_managed_kafka_alpha_only_help_rejected_exit_2` | `gcloud beta managed-kafka schema-registries subjects describe --help` | local | EXACT | 380.29 | 2.04 | **186.7x** |
| `round7_adversarial_parity/beta_ids_operations_list_help_rejected_exit_2` | `gcloud beta ids operations list --help` | local | EXACT | 280.58 | 1.64 | **171.6x** |
| `round7_adversarial_parity/beta_bogus_help_rejected_exit_2` | `gcloud beta bogus --help` | local | EXACT | 692.73 | 1.70 | **406.5x** |
| `round7_adversarial_parity/filter_bare_eq_parens_rejected_exit_1` | `gcloud config configurations list --filter==()` | local | EXACT | 306.47 | 1.64 | **186.5x** |
| `round7_adversarial_parity/filter_spaced_eq_literal_rhs_valid` | `gcloud config configurations list --filter=name = = default` | local | EXACT | 353.67 | 1.87 | **189.3x** |
| `round7_adversarial_parity/filter_spaced_bang_eq_rejected_exit_1` | `gcloud config configurations list --filter=name ! = default` | local | EXACT | 305.15 | 1.50 | **202.9x** |
| `round7_adversarial_parity/config_configurations_flattened_nopad_sep_projected` | `gcloud config configurations list --format=flattened[no-pad,separator='='](name)` | local | EXACT | 375.95 | 2.01 | **186.8x** |
| `round7_adversarial_parity/config_list_export_then_no_export` | `gcloud config list --format=config[export,no-export]` | local | EXACT | 378.69 | 1.67 | **226.6x** |
| `round7_adversarial_parity/config_list_export_then_unset` | `gcloud config list --format=config[export,unset]` | local | EXACT | 372.23 | 1.95 | **191.4x** |
| `round7_adversarial_parity/projects_list_uri_with_empty_format` | `gcloud projects list --limit=2 --uri --format=` | EXACT (1 req) | EXACT | 380.78 | 5.31 | **71.8x** |
| `round8_adversarial_parity/config_get_universe_domain_default` | `gcloud config get core/universe_domain` | local | EXACT | 346.52 | 1.75 | **198.5x** |
| `round8_adversarial_parity/config_get_section_slash_error` | `gcloud config get core/` | local | EXACT | 317.06 | 1.62 | **196.0x** |
| `round8_adversarial_parity/config_configurations_describe_none` | `gcloud config configurations describe NONE` | local | EXACT | 373.36 | 2.67 | **139.7x** |
| `round8_adversarial_parity/info_configuration_none_json` | `gcloud info --configuration=NONE --format=json(config.paths.active_config_path,config.active_config_name)` | local | EXACT | 396.55 | 1.94 | **204.7x** |
| `round8_adversarial_parity/components_repositories_list_json` | `gcloud components repositories list --format=json` | local | EXACT | 317.02 | 1.49 | **213.5x** |
| `round8_adversarial_parity/filter_base64_double_eq_rhs_valid` | `gcloud config configurations list --filter=name=YWJj==` | local | EXACT | 344.89 | 1.75 | **196.7x** |
| `round8_adversarial_parity/filter_malformed_2char_op_gt_gt_exit_1` | `gcloud config configurations list --filter=name>>5` | local | EXACT | 323.86 | 1.70 | **191.1x** |
| `round8_adversarial_parity/filter_has_two_stars_exit_1` | `gcloud config configurations list --filter=name:d*a*t` | local | EXACT | 342.87 | 1.70 | **201.2x** |
| `round8_adversarial_parity/filter_in_list_eq_prefix_valid` | `gcloud config configurations list --filter=name=(=foo)` | local | EXACT | 368.81 | 2.01 | **183.2x** |
| `round8_adversarial_parity/filter_in_list_or_keyword_valid` | `gcloud config configurations list --filter=name=(default OR other)` | local | EXACT | 360.90 | 2.02 | **178.5x** |
| `round8_adversarial_parity/filter_key_transform_lower_valid` | `gcloud config configurations list --filter=name.lower()=default` | local | EXACT | 356.56 | 1.88 | **190.1x** |
| `round8_adversarial_parity/filter_global_search_ignores_json_keys` | `gcloud config configurations list --filter=is_active --format=value(name)` | local | EXACT | 356.33 | 1.72 | **207.5x** |
| `round8_adversarial_parity/format_json_dot_identity` | `gcloud config list --format=json(.)` | local | EXACT | 386.13 | 1.77 | **218.6x** |
| `round8_adversarial_parity/format_table_proj_then_attrs` | `gcloud config configurations list --format=table(name)[box]` | local | EXACT | 346.19 | 1.66 | **209.1x** |
| `round8_adversarial_parity/version_no_uri_rejected_exit_2` | `gcloud version --no-uri` | local | EXACT | 315.64 | 1.47 | **214.1x** |
| `round8_adversarial_parity/version_sort_by_rejected_exit_2` | `gcloud version --sort-by=name` | local | EXACT | 308.47 | 1.48 | **208.4x** |
| `round8_adversarial_parity/version_filter_rejected_exit_2` | `gcloud version --filter=a=b` | local | EXACT | 318.86 | 1.52 | **209.4x** |
| `round8_adversarial_parity/config_list_no_uri_rejected_exit_2` | `gcloud config list --no-uri` | local | EXACT | 329.61 | 1.48 | **222.9x** |
| `round8_adversarial_parity/beta_storage_ls_rejected_exit_2` | `gcloud beta storage ls` | local | EXACT | 628.81 | 2.39 | **263.2x** |
| `round8_adversarial_parity/emulators_pubsub_ga_rejected_exit_2` | `gcloud emulators pubsub env-init` | local | EXACT | 334.66 | 1.77 | **188.9x** |
| `round8_adversarial_parity/resource_manager_liens_ga_rejected_exit_2` | `gcloud resource-manager liens list` | local | EXACT | 318.07 | 2.11 | **150.8x** |
| `round8_adversarial_parity/alpha_error_reporting_help_rejected_exit_2` | `gcloud alpha error-reporting --help` | local | EXACT | 705.83 | 1.62 | **434.9x** |
| `round8_adversarial_parity/alpha_runtime_config_help_rejected_exit_2` | `gcloud alpha runtime-config --help` | local | EXACT | 664.64 | 1.64 | **404.8x** |
| `round8_adversarial_parity/bare_internal_key_help_rejected_exit_2` | `gcloud __bare__ --help` | local | EXACT | 714.89 | 1.73 | **414.2x** |
| `round9_adversarial_parity/multi_invalid_subformat_exit_1` | `gcloud config list --format=multi(core:format='bogus')` | local | EXACT | 341.44 | 1.60 | **213.1x** |
| `round9_adversarial_parity/multi_missing_key_empty` | `gcloud config list --format=multi(nonexistent:format='table(x)')` | local | EXACT | 368.42 | 1.74 | **212.3x** |
| `round9_adversarial_parity/filter_spaced_rhs_bang` | `gcloud config configurations list --filter=name = hello!world` | local | EXACT | 343.29 | 1.69 | **203.0x** |
| `round9_adversarial_parity/filter_spaced_rhs_double_colon` | `gcloud config configurations list --filter=name = ::1` | local | EXACT | 357.93 | 1.79 | **200.0x** |
| `round9_adversarial_parity/filter_unquoted_and_rhs_exit_1` | `gcloud config configurations list --filter=name=AND` | local | EXACT | 332.72 | 1.47 | **226.6x** |
| `round9_adversarial_parity/filter_operatorless_key_transform_exit_1` | `gcloud config configurations list --filter=name.basename()` | local | EXACT | 327.81 | 1.52 | **215.0x** |
| `round9_adversarial_parity/filter_bool_numeric_ordering` | `gcloud config configurations list --filter=is_active > 0 --format=value(name)` | local | EXACT | 383.18 | 1.97 | **194.4x** |
| `round9_adversarial_parity/format_json_missing_projection_null` | `gcloud config list --format=json(nonexistent)` | local | EXACT | 373.94 | 1.75 | **213.3x** |
| `round9_adversarial_parity/help_unknown_flag_exit_2` | `gcloud help --bogus` | local | EXACT | 293.06 | 1.76 | **166.9x** |
| `round9_adversarial_parity/help_unknown_short_flag_exit_2` | `gcloud help -x` | local | EXACT | 293.61 | 1.30 | **226.0x** |
| `round9_adversarial_parity/group_compute_unknown_flag_exit_2` | `gcloud compute --bogus` | local | EXACT | 307.81 | 12.05 | **25.6x** |
| `round9_adversarial_parity/group_topic_unknown_flag_exit_2` | `gcloud topic --bogus` | local | EXACT | 290.46 | 1.79 | **162.0x** |
| `round9_adversarial_parity/version_short_circuit_unknown_short_flag_exit_0` | `gcloud --version -x` | local | EXACT | 361.78 | 1.48 | **243.8x** |
| `round9_adversarial_parity/version_short_circuit_invalid_verbosity_exit_0` | `gcloud --version --verbosity=invalid` | local | EXACT | 362.17 | 1.53 | **236.2x** |
| `round9_adversarial_parity/beta_emulators_pubsub_env_unset_exit_2` | `gcloud beta emulators pubsub env-unset` | local | EXACT | 426.40 | 1.72 | **248.2x** |
| `round9_adversarial_parity/ai_datasets_list_exit_2` | `gcloud ai datasets list` | local | EXACT | 396.99 | 3.17 | **125.3x** |
| `round9_adversarial_parity/emulators_spanner_env_unset_exit_2` | `gcloud emulators spanner env-unset` | local | EXACT | 408.75 | 1.72 | **237.5x** |
| `round10_adversarial_parity/filter_neq_double_colon_rhs` | `gcloud config configurations list --filter=name!=::1` | local | EXACT | 380.94 | 1.72 | **222.1x** |
| `round10_adversarial_parity/filter_neq_bang_rhs` | `gcloud config configurations list --filter=name!=!ok` | local | EXACT | 361.27 | 2.04 | **176.9x** |
| `round10_adversarial_parity/filter_in_list_comma_or_keyword` | `gcloud config configurations list --filter=name=(default,OR,other)` | local | EXACT | 378.89 | 1.89 | **200.6x** |
| `round10_adversarial_parity/filter_spaced_unary_minus_negation` | `gcloud config configurations list --filter=- name=other --format=value(name)` | local | EXACT | 381.54 | 2.00 | **190.3x** |
| `round10_adversarial_parity/multi_missing_format_attr_exit_1` | `gcloud config list --format=multi(core)` | local | EXACT | 341.78 | 1.52 | **225.2x** |
| `round10_adversarial_parity/config_configurations_describe_all` | `gcloud config configurations describe default --all` | local | EXACT | 375.47 | 3.07 | **122.3x** |
| `round10_adversarial_parity/info_run_diagnostics_and_show_log_mutex_exit_2` | `gcloud info --run-diagnostics --show-log` | local | EXACT | 307.81 | 1.98 | **155.8x** |
| `round10_adversarial_parity/unknown_flag_before_command_no_swallow_exit_2` | `gcloud --bogus projects list` | local | EXACT | 322.18 | 2.08 | **154.7x** |
| `round10_adversarial_parity/double_negated_no_no_activate_exit_2` | `gcloud config configurations create c1 --no-no-activate` | local | EXACT | 361.71 | 2.14 | **169.2x** |
| `round10_adversarial_parity/ghost_configuration_describe_exit_1` | `gcloud --configuration=ghost config configurations describe ghost` | local | EXACT | 317.01 | 1.52 | **208.8x** |
| `round10_adversarial_parity/list_title_format_attr` | `gcloud config configurations list --format=list[title='Configs:'](name)` | local | EXACT | 356.78 | 1.71 | **209.1x** |
| `round10_adversarial_parity/format_duration_iso_8601` | `gcloud config configurations list --format=value(name.duration())` | local | EXACT | 345.72 | 1.77 | **195.3x** |
| `round11_adversarial_parity/bool_flag_explicit_value_exit_2` | `gcloud config list --all=true` | local | EXACT | 313.07 | 1.04 | **299.9x** |
| `round11_adversarial_parity/neg_bool_flag_explicit_value_exit_2` | `gcloud config list --no-all=true` | local | EXACT | 309.79 | 1.07 | **289.5x** |
| `round11_adversarial_parity/version_before_subcommand_exit_0` | `gcloud --version projects list` | local | EXACT | 342.39 | 1.47 | **233.1x** |
| `round11_adversarial_parity/components_list_extra_pos_exit_2` | `gcloud components list extra-pos` | local | EXACT | 312.69 | 1.49 | **209.3x** |
| `round11_adversarial_parity/workflows_describe_positional_as_flag_exit_2` | `gcloud workflows describe --workflow=wf1 --location=us-central1` | local | EXACT | 345.40 | 1.98 | **174.3x** |
| `round11_adversarial_parity/workflows_list_raw_page_token_flag_exit_2` | `gcloud workflows list --location=us-central1 --pageToken=abc` | local | EXACT | 341.60 | 2.04 | **167.5x** |
| `round11_adversarial_parity/dataplex_search_disable_paging_flags_exit_2` | `gcloud dataplex entries search foo --filter=bar` | local | EXACT | 351.67 | 2.96 | **119.0x** |
| `round11_adversarial_parity/healthcare_fhir_stores_ga_requires_version_exit_2` | `gcloud healthcare fhir-stores create s1 --dataset=d1 --location=us-central1` | local | EXACT | 341.73 | 3.51 | **97.4x** |
| `round11_adversarial_parity/healthcare_fhir_stores_ga_rejects_alpha_flag_exit_2` | `gcloud healthcare fhir-stores create s1 --dataset=d1 --location=us-central1 --version=r4 --enable-history-modifications` | local | EXACT | 397.64 | 4.43 | **89.8x** |
| `round11_adversarial_parity/ml_video_detect_labels_common_yaml_exit_2` | `gcloud ml video detect-labels` | local | EXACT | 326.77 | 2.26 | **144.8x** |
| `round11_adversarial_parity/info_basic_architecture_id_exact` | `gcloud info --format=value(basic.architecture.id)` | local | EXACT | 364.54 | 1.84 | **197.9x** |
| `round11_adversarial_parity/format_multi_separator_and_attrs_exact` | `gcloud config configurations list --format=multi[separator='---
'](name:label=NAME:format='value(.)')` | local | EXACT | 354.87 | 1.69 | **209.6x** |
| `round11_adversarial_parity/format_float_non_numeric_and_slice_invalid_exact` | `gcloud config configurations list --format=value(name.float(), name.slice(abc:def))` | local | EXACT | 358.45 | 1.80 | **198.7x** |
| `round11_adversarial_parity/filter_firstof_and_dangling_op_exact` | `gcloud config configurations list --filter=firstof(name, is_active)=default --format=value(name)` | local | EXACT | 354.78 | 1.80 | **197.2x** |
| `round12_adversarial_parity/version_before_beta_track_exit_0` | `gcloud --version beta` | local | EXACT | 353.72 | 1.59 | **222.6x** |
| `round12_adversarial_parity/short_v_before_alpha_track_exit_0` | `gcloud -v alpha` | local | EXACT | 345.79 | 1.46 | **237.0x** |
| `round12_adversarial_parity/beta_help_alpha_exit_0` | `gcloud beta help alpha` | local | EXACT | 780.07 | 1.69 | **462.4x** |
| `round12_adversarial_parity/storage_ls_rejects_limit_exit_2` | `gcloud storage ls --limit=1` | local | EXACT | 531.32 | 1.96 | **270.5x** |
| `round12_adversarial_parity/logging_read_rejects_page_size_exit_2` | `gcloud logging read --page-size=5` | local | EXACT | 318.38 | 2.01 | **158.5x** |
| `round12_adversarial_parity/iam_sa_list_rejects_page_size_exit_2` | `gcloud iam service-accounts list --page-size=5` | local | EXACT | 314.20 | 3.03 | **103.8x** |
| `round12_adversarial_parity/services_list_rejects_uri_exit_2` | `gcloud services list --uri` | local | EXACT | 313.36 | 2.11 | **148.5x** |
| `round12_adversarial_parity/scheduler_update_http_rejects_no_uri_exit_2` | `gcloud scheduler jobs update http j1 --no-uri` | local | EXACT | 397.79 | 2.05 | **194.2x** |
| `round12_adversarial_parity/workflows_describe_extra_pos_exit_2` | `gcloud workflows describe wf1 EXTRA --location=us-central1` | local | EXACT | 340.45 | 2.14 | **158.9x** |
| `round12_adversarial_parity/ml_video_detect_labels_extra_pos_exit_2` | `gcloud ml video detect-labels gs://b/o EXTRA` | local | EXACT | 332.33 | 2.97 | **111.8x** |
| `round12_adversarial_parity/workflows_describe_rejects_raw_name_flag_exit_2` | `gcloud workflows describe wf1 --location=us-central1 --name=foo` | local | EXACT | 345.50 | 2.16 | **160.3x** |
| `round12_adversarial_parity/workflows_deploy_rejects_bad_dict_arg_exit_2` | `gcloud workflows deploy wf1 --location=us-central1 --labels=notakv` | local | EXACT | 312.41 | 2.46 | **127.3x** |
| `round12_adversarial_parity/workflows_deploy_rejects_empty_dict_key_exit_2` | `gcloud workflows deploy wf1 --location=us-central1 --labels==val` | local | EXACT | 308.21 | 2.44 | **126.2x** |
| `round12_adversarial_parity/acm_perimeters_rejects_raw_enum_choice_exit_2` | `gcloud access-context-manager perimeters create p1 --title=t --policy=123 --perimeter-type=PERIMETER_TYPE_REGULAR` | local | EXACT | 411.44 | 3.43 | **120.0x** |
| `round12_adversarial_parity/workflows_deploy_rejects_bogus_choice_exit_2` | `gcloud workflows deploy wf1 --location=us-central1 --call-log-level=bogus` | local | EXACT | 334.51 | 2.18 | **153.4x** |
| `round12_adversarial_parity/config_auth_disable_ssl_validation_valid` | `gcloud config get-value auth/disable_ssl_validation` | local | EXACT | 328.01 | 1.77 | **185.1x** |
| `round12_adversarial_parity/config_core_disable_ssl_validation_invalid_exit_1` | `gcloud config get-value core/disable_ssl_validation` | local | EXACT | 321.98 | 1.81 | **178.1x** |
| `round12_adversarial_parity/config_sql_region_invalid_exit_1` | `gcloud config get-value sql/region` | local | EXACT | 326.02 | 1.69 | **193.1x** |
| `round12_adversarial_parity/format_multiple_attribute_blocks_exact` | `gcloud config configurations list --format=table[box][no-heading](name)` | local | EXACT | 355.42 | 1.65 | **214.9x** |
| `round12_adversarial_parity/format_empty_comma_columns_exit_1` | `gcloud config configurations list --format=table(,)` | local | EXACT | 321.39 | 1.67 | **192.7x** |
| `round12_adversarial_parity/filter_not_without_space_exact` | `gcloud config configurations list --filter=NOT(name=nonexistent) --format=value(name)` | local | EXACT | 349.36 | 1.69 | **206.8x** |
| `round12_adversarial_parity/projects_create_mutex_org_folder_exit_2` | `gcloud projects create p1 --organization=1 --folder=2` | local | EXACT | 324.04 | 1.92 | **168.8x** |
| `round12_adversarial_parity/compute_disks_list_mutex_zones_regions_exit_2` | `gcloud compute disks list --zones=us-central1-a --regions=us-central1` | local | EXACT | 321.78 | 5.92 | **54.3x** |
| `round12_adversarial_parity/compute_addresses_list_mutex_global_regions_exit_2` | `gcloud compute addresses list --global --regions=us-central1` | local | EXACT | 315.99 | 5.87 | **53.8x** |
| `round12_adversarial_parity/spanner_instances_create_mutex_nodes_pu_exit_2` | `gcloud spanner instances create i1 --config=c1 --description=d --nodes=1 --processing-units=100` | local | EXACT | 347.29 | 2.06 | **169.0x** |
| `round13_adversarial_parity/config_bogus_api_endpoint_override_exit_1` | `gcloud config get-value api_endpoint_overrides/nonexistent_fake_api` | local | EXACT | 356.88 | 1.76 | **203.1x** |
| `round13_adversarial_parity/config_proxy_type_invalid_choice_exit_1` | `gcloud config set proxy/type bogus_proto` | local | EXACT | 380.11 | 1.78 | **213.9x** |
| `round13_adversarial_parity/config_max_log_days_negative_exit_1` | `gcloud config set core/max_log_days -5` | local | EXACT | 373.46 | 1.74 | **214.3x** |
| `round13_adversarial_parity/config_configurations_list_limit_unlimited_exact` | `gcloud config configurations list --limit=unlimited` | local | EXACT | 361.69 | 1.74 | **208.5x** |
| `round13_adversarial_parity/config_configurations_list_rejects_page_size_exit_2` | `gcloud config configurations list --page-size=unlimited` | local | EXACT | 341.43 | 1.63 | **209.3x** |
| `round13_adversarial_parity/projects_list_extra_positional_exit_2` | `gcloud projects list unexpected-positional` | local | EXACT | 322.73 | 1.80 | **179.4x** |
| `round13_adversarial_parity/beta_help_projects_exit_0` | `gcloud beta help projects` | local | EXACT | 454.18 | 1.99 | **227.8x** |
| `round13_adversarial_parity/filter_implicit_and_with_or_exact` | `gcloud config configurations list --filter=name=default is_active=true OR name=other --format=value(name)` | local | EXACT | 350.02 | 1.72 | **203.0x** |
| `round13_adversarial_parity/filter_empty_in_list_comma_exit_1` | `gcloud config configurations list --filter=name=(,)` | local | EXACT | 309.85 | 1.74 | **178.5x** |
| `round13_adversarial_parity/filter_trailing_in_list_comma_exit_1` | `gcloud config configurations list --filter=name=(default,)` | local | EXACT | 318.80 | 1.52 | **209.2x** |
| `round13_adversarial_parity/format_huge_array_index_no_panic_exact` | `gcloud config configurations list --format=json(name[9223372036854775807].yesno(no='x'))` | local | EXACT | 349.45 | 1.71 | **204.8x** |
| `round13_adversarial_parity/format_sub_backref_exact` | `gcloud config configurations list --format=value(name.sub('^(def)(.*)$', '\1-\2'))` | local | EXACT | 346.32 | 2.11 | **164.0x** |
| `round13_adversarial_parity/container_clusters_list_mutex_zone_region_exit_2` | `gcloud container clusters list --zone=us-central1-a --region=us-central1` | local | EXACT | 348.18 | 3.24 | **107.4x** |
| `round13_adversarial_parity/services_list_mutex_available_enabled_exit_2` | `gcloud services list --available --enabled` | local | EXACT | 303.76 | 1.85 | **164.4x** |
| `round13_adversarial_parity/iam_roles_describe_predefined_with_project_exit_1` | `gcloud iam roles describe roles/viewer --project=p1` | local | EXACT | 327.23 | 3.16 | **103.7x** |
| `round13_adversarial_parity/logging_read_mutex_org_project_exit_2` | `gcloud logging read --organization=1 --project=p1` | local | EXACT | 313.68 | 1.94 | **161.4x** |
| `round13_adversarial_parity/logging_read_partial_view_flags_exit_2` | `gcloud logging read --location=global` | local | EXACT | 294.56 | 1.88 | **156.9x** |
| `round13_adversarial_parity/projects_remove_iam_all_with_condition_none_exit_2` | `gcloud projects remove-iam-policy-binding p1 --member=user:a@b.c --role=roles/viewer --all --condition=None` | local | EXACT | 339.96 | 1.80 | **188.7x** |
| `round13_adversarial_parity/spanner_databases_create_invalid_dialect_exit_2` | `gcloud spanner databases create db1 --instance=i1 --database-dialect=BOGUS` | local | EXACT | 357.05 | 2.09 | **170.6x** |
| `round13_adversarial_parity/spanner_instances_create_invalid_edition_exit_2` | `gcloud spanner instances create i1 --config=c --description=d --edition=BOGUS` | local | EXACT | 326.95 | 1.95 | **168.1x** |
| `round14_adversarial_parity/format_count_transform_exact` | `gcloud config configurations list --format=json(name.count())` | local | EXACT | 354.15 | 1.69 | **209.9x** |
| `round14_adversarial_parity/format_float_uppercase_G_exact` | `gcloud config configurations list --format=value(is_active.yesno(yes='123456', no='0').float(precision=3, spec=G))` | local | EXACT | 384.02 | 1.73 | **221.5x** |
| `round14_adversarial_parity/format_duration_positional_start_exact` | `gcloud config configurations list --format=value(is_active.yesno(yes='90061', no='0').duration(2))` | local | EXACT | 360.86 | 1.71 | **210.9x** |
| `round14_adversarial_parity/format_duration_keyword_parts_exact` | `gcloud config configurations list --format=value(is_active.yesno(yes='90061', no='0').duration(parts=2))` | local | EXACT | 374.87 | 1.85 | **202.7x** |
| `round14_adversarial_parity/format_size_non_numeric_exact` | `gcloud config configurations list --format=value(name.size())` | local | EXACT | 370.87 | 1.83 | **202.2x** |
| `round14_adversarial_parity/format_sub_ignorecase_exact` | `gcloud config configurations list --format=value(name.sub('DEFAULT', 'ok', ignorecase=true))` | local | EXACT | 350.46 | 1.94 | **181.0x** |
| `round14_adversarial_parity/format_unknown_transform_rejected_exit_1` | `gcloud config configurations list --format=table(name.not_a_real_transform())` | local | EXACT | 320.64 | 1.62 | **197.9x** |
| `round14_adversarial_parity/format_empty_comma_slot_rejected_exit_1` | `gcloud config configurations list --format=value(name,,is_active)` | local | EXACT | 319.98 | 1.51 | **211.3x** |
| `round14_adversarial_parity/format_flattened_no_pad_sep_exact` | `gcloud config configurations list --format=flattened[no-pad,separator=':'](name)` | local | EXACT | 382.27 | 1.89 | **202.7x** |
| `round14_adversarial_parity/format_config_title_exact` | `gcloud config configurations list --format=config[title='My Title'](name)` | local | EXACT | 367.35 | 1.69 | **217.0x** |
| `round14_adversarial_parity/filter_unknown_transform_rejected_exit_1` | `gcloud config configurations list --filter=name.not_a_real_transform()=default` | local | EXACT | 333.02 | 1.48 | **225.0x** |
| `round14_adversarial_parity/config_set_empty_choice_rejected_exit_1` | `gcloud config set proxy/type ` | local | EXACT | 368.73 | 1.74 | **212.3x** |
| `round14_adversarial_parity/config_set_invalid_project_rejected_exit_1` | `gcloud config set core/project BAD_PROJECT!` | local | EXACT | 437.25 | 1.93 | **226.4x** |
| `round14_adversarial_parity/config_set_endpoint_no_trailing_slash_exit_1` | `gcloud config set api_endpoint_overrides/compute https://example.com` | local | EXACT | 384.26 | 1.60 | **239.6x** |
| `round14_adversarial_parity/iam_roles_describe_bare_custom_no_parent_exit_1` | `gcloud iam roles describe mycustomrole` | local | EXACT | 365.62 | 3.27 | **111.6x** |
| `round14_adversarial_parity/projects_create_no_args_exit_1` | `gcloud projects create` | local | EXACT | 319.43 | 1.91 | **167.6x** |
| `round14_adversarial_parity/dns_record_sets_type_without_name_exit_2` | `gcloud dns record-sets list --zone=z1 --type=A --project=p1` | local | EXACT | 305.76 | 1.90 | **160.8x** |
| `round14_adversarial_parity/spanner_instances_create_edition_unspecified_exit_2` | `gcloud spanner instances create i1 --config=c --description=d --edition=edition-unspecified --project=p1` | local | EXACT | 344.61 | 1.96 | **176.3x** |
| `round14_adversarial_parity/pubsub_sub_create_bad_retention_exit_2` | `gcloud pubsub subscriptions create s1 --topic=t1 --message-retention-duration=bogus --project=p1` | local | EXACT | 322.05 | 1.99 | **162.1x** |
| `round14_adversarial_parity/storage_ls_bare_non_gs_url_exit_1` | `gcloud storage ls mybucket` | local | EXACT | 518.38 | 2.25 | **230.6x** |
| `round14_adversarial_parity/identity_groups_search_page_size_unlimited_exit_2` | `gcloud identity groups search --organization=123 --labels=a=b --page-size=unlimited` | local | EXACT | 338.63 | 2.08 | **163.1x** |
| `round14_adversarial_parity/pubsub_topics_set_iam_policy_missing_file_exit_2` | `gcloud pubsub topics set-iam-policy my-topic --project=p1` | local | EXACT | 322.60 | 2.64 | **122.2x** |
| `round15_adversarial_parity/repeated_limit_first_bad_exit_2` | `gcloud projects list --limit=bogus --limit=1` | local | EXACT | 316.75 | 2.09 | **151.6x** |
| `round15_adversarial_parity/misplaced_subcmd_flag_before_leaf_exit_2` | `gcloud projects --limit=1 list` | local | EXACT | 315.18 | 1.81 | **174.4x** |
| `round15_adversarial_parity/non_negatable_bool_flag_exit_2` | `gcloud storage ls --no-all-versions` | local | EXACT | 530.34 | 2.68 | **198.2x** |
| `round15_adversarial_parity/filter_spaced_op_exact` | `gcloud config configurations list --filter=name =default --format=value(name)` | local | EXACT | 351.38 | 1.75 | **200.6x** |
| `round15_adversarial_parity/format_diff_exact` | `gcloud config configurations list --format=diff(name)` | local | EXACT | 344.29 | 1.69 | **203.2x** |
| `round15_adversarial_parity/format_table_all_box_exact` | `gcloud config configurations list --format=table[all-box](name,is_active)` | local | EXACT | 359.55 | 1.75 | **205.0x** |
| `round15_adversarial_parity/format_trailoff_transform_exact` | `gcloud config configurations list --format=value(name.trailoff(4))` | local | EXACT | 370.99 | 1.79 | **207.5x** |
| `round15_adversarial_parity/format_encode_decode_base64_exact` | `gcloud config configurations list --format=value(name.encode(base64).decode(base64))` | local | EXACT | 381.60 | 1.73 | **221.0x** |
| `round15_adversarial_parity/format_regex_transform_exact` | `gcloud config configurations list --format=value(name.regex('^def'))` | local | EXACT | 417.80 | 1.74 | **239.7x** |
| `round15_adversarial_parity/format_size_exact_int_auto_scale` | `gcloud config configurations list --format=value(is_active.yesno(yes='1024', no='0').size())` | local | EXACT | 369.41 | 1.80 | **205.0x** |
| `round15_adversarial_parity/format_size_positional_units_in` | `gcloud config configurations list --format=value(is_active.yesno(yes='2', no='0').size('', 1, 'GiB', 'MiB'))` | local | EXACT | 357.90 | 1.90 | **188.1x** |
| `round15_adversarial_parity/format_multi_falsy_skipped` | `gcloud config configurations list --format=multi(name:format="value(.)",properties.core.project:format="value(.)")` | local | EXACT | 385.69 | 1.71 | **225.8x** |
| `round15_adversarial_parity/format_flattened_projected_null_exact` | `gcloud config configurations list --format=flattened(name,properties.core.nonexistent_key)` | local | EXACT | 340.21 | 1.75 | **195.0x** |
| `round15_adversarial_parity/config_set_build_timeout_bad_exit_1` | `gcloud config set builds/timeout not-a-duration` | local | EXACT | 379.79 | 1.74 | **217.9x** |
| `round15_adversarial_parity/config_set_byte_amount_bad_exit_1` | `gcloud config set storage/parallel_composite_upload_threshold 10ZZZ` | local | EXACT | 403.16 | 1.84 | **218.6x** |
| `round15_adversarial_parity/config_set_acm_org_non_digit_exit_1` | `gcloud config set access_context_manager/organization not-digits` | local | EXACT | 384.73 | 1.85 | **207.4x** |
| `round15_adversarial_parity/compute_instances_list_empty_zones_exit_2` | `gcloud compute instances list --project=p1 --zones=` | local | EXACT | 359.76 | 5.83 | **61.8x** |
| `round15_adversarial_parity/storage_cat_invalid_range_exit_2` | `gcloud storage cat gs://b/o --range=bogus` | local | EXACT | 507.45 | 2.22 | **228.3x** |
| `round15_adversarial_parity/projects_create_bad_labels_exit_2` | `gcloud projects create p1 --labels=noequals` | local | EXACT | 336.48 | 1.83 | **183.4x** |
| `round15_adversarial_parity/dataproc_clusters_list_missing_region_exit_1` | `gcloud dataproc clusters list --project=p1` | local | EXACT | 353.37 | 2.15 | **164.3x** |
| `round15_adversarial_parity/redis_instances_list_missing_region_exit_1` | `gcloud redis instances list --project=p1` | local | EXACT | 362.56 | 2.38 | **152.5x** |
| `round15_adversarial_parity/ai_models_list_missing_region_exit_1` | `gcloud ai models list --project=p1` | local | EXACT | 385.66 | 2.13 | **181.2x** |
| `round15_adversarial_parity/auth_print_access_token_lifetime_zero_exit_1` | `gcloud auth print-access-token --lifetime=0 --impersonate-service-account=a@b.iam.gserviceaccount.com` | local | EXACT | 362.51 | 1.82 | **199.4x** |
