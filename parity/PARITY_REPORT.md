# gcloud-rs Byte-for-Byte Parity & Benchmark Report

- **Upstream Google Cloud SDK**: `594.0.0` (`python/3.14.10`)
- **Parity Pass Rate**: **313/313** (100.0%)
- **Wire Byte-for-Byte Exact**: **186/186**
- **Speedup vs Python gcloud**: **median 107.4x** (mean 158.0x, max 1010.3x; median Python `580.82ms` vs Rust `6.50ms`)

| Suite / Case | Command | Wire Parity | Output Parity | Python (ms) | Rust (ms) | Speedup |
|---|---|---|---|---:|---:|---:|
| `config/set_project` | `gcloud config set project demo-proj` | local | EXACT | 552.39 | 3.74 | **147.9x** |
| `config/get_value_project` | `gcloud config get-value project` | local | EXACT | 452.94 | 2.05 | **221.4x** |
| `config/get_project` | `gcloud config get core/project` | local | EXACT | 443.85 | 2.24 | **198.2x** |
| `config/get_value_unset` | `gcloud config get-value compute/zone` | local | EXACT | 482.80 | 2.16 | **223.6x** |
| `config/unset_project` | `gcloud config unset project` | local | EXACT | 447.79 | 4.28 | **104.5x** |
| `config/list_properties` | `gcloud config list` | local | EXACT | 540.49 | 2.02 | **267.7x** |
| `config/list_properties_json` | `gcloud config list --format=json` | local | EXACT | 542.25 | 2.02 | **269.1x** |
| `config/configurations_list` | `gcloud config configurations list` | local | EXACT | 527.68 | 2.30 | **229.5x** |
| `config/configurations_create` | `gcloud config configurations create staging` | local | EXACT | 619.15 | 2.44 | **253.3x** |
| `config/configurations_create_no_activate` | `gcloud config configurations create staging --no-activate` | local | EXACT | 531.33 | 2.53 | **210.3x** |
| `auth/print_access_token_from_file` | `gcloud auth print-access-token` | local | EXACT | 559.60 | 2.46 | **227.8x** |
| `auth/auth_list_empty` | `gcloud auth list` | local | EXACT | 501.58 | 2.04 | **245.8x** |
| `projects/list_default_table` | `gcloud projects list` | EXACT (1 req) | EXACT | 590.26 | 6.62 | **89.1x** |
| `projects/list_json` | `gcloud projects list --format=json` | EXACT (1 req) | EXACT | 579.50 | 6.78 | **85.5x** |
| `projects/list_value_projection` | `gcloud projects list --format=value(projectId,projectNumber)` | EXACT (1 req) | EXACT | 593.82 | 6.96 | **85.3x** |
| `projects/list_filter` | `gcloud projects list --filter=projectId=demo-proj` | EXACT (1 req) | EXACT | 607.63 | 6.94 | **87.6x** |
| `projects/list_sort_and_limit` | `gcloud projects list --sort-by=~projectId --limit=2` | EXACT (1 req) | EXACT | 601.41 | 6.91 | **87.0x** |
| `projects/list_paginated` | `gcloud projects list --page-size=2` | EXACT (1 req) | EXACT | 595.48 | 6.91 | **86.2x** |
| `projects/describe_project` | `gcloud projects describe demo-proj` | EXACT (1 req) | EXACT | 603.62 | 8.58 | **70.3x** |
| `projects/describe_project_json` | `gcloud projects describe demo-proj --format=json` | EXACT (1 req) | EXACT | 595.78 | 7.20 | **82.7x** |
| `projects/get_iam_policy` | `gcloud projects get-iam-policy demo-proj` | EXACT (1 req) | EXACT | 647.58 | 8.75 | **74.0x** |
| `projects/organizations_list` | `gcloud organizations list` | EXACT (1 req) | EXACT | 649.69 | 5.70 | **113.9x** |
| `projects/organizations_describe` | `gcloud organizations describe 111222333444` | EXACT (1 req) | EXACT | 593.33 | 8.67 | **68.5x** |
| `projects/folders_list` | `gcloud resource-manager folders list --organization=111222333444` | EXACT (1 req) | EXACT | 604.35 | 6.91 | **87.5x** |
| `projects/folders_describe` | `gcloud resource-manager folders describe 444555666` | EXACT (1 req) | EXACT | 594.12 | 8.86 | **67.1x** |
| `compute/instances_list` | `gcloud compute instances list` | EXACT (1 req) | EXACT | 872.81 | 6.88 | **126.9x** |
| `compute/instances_list_zonal` | `gcloud compute instances list --zones=us-central1-a` | EXACT (1 req) | EXACT | 870.12 | 6.39 | **136.2x** |
| `compute/instances_describe` | `gcloud compute instances describe web-1 --zone=us-central1-a` | EXACT (1 req) | EXACT | 836.09 | 7.92 | **105.6x** |
| `compute/zones_list` | `gcloud compute zones list` | EXACT (1 req) | EXACT | 832.27 | 6.73 | **123.7x** |
| `compute/zones_describe` | `gcloud compute zones describe us-central1-a` | EXACT (1 req) | EXACT | 788.31 | 8.19 | **96.3x** |
| `compute/regions_list` | `gcloud compute regions list` | EXACT (1 req) | EXACT | 837.09 | 6.38 | **131.1x** |
| `compute/networks_list` | `gcloud compute networks list` | EXACT (1 req) | EXACT | 840.74 | 6.67 | **126.0x** |
| `compute/networks_describe` | `gcloud compute networks describe default` | EXACT (1 req) | EXACT | 861.12 | 8.73 | **98.7x** |
| `compute/firewall_rules_describe` | `gcloud compute firewall-rules describe default-allow-ssh` | EXACT (1 req) | EXACT | 809.16 | 8.81 | **91.8x** |
| `compute/project_info_describe` | `gcloud compute project-info describe` | EXACT (1 req) | EXACT | 839.64 | 8.94 | **93.9x** |
| `iam_services_billing/iam_sa_list` | `gcloud iam service-accounts list` | EXACT (1 req) | EXACT | 598.17 | 6.81 | **87.9x** |
| `iam_services_billing/iam_sa_describe` | `gcloud iam service-accounts describe runner@demo-proj.iam.gserviceaccount.com` | EXACT (1 req) | EXACT | 615.71 | 8.72 | **70.6x** |
| `iam_services_billing/iam_sa_keys_list` | `gcloud iam service-accounts keys list --iam-account=runner@demo-proj.iam.gserviceaccount.com` | EXACT (1 req) | EXACT | 614.03 | 7.14 | **86.0x** |
| `iam_services_billing/iam_roles_describe` | `gcloud iam roles describe roles/viewer` | EXACT (1 req) | EXACT | 607.88 | 8.94 | **68.0x** |
| `iam_services_billing/services_list` | `gcloud services list` | EXACT (1 req) | EXACT | 594.41 | 6.94 | **85.7x** |
| `iam_services_billing/billing_accounts_list` | `gcloud billing accounts list` | EXACT (1 req) | EXACT | 589.86 | 6.24 | **94.5x** |
| `iam_services_billing/billing_accounts_describe` | `gcloud billing accounts describe 012345-6789AB-CDEF01` | EXACT (1 req) | EXACT | 573.50 | 8.74 | **65.6x** |
| `iam_services_billing/billing_projects_describe` | `gcloud billing projects describe demo-proj` | EXACT (1 req) | EXACT | 571.92 | 8.74 | **65.5x** |
| `cloud_services/pubsub_topics_list` | `gcloud pubsub topics list` | EXACT (1 req) | EXACT | 588.46 | 8.67 | **67.9x** |
| `cloud_services/pubsub_topics_describe` | `gcloud pubsub topics describe events` | EXACT (1 req) | EXACT | 611.32 | 8.53 | **71.6x** |
| `cloud_services/pubsub_subscriptions_list` | `gcloud pubsub subscriptions list` | EXACT (1 req) | EXACT | 642.11 | 8.91 | **72.0x** |
| `cloud_services/secrets_list` | `gcloud secrets list` | EXACT (1 req) | EXACT | 605.08 | 5.61 | **107.9x** |
| `cloud_services/secrets_describe` | `gcloud secrets describe db-password` | EXACT (1 req) | EXACT | 599.75 | 8.71 | **68.9x** |
| `cloud_services/secrets_versions_list` | `gcloud secrets versions list db-password` | EXACT (1 req) | EXACT | 595.02 | 6.73 | **88.4x** |
| `cloud_services/secrets_versions_access` | `gcloud secrets versions access 1 --secret=db-password` | EXACT (1 req) | EXACT | 604.14 | 6.65 | **90.9x** |
| `cloud_services/dns_zones_list` | `gcloud dns managed-zones list` | EXACT (1 req) | EXACT | 651.85 | 7.01 | **93.0x** |
| `cloud_services/dns_zones_describe` | `gcloud dns managed-zones describe example-zone` | EXACT (1 req) | EXACT | 575.91 | 9.01 | **63.9x** |
| `cloud_services/kms_keyrings_list` | `gcloud kms keyrings list --location=global` | EXACT (1 req) | EXACT | 577.56 | 6.79 | **85.1x** |
| `cloud_services/kms_keys_list` | `gcloud kms keys list --location=global --keyring=prod-ring` | EXACT (1 req) | EXACT | 549.61 | 6.68 | **82.3x** |
| `cloud_services/sql_instances_list` | `gcloud sql instances list` | EXACT (1 req) | EXACT | 615.17 | 7.11 | **86.6x** |
| `cloud_services/sql_instances_describe` | `gcloud sql instances describe prod-pg` | EXACT (1 req) | EXACT | 608.51 | 8.81 | **69.1x** |
| `cloud_services/sql_databases_list` | `gcloud sql databases list --instance=prod-pg` | EXACT (1 req) | EXACT | 587.82 | 6.58 | **89.4x** |
| `cloud_services/artifacts_repos_list` | `gcloud artifacts repositories list --location=us-central1` | EXACT (1 req) | EXACT | 670.68 | 6.87 | **97.6x** |
| `cloud_services/builds_list` | `gcloud builds list` | EXACT (1 req) | EXACT | 716.09 | 6.67 | **107.4x** |
| `cloud_services/builds_describe` | `gcloud builds describe b-1001` | EXACT (1 req) | EXACT | 729.25 | 8.85 | **82.4x** |
| `cloud_services/container_clusters_list` | `gcloud container clusters list` | EXACT (1 req) | EXACT | 827.26 | 6.43 | **128.7x** |
| `cloud_services/container_clusters_describe` | `gcloud container clusters describe prod-cluster --region=us-central1` | EXACT (1 req) | EXACT | 790.12 | 7.36 | **107.4x** |
| `cloud_services/logging_logs_list` | `gcloud logging logs list` | EXACT (1 req) | EXACT | 556.75 | 6.64 | **83.8x** |
| `cloud_services/logging_sinks_list` | `gcloud logging sinks list` | EXACT (1 req) | EXACT | 609.71 | 6.38 | **95.6x** |
| `mutations_formats_errors/format_csv` | `gcloud projects list --format=csv(projectId,name)` | EXACT (1 req) | EXACT | 571.04 | 6.59 | **86.7x** |
| `mutations_formats_errors/format_yaml` | `gcloud projects list --format=yaml` | EXACT (1 req) | EXACT | 595.41 | 8.15 | **73.0x** |
| `mutations_formats_errors/format_none` | `gcloud projects list --format=none` | EXACT (1 req) | EXACT | 573.38 | 6.20 | **92.5x** |
| `mutations_formats_errors/compute_zones_uri` | `gcloud compute zones list --uri` | EXACT (1 req) | EXACT | 830.82 | 6.23 | **133.3x** |
| `mutations_formats_errors/compute_instances_filter_running` | `gcloud compute instances list --filter=status=RUNNING` | EXACT (1 req) | EXACT | 792.04 | 6.45 | **122.9x** |
| `mutations_formats_errors/compute_networks_json` | `gcloud compute networks list --format=json` | EXACT (1 req) | EXACT | 831.21 | 6.73 | **123.4x** |
| `mutations_formats_errors/pubsub_topics_create` | `gcloud pubsub topics create new-topic` | EXACT (1 req) | EXACT | 684.76 | 8.99 | **76.1x** |
| `mutations_formats_errors/pubsub_topics_delete` | `gcloud pubsub topics delete events` | EXACT (1 req) | EXACT | 605.16 | 7.04 | **86.0x** |
| `mutations_formats_errors/pubsub_topics_publish` | `gcloud pubsub topics publish events --message=hello-rust` | EXACT (1 req) | EXACT | 638.49 | 8.85 | **72.2x** |
| `mutations_formats_errors/iam_sa_create` | `gcloud iam service-accounts create ci-bot --display-name=CI Bot` | EXACT (1 req) | EXACT | 615.22 | 6.82 | **90.2x** |
| `mutations_formats_errors/iam_sa_delete` | `gcloud iam service-accounts delete runner@demo-proj.iam.gserviceaccount.com --quiet` | EXACT (1 req) | EXACT | 566.80 | 6.78 | **83.6x** |
| `mutations_formats_errors/projects_delete_quiet` | `gcloud projects delete beta-proj --quiet` | EXACT (1 req) | EXACT | 629.17 | 5.45 | **115.5x** |
| `mutations_formats_errors/projects_undelete` | `gcloud projects undelete demo-proj` | EXACT (1 req) | EXACT | 644.50 | 6.28 | **102.6x** |
| `mutations_formats_errors/error_404_project_not_found` | `gcloud projects describe does-not-exist-proj` | EXACT (1 req) | EXACT | 522.77 | 6.25 | **83.7x** |
| `declarative_yaml/workflows_list_declarative` | `gcloud workflows list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 561.81 | 7.18 | **78.3x** |
| `declarative_yaml/workflows_describe_declarative` | `gcloud workflows describe my-wf --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 589.96 | 7.43 | **79.4x** |
| `declarative_yaml/active_directory_domains_list_declarative` | `gcloud active-directory domains list --format=json` | EXACT (1 req) | EXACT | 565.31 | 8.05 | **70.3x** |
| `data_services/spanner_instances_list` | `gcloud spanner instances list --format=json` | EXACT (1 req) | EXACT | 609.31 | 6.91 | **88.1x** |
| `data_services/spanner_instances_describe` | `gcloud spanner instances describe prod-spanner` | EXACT (1 req) | EXACT | 611.96 | 8.10 | **75.6x** |
| `data_services/spanner_databases_list` | `gcloud spanner databases list --instance=prod-spanner --format=json` | EXACT (1 req) | EXACT | 588.42 | 7.00 | **84.1x** |
| `data_services/spanner_databases_describe` | `gcloud spanner databases describe orders --instance=prod-spanner` | EXACT (1 req) | EXACT | 619.54 | 8.99 | **68.9x** |
| `data_services/bigtable_instances_list` | `gcloud bigtable instances list --format=json` | EXACT (1 req) | EXACT | 562.49 | 6.87 | **81.9x** |
| `data_services/bigtable_instances_describe` | `gcloud bigtable instances describe bt-prod` | EXACT (1 req) | EXACT | 618.51 | 9.09 | **68.1x** |
| `data_services/bigtable_clusters_list` | `gcloud bigtable clusters list --format=json` | EXACT (1 req) | EXACT | 637.17 | 6.72 | **94.9x** |
| `data_services/firestore_databases_list` | `gcloud firestore databases list --format=json` | EXACT (1 req) | EXACT | 578.20 | 6.72 | **86.1x** |
| `data_services/firestore_databases_describe` | `gcloud firestore databases describe --database=(default)` | EXACT (1 req) | EXACT | 629.12 | 9.30 | **67.7x** |
| `data_services/alloydb_clusters_list` | `gcloud alloydb clusters list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 623.24 | 7.17 | **87.0x** |
| `data_services/alloydb_clusters_describe` | `gcloud alloydb clusters describe alloy-1 --region=us-central1` | EXACT (1 req) | EXACT | 587.44 | 8.48 | **69.2x** |
| `data_services/dataproc_clusters_list` | `gcloud dataproc clusters list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 659.75 | 6.70 | **98.4x** |
| `data_services/dataproc_clusters_describe` | `gcloud dataproc clusters describe spark-1 --region=us-central1` | EXACT (1 req) | EXACT | 615.75 | 8.96 | **68.7x** |
| `data_services/composer_environments_list` | `gcloud composer environments list --locations=us-central1 --format=json` | EXACT (1 req) | EXACT | 632.54 | 6.79 | **93.1x** |
| `data_services/scheduler_jobs_list` | `gcloud scheduler jobs list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 662.07 | 6.11 | **108.4x** |
| `data_services/scheduler_jobs_describe` | `gcloud scheduler jobs describe daily-backup --location=us-central1` | EXACT (1 req) | EXACT | 646.55 | 8.96 | **72.2x** |
| `platform_ai_security/tasks_queues_list` | `gcloud tasks queues list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 634.62 | 6.85 | **92.6x** |
| `platform_ai_security/tasks_queues_describe` | `gcloud tasks queues describe email-queue --location=us-central1` | EXACT (1 req) | EXACT | 607.28 | 8.78 | **69.2x** |
| `platform_ai_security/monitoring_policies_list` | `gcloud monitoring policies list --format=json` | EXACT (1 req) | EXACT | 606.73 | 7.18 | **84.5x** |
| `platform_ai_security/monitoring_channels_list_beta` | `gcloud beta monitoring channels list --format=json` | EXACT (1 req) | EXACT | 626.49 | 6.78 | **92.4x** |
| `platform_ai_security/deploy_pipelines_list` | `gcloud deploy delivery-pipelines list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 578.72 | 6.40 | **90.5x** |
| `platform_ai_security/eventarc_triggers_list` | `gcloud eventarc triggers list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 570.99 | 6.44 | **88.6x** |
| `platform_ai_security/redis_instances_list` | `gcloud redis instances list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 578.97 | 6.31 | **91.8x** |
| `platform_ai_security/redis_instances_describe` | `gcloud redis instances describe cache-1 --region=us-central1` | EXACT (1 req) | EXACT | 596.64 | 8.41 | **70.9x** |
| `platform_ai_security/memcache_instances_list` | `gcloud memcache instances list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 608.11 | 6.84 | **88.9x** |
| `platform_ai_security/filestore_instances_describe` | `gcloud filestore instances describe nfs-1 --zone=us-central1-a` | EXACT (1 req) | EXACT | 584.81 | 9.03 | **64.8x** |
| `platform_ai_security/app_describe` | `gcloud app describe` | EXACT (1 req) | EXACT | 605.79 | 8.19 | **74.0x** |
| `platform_ai_security/ai_custom_jobs_list` | `gcloud ai custom-jobs list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 696.89 | 6.82 | **102.2x** |
| `platform_ai_security/ai_models_list` | `gcloud ai models list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 704.27 | 6.25 | **112.6x** |
| `platform_ai_security/ai_endpoints_list` | `gcloud ai endpoints list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 682.43 | 6.14 | **111.1x** |
| `platform_ai_security/org_policies_list` | `gcloud org-policies list --project=demo-proj --format=json` | EXACT (1 req) | EXACT | 552.62 | 6.62 | **83.5x** |
| `platform_ai_security/privateca_pools_list` | `gcloud privateca pools list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 576.19 | 6.58 | **87.6x** |
| `platform_ai_security/api_gateway_apis_list` | `gcloud api-gateway apis list --format=json` | EXACT (1 req) | EXACT | 614.41 | 6.98 | **88.0x** |
| `storage_and_tracks/beta_projects_list` | `gcloud beta projects list` | EXACT (1 req) | EXACT | 574.43 | 6.72 | **85.4x** |
| `storage_and_tracks/alpha_projects_describe` | `gcloud alpha projects describe demo-proj` | EXACT (1 req) | EXACT | 553.34 | 8.59 | **64.4x** |
| `storage_and_tracks/beta_compute_zones_list` | `gcloud beta compute zones list` | EXACT (1 req) | EXACT | 856.20 | 6.72 | **127.4x** |
| `storage_and_tracks/container_clusters_get_credentials` | `gcloud container clusters get-credentials prod-cluster --region=us-central1` | EXACT (1 req) | EXACT | 795.51 | 7.75 | **102.6x** |
| `real_world_fidelity/iam_sa_list_proto3_json` | `gcloud iam service-accounts list --format=json` | EXACT (1 req) | EXACT | 576.78 | 6.54 | **88.1x** |
| `real_world_fidelity/iam_sa_list_proto3_table` | `gcloud iam service-accounts list` | EXACT (1 req) | EXACT | 576.43 | 6.81 | **84.7x** |
| `real_world_fidelity/logging_logs_list_json` | `gcloud logging logs list --format=json` | EXACT (1 req) | EXACT | 563.52 | 6.60 | **85.4x** |
| `real_world_fidelity/org_policies_list_missing_scope` | `gcloud org-policies list --format=json` | local | EXACT | 421.19 | 1.88 | **224.3x** |
| `real_world_fidelity/projects_describe_retry_429` | `gcloud projects describe flaky-429-proj --format=json` | EXACT (2 req) | EXACT | 1585.71 | 1007.96 | **1.6x** |
| `real_world_fidelity/projects_describe_retry_503` | `gcloud projects describe flaky-503-proj --format=json` | EXACT (2 req) | EXACT | 3072.43 | 1005.58 | **3.1x** |
| `real_world_fidelity/billing_project_describe_disabled` | `gcloud billing projects describe billing-disabled-proj --format=json` | EXACT (1 req) | EXACT | 544.52 | 7.05 | **77.3x** |
| `real_world_fidelity/kms_keyrings_billing_disabled_400` | `gcloud kms keyrings list --project=billing-disabled-proj --location=global --format=json` | EXACT (1 req) | EXACT | 578.54 | 7.43 | **77.9x** |
| `real_world_fidelity/alloydb_clusters_billing_disabled_403` | `gcloud alloydb clusters list --project=billing-disabled-proj --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 567.46 | 6.58 | **86.2x** |
| `pagination_auth_formats/services_list_paginated_2req_keepalive` | `gcloud services list --page-size=1 --format=json` | EXACT (2 req) | EXACT | 605.41 | 7.08 | **85.6x** |
| `pagination_auth_formats/services_list_paginated_early_limit` | `gcloud services list --page-size=1 --limit=1 --format=json` | EXACT (1 req) | EXACT | 573.69 | 6.65 | **86.3x** |
| `pagination_auth_formats/projects_list_paginated_all` | `gcloud projects list --page-size=2 --format=json` | EXACT (1 req) | EXACT | 596.79 | 6.64 | **89.8x** |
| `pagination_auth_formats/projects_list_paginated_early_limit` | `gcloud projects list --page-size=2 --limit=2 --format=json` | EXACT (1 req) | EXACT | 585.86 | 6.67 | **87.8x** |
| `pagination_auth_formats/pubsub_list_with_quota_project_header` | `gcloud pubsub topics list --format=json` | EXACT (1 req) | EXACT | 624.83 | 6.74 | **92.7x** |
| `pagination_auth_formats/format_value_multi_col` | `gcloud projects list --format=value(projectId,name)` | EXACT (1 req) | EXACT | 621.51 | 6.59 | **94.3x** |
| `pagination_auth_formats/format_csv_multi_col` | `gcloud projects list --format=csv(projectId,name)` | EXACT (1 req) | EXACT | 585.55 | 6.98 | **83.8x** |
| `pagination_auth_formats/format_list_bullet` | `gcloud projects list --format=list(projectId)` | EXACT (1 req) | EXACT | 642.22 | 6.91 | **93.0x** |
| `pagination_auth_formats/format_text_key_val` | `gcloud projects describe demo-proj --format=text(projectId,name)` | EXACT (1 req) | EXACT | 619.45 | 6.73 | **92.1x** |
| `pagination_auth_formats/format_flattened` | `gcloud projects describe demo-proj --format=flattened(projectId,name)` | EXACT (1 req) | EXACT | 593.81 | 6.60 | **90.0x** |
| `pagination_auth_formats/format_get_single` | `gcloud projects describe demo-proj --format=get(projectId)` | EXACT (1 req) | EXACT | 581.46 | 7.03 | **82.7x** |
| `pagination_auth_formats/sort_by_reverse_project_id` | `gcloud projects list --sort-by=~projectId --format=value(projectId)` | EXACT (1 req) | EXACT | 572.31 | 7.20 | **79.5x** |
| `pagination_auth_formats/filter_compound_or` | `gcloud projects list --filter=projectId=alpha-proj OR projectId=beta-proj --format=value(projectId)` | EXACT (1 req) | EXACT | 590.18 | 7.21 | **81.8x** |
| `pagination_auth_formats/compute_instances_flatten_nics` | `gcloud compute instances list --flatten=networkInterfaces[] --format=value(name,networkInterfaces.networkIP)` | EXACT (1 req) | EXACT | 879.88 | 7.14 | **123.2x** |
| `discrepancy_report_fixes/unrecognized_flag_rejected_exit_2` | `gcloud projects list --not-a-real-flag` | local | EXACT | 462.36 | 2.43 | **190.6x** |
| `discrepancy_report_fixes/compute_routers_list_aggregated` | `gcloud compute routers list --format=json` | EXACT (1 req) | EXACT | 826.25 | 6.94 | **119.1x** |
| `discrepancy_report_fixes/artifacts_repos_list_all_locations` | `gcloud artifacts repositories list --format=json` | EXACT (2 req) | EXACT | 772.01 | 11.13 | **69.3x** |
| `discrepancy_report_fixes/storage_ls_empty_project_exits_1` | `gcloud storage ls --project=empty-storage-proj` | EXACT (1 req) | EXACT | 778.57 | 6.46 | **120.5x** |
| `discrepancy_report_fixes/monitoring_channels_ga_rejected_exit_2` | `gcloud monitoring channels list --format=json` | local | EXACT | 430.23 | 2.04 | **210.9x** |
| `discrepancy_report_fixes/config_get_value_unknown_prop_exit_1` | `gcloud config get-value core/nonexistent_prop` | local | EXACT | 482.05 | 2.12 | **227.7x** |
| `discrepancy_report_fixes/projects_get_iam_policy_urlsafe_etag` | `gcloud projects get-iam-policy demo-proj --format=json` | EXACT (1 req) | EXACT | 645.60 | 6.70 | **96.3x** |
| `discrepancy_report_fixes/artifacts_locations_list_projected_json` | `gcloud artifacts locations list --format=json` | EXACT (1 req) | EXACT | 680.47 | 6.91 | **98.5x** |
| `discrepancy_report_fixes/compute_project_info_quota_floats` | `gcloud compute project-info describe --format=json` | EXACT (1 req) | EXACT | 869.63 | 6.36 | **136.6x** |
| `discrepancy_report_fixes/format_table_unicode_box` | `gcloud compute zones list --format=table[box](name,status)` | EXACT (1 req) | EXACT | 878.33 | 7.01 | **125.3x** |
| `discrepancy_report_fixes/format_flattened_bare_sorted_aligned` | `gcloud projects describe demo-proj --format=flattened` | EXACT (1 req) | EXACT | 586.28 | 6.83 | **85.8x** |
| `version_help_errors/version_flag_exact` | `gcloud --version` | local | EXACT | 530.73 | 1.91 | **277.4x** |
| `version_help_errors/version_cmd_exact` | `gcloud version` | local | EXACT | 521.77 | 1.91 | **273.5x** |
| `version_help_errors/version_json_exact` | `gcloud version --format=json` | local | EXACT | 534.77 | 1.70 | **314.4x** |
| `version_help_errors/projects_list_help_exact` | `gcloud projects list --help` | local | EXACT | 541.98 | 2.65 | **204.2x** |
| `version_help_errors/projects_describe_help_exact` | `gcloud projects describe --help` | local | EXACT | 517.13 | 2.66 | **194.1x** |
| `version_help_errors/projects_group_help_exact` | `gcloud projects --help` | local | EXACT | 641.22 | 2.73 | **235.1x** |
| `version_help_errors/help_subcommand_projects_list_exact` | `gcloud help projects list` | local | EXACT | 553.12 | 2.65 | **208.6x** |
| `version_help_errors/storage_buckets_list_help_exact` | `gcloud storage buckets list --help` | local | EXACT | 772.32 | 5.06 | **152.6x** |
| `version_help_errors/bare_gcloud_exit_2` | `gcloud ` | local | EXACT | 944.93 | 1.91 | **493.7x** |
| `version_help_errors/invalid_top_level_command_exit_2` | `gcloud not-a-real-command` | local | EXACT | 968.15 | 2.42 | **400.9x** |
| `version_help_errors/projects_describe_missing_arg_exit_2_exact` | `gcloud projects describe` | local | EXACT | 466.46 | 2.05 | **227.1x** |
| `version_help_errors/projects_missing_subcmd_exit_2_exact` | `gcloud projects` | local | EXACT | 592.79 | 2.85 | **208.3x** |
| `version_help_errors/config_missing_subcmd_exit_2_exact` | `gcloud config` | local | EXACT | 568.31 | 2.70 | **210.7x** |
| `version_help_errors/projects_invalid_subcmd_exit_2_exact` | `gcloud projects not-a-real-subcmd` | local | EXACT | 654.18 | 2.38 | **275.0x** |
| `version_help_errors/empty_list_stderr_storage_buckets` | `gcloud storage buckets list --project=empty-storage-proj` | EXACT (1 req) | EXACT | 785.07 | 6.70 | **117.2x** |
| `version_help_errors/empty_list_stderr_config_configurations_filtered` | `gcloud config configurations list --filter=name=nonexistent-xyz` | local | EXACT | 539.50 | 2.34 | **231.0x** |
| `deep_parity_extensions/compute_regions_list_quota_table` | `gcloud compute regions list` | EXACT (1 req) | EXACT | 877.32 | 6.84 | **128.2x** |
| `deep_parity_extensions/iam_roles_describe_long_yaml_wrap` | `gcloud iam roles describe roles/editor` | EXACT (1 req) | EXACT | 588.23 | 8.58 | **68.5x** |
| `deep_parity_extensions/config_list_all_core_section` | `gcloud config list --all core/` | local | EXACT | 549.01 | 2.41 | **227.4x** |
| `deep_parity_extensions/config_list_all_core_json` | `gcloud config list --all core/ --format=json` | local | EXACT | 534.71 | 2.39 | **223.4x** |
| `deep_parity_extensions/config_list_all_compute_section` | `gcloud config list --all compute/` | local | EXACT | 552.26 | 2.03 | **272.2x** |
| `deep_parity_extensions/config_list_all_missing_slash_exit_1` | `gcloud config list --all core` | local | EXACT | 485.45 | 2.17 | **223.7x** |
| `deep_parity_extensions/config_set_unknown_prop_exit_1` | `gcloud config set core/nonexistent_prop foo` | local | EXACT | 523.42 | 2.05 | **255.5x** |
| `deep_parity_extensions/config_unset_unknown_prop_exit_1` | `gcloud config unset core/nonexistent_prop` | local | EXACT | 449.53 | 2.24 | **200.8x** |
| `deep_parity_extensions/config_set_missing_args_exit_2` | `gcloud config set` | local | EXACT | 521.70 | 1.90 | **274.1x** |
| `deep_parity_extensions/config_unset_missing_args_exit_2` | `gcloud config unset` | local | EXACT | 434.18 | 1.88 | **231.3x** |
| `deep_parity_extensions/config_get_missing_args_exit_2` | `gcloud config get` | local | EXACT | 422.76 | 1.89 | **224.0x** |
| `deep_parity_extensions/config_configurations_describe_missing_exit_1` | `gcloud config configurations describe nonexistent_cfg` | local | EXACT | 468.61 | 2.06 | **227.3x** |
| `deep_parity_extensions/topic_formats_exact` | `gcloud topic formats` | local | EXACT | 651.39 | 2.81 | **231.7x** |
| `deep_parity_extensions/topic_filters_exact` | `gcloud topic filters` | local | EXACT | 756.74 | 2.69 | **281.2x** |
| `deep_parity_extensions/short_help_projects_list` | `gcloud projects list -h` | local | EXACT | 447.78 | 2.42 | **184.7x** |
| `deep_parity_extensions/short_help_projects_group` | `gcloud projects -h` | local | EXACT | 554.57 | 2.30 | **241.1x** |
| `deep_parity_extensions/short_help_projects_describe` | `gcloud projects describe -h` | local | EXACT | 435.48 | 2.50 | **174.2x** |
| `deep_parity_extensions/short_help_config_set` | `gcloud config set -h` | local | EXACT | 1510.60 | 21.12 | **71.5x** |
| `deep_parity_extensions/projects_list_regex_filter` | `gcloud projects list --filter=projectId~^demo- --format=value(projectId)` | EXACT (1 req) | EXACT | 3788.09 | 37.90 | **100.0x** |
| `deep_parity_extensions/projects_list_no_user_output_enabled` | `gcloud projects list --no-user-output-enabled` | EXACT (1 req) | EXACT | 4024.38 | 34.91 | **115.3x** |
| `deep_parity_extensions/config_list_no_user_output_enabled` | `gcloud config list --no-user-output-enabled` | local | EXACT | 3350.93 | 11.54 | **290.4x** |
| `deep_parity_extensions/projects_list_text_projected_exact` | `gcloud projects list --format=text(projectId,name)` | EXACT (1 req) | EXACT | 4268.23 | 36.49 | **117.0x** |
| `deep_parity_extensions/projects_list_flattened_projected_exact` | `gcloud projects list --format=flattened(projectId,name)` | EXACT (1 req) | EXACT | 4187.41 | 33.45 | **125.2x** |
| `deep_parity_extensions/info_basic_version_value` | `gcloud info --format=value(basic.version)` | local | EXACT | 1946.91 | 1.93 | **1010.3x** |
| `deep_parity_extensions/info_config_active_name_value` | `gcloud info --format=value(config.active_config_name)` | local | EXACT | 469.17 | 2.26 | **207.4x** |
| `deep_parity_extensions/info_config_universe_domain_value` | `gcloud info --format=value(config.universe_domain)` | local | EXACT | 497.64 | 2.04 | **244.3x** |
| `adversarial_and_emulator_parity/unknown_short_flag_exit_2` | `gcloud projects list -z` | local | EXACT | 414.41 | 1.77 | **234.7x** |
| `adversarial_and_emulator_parity/invalid_verbosity_exit_2` | `gcloud projects list --verbosity=bogus` | local | EXACT | 428.94 | 1.72 | **248.8x** |
| `adversarial_and_emulator_parity/limit_on_non_list_exit_2` | `gcloud projects describe demo-proj --limit=1` | local | EXACT | 402.25 | 1.82 | **221.3x** |
| `adversarial_and_emulator_parity/invalid_filter_unbalanced_paren_exit_1` | `gcloud projects list --filter=(projectId=demo-proj` | local | EXACT | 423.36 | 1.79 | **235.9x** |
| `adversarial_and_emulator_parity/invalid_format_unknown_exit_1` | `gcloud projects list --format=bogusformat()` | local | EXACT | 472.34 | 2.17 | **217.5x** |
| `adversarial_and_emulator_parity/filter_spaced_operator_exact` | `gcloud services list --filter=config.name = compute.googleapis.com --format=value(config.name)` | EXACT (1 req) | EXACT | 523.62 | 6.47 | **80.9x** |
| `adversarial_and_emulator_parity/filter_wildcard_colon_exact` | `gcloud services list --filter=config.name:comp* --format=value(config.name)` | EXACT (1 req) | EXACT | 520.57 | 6.55 | **79.5x** |
| `adversarial_and_emulator_parity/filter_regex_escape_digits_exact` | `gcloud projects list --filter=projectNumber ~ "^123\d+" --format=value(projectId)` | EXACT (1 req) | EXACT | 574.63 | 6.67 | **86.1x** |
| `adversarial_and_emulator_parity/filter_in_list_syntax_exact` | `gcloud services list --filter=config.name=(compute.googleapis.com, iam.googleapis.com) --format=value(config.name)` | EXACT (1 req) | EXACT | 582.95 | 5.99 | **97.4x** |
| `adversarial_and_emulator_parity/filter_negative_literal_after_op_exact` | `gcloud services list --filter=config.name = compute.googleapis.com AND config.name != -compute --format=value(config.name)` | EXACT (1 req) | EXACT | 513.47 | 6.33 | **81.1x** |
| `adversarial_and_emulator_parity/format_json_projection_exact` | `gcloud projects list --limit=2 --format=json(projectId,name)` | EXACT (1 req) | EXACT | 570.01 | 6.45 | **88.3x** |
| `adversarial_and_emulator_parity/format_yaml_projection_exact` | `gcloud projects list --limit=1 --format=yaml(projectId)` | EXACT (1 req) | EXACT | 541.04 | 7.96 | **67.9x** |
| `adversarial_and_emulator_parity/format_boxed_table_with_title_exact` | `gcloud projects list --limit=2 --format=table[box,title='Projects'](projectId,name)` | EXACT (1 req) | EXACT | 530.30 | 6.53 | **81.3x** |
| `adversarial_and_emulator_parity/format_quoted_bracket_in_title_exact` | `gcloud projects list --limit=1 --format=table[title='a]b'](projectId)` | EXACT (1 req) | EXACT | 567.79 | 6.59 | **86.2x** |
| `adversarial_and_emulator_parity/config_list_single_property_exact` | `gcloud config list core/project` | local | EXACT | 517.60 | 1.90 | **272.4x** |
| `adversarial_and_emulator_parity/config_list_unset_single_property_exact` | `gcloud config list core/project` | local | EXACT | 503.33 | 2.23 | **226.0x** |
| `adversarial_and_emulator_parity/config_list_unqualified_property_exact` | `gcloud config list project` | local | EXACT | 521.28 | 2.16 | **241.4x** |
| `adversarial_and_emulator_parity/config_list_no_all_exact` | `gcloud config list --no-all` | local | EXACT | 537.14 | 2.00 | **269.1x** |
| `adversarial_and_emulator_parity/config_list_no_quiet_exit_2` | `gcloud config list --no-quiet` | local | EXACT | 447.39 | 1.71 | **261.8x** |
| `adversarial_and_emulator_parity/config_set_invalid_bool_exit_1` | `gcloud config set core/disable_usage_reporting notabool` | local | EXACT | 546.06 | 1.97 | **277.9x** |
| `adversarial_and_emulator_parity/config_configurations_delete_missing_arg_exit_2` | `gcloud config configurations delete` | local | EXACT | 446.40 | 2.41 | **184.9x** |
| `adversarial_and_emulator_parity/spanner_instances_list_default_table_exact` | `gcloud spanner instances list` | EXACT (1 req) | EXACT | 586.48 | 6.60 | **88.9x** |
| `adversarial_and_emulator_parity/spanner_databases_list_default_table_exact` | `gcloud spanner databases list --instance=prod-spanner` | EXACT (1 req) | EXACT | 587.32 | 6.66 | **88.2x** |
| `adversarial_and_emulator_parity/beta_compute_zones_list_api_version_exact` | `gcloud beta compute zones list --limit=2 --format=json` | EXACT (1 req) | EXACT | 823.37 | 6.95 | **118.5x** |
| `adversarial_and_emulator_parity/iam_roles_list_project_flag_exact` | `gcloud iam roles list --project=demo-proj --format=json` | EXACT (1 req) | EXACT | 579.59 | 6.45 | **89.9x** |
| `adversarial_and_emulator_parity/storage_buckets_list_display_schema_json` | `gcloud storage buckets list --format=json` | EXACT (1 req) | EXACT | 794.62 | 6.71 | **118.5x** |
| `adversarial_and_emulator_parity/storage_buckets_describe_display_schema_json` | `gcloud storage buckets describe gs://demo-bucket-1 --format=json` | EXACT (1 req) | EXACT | 804.43 | 6.98 | **115.3x** |
| `round3_adversarial_parity/format_config_ini_exact` | `gcloud projects list --limit=1 --format=config(projectId,name)` | EXACT (1 req) | EXACT | 580.78 | 6.80 | **85.3x** |
| `round3_adversarial_parity/format_value_terminator_exact` | `gcloud projects list --limit=2 --format=value[terminator=','](projectId)` | EXACT (1 req) | EXACT | 572.12 | 6.49 | **88.1x** |
| `round3_adversarial_parity/format_table_no_pad_exact` | `gcloud projects list --limit=2 --format=table[no-pad](projectId,name)` | EXACT (1 req) | EXACT | 574.72 | 6.71 | **85.6x** |
| `round3_adversarial_parity/format_table_space_before_proj_exact` | `gcloud projects list --limit=2 --format=table[no-heading] (projectId,name)` | EXACT (1 req) | EXACT | 548.26 | 6.62 | **82.8x** |
| `round3_adversarial_parity/format_json_with_transform_exact` | `gcloud projects list --limit=1 --format=json(projectId.upper())` | EXACT (1 req) | EXACT | 555.35 | 6.70 | **82.9x** |
| `round3_adversarial_parity/format_yesno_positional_exact` | `gcloud services list --limit=2 --format=value(config.name.yesno('Y','N'))` | EXACT (1 req) | EXACT | 532.86 | 6.11 | **87.2x** |
| `round3_adversarial_parity/format_slice_string_chars_exact` | `gcloud projects list --limit=1 --format=value(projectId.slice(0:4))` | EXACT (1 req) | EXACT | 573.50 | 6.48 | **88.4x** |
| `round3_adversarial_parity/format_slice_negative_index_exact` | `gcloud projects list --limit=1 --format=value(projectId.slice(-4:))` | EXACT (1 req) | EXACT | 564.09 | 6.17 | **91.4x** |
| `round3_adversarial_parity/format_bare_table_empty_proj_exit_1` | `gcloud projects list --limit=1 --format=table` | local | EXACT | 506.41 | 1.89 | **267.8x** |
| `round3_adversarial_parity/format_bare_csv_empty_proj_exit_1` | `gcloud projects list --limit=1 --format=csv` | local | EXACT | 504.72 | 1.92 | **263.3x** |
| `round3_adversarial_parity/format_bare_value_empty_proj_exit_1` | `gcloud projects list --limit=1 --format=value` | local | EXACT | 478.93 | 1.86 | **257.6x** |
| `round3_adversarial_parity/filter_mixed_and_or_unparenthesized_exit_1` | `gcloud services list --filter=config.name=a AND config.name=b OR config.name=c` | local | EXACT | 498.92 | 1.81 | **275.8x** |
| `round3_adversarial_parity/filter_double_equals_exit_1` | `gcloud services list --filter=config.name==compute.googleapis.com` | local | EXACT | 472.60 | 1.94 | **243.5x** |
| `round3_adversarial_parity/filter_not_equal_in_list_exit_1` | `gcloud services list --filter=config.name!=(compute.googleapis.com,iam.googleapis.com)` | local | EXACT | 493.64 | 1.96 | **252.2x** |
| `round3_adversarial_parity/filter_invalid_regex_exit_1` | `gcloud services list --filter=config.name~[invalid` | local | EXACT | 479.92 | 2.02 | **237.1x** |
| `round3_adversarial_parity/filter_equals_no_wildcard_glob_exact` | `gcloud services list --filter=config.name=comp* --format=value(config.name)` | EXACT (1 req) | EXACT | 565.78 | 6.51 | **86.9x** |
| `round3_adversarial_parity/unknown_command_help_flag_exit_2` | `gcloud definitely-not-a-command --help` | local | EXACT | 983.37 | 2.14 | **458.7x** |
| `round3_adversarial_parity/unknown_command_short_help_exit_2` | `gcloud definitely-not-a-command -h` | local | EXACT | 964.04 | 2.15 | **448.6x** |
| `round3_adversarial_parity/unknown_topic_exit_2` | `gcloud topic definitely-not-a-topic` | local | EXACT | 562.55 | 2.45 | **229.4x** |
| `round3_adversarial_parity/bare_beta_track_exit_2` | `gcloud beta` | local | EXACT | 923.29 | 2.44 | **379.0x** |
| `round3_adversarial_parity/missing_flag_value_before_next_flag_exit_2` | `gcloud projects list --project --format=json` | local | EXACT | 469.07 | 1.49 | **314.0x** |
| `round3_adversarial_parity/config_set_none_configuration_exit_1` | `gcloud config set core/project demo-proj --configuration=NONE` | local | EXACT | 541.48 | 2.11 | **257.0x** |
| `round3_adversarial_parity/config_list_page_size_rejected_exit_2` | `gcloud config list --page-size=5` | local | EXACT | 438.46 | 2.06 | **213.4x** |
| `round3_adversarial_parity/auth_list_uri_rejected_exit_2` | `gcloud auth list --uri` | local | EXACT | 439.90 | 2.04 | **215.5x** |
| `round3_adversarial_parity/auth_list_filter_account_exact` | `gcloud auth list --filter-account=nonexistent@example.com --format=json` | local | EXACT | 498.09 | 1.88 | **264.4x** |
| `round3_adversarial_parity/topic_configurations_bullets_exact` | `gcloud topic configurations` | local | EXACT | 1242.74 | 2.29 | **542.4x** |
| `round3_adversarial_parity/help_config_set_bullets_exact` | `gcloud help config set` | local | EXACT | 1287.94 | 3.44 | **374.5x** |
| `round3_adversarial_parity/projects_list_client_side_number_filter_exact` | `gcloud projects list --filter=projectNumber>200000000000 --format=value(projectId)` | EXACT (1 req) | EXACT | 609.25 | 6.83 | **89.2x** |
| `round3_adversarial_parity/edge_cache_removed_location_flag_rejected_exit_2` | `gcloud edge-cache keysets list --location=us-central1 --format=json` | local | EXACT | 580.33 | 2.84 | **204.6x** |
| `round3_adversarial_parity/edge_cache_keysets_list_global_wire_exact` | `gcloud edge-cache keysets list --format=json` | EXACT (1 req) | EXACT | 627.22 | 7.60 | **82.5x** |
| `round3_adversarial_parity/pubsub_lite_operations_list_regional_and_project_num_wire_exact` | `gcloud pubsub lite-operations list --location=us-central1 --format=json` | EXACT (2 req) | EXACT | 629.30 | 11.17 | **56.3x** |
| `round3_adversarial_parity/beyondcorp_operations_list_missing_location_exit_2` | `gcloud beyondcorp operations list --format=json` | local | EXACT | 461.54 | 2.87 | **161.1x** |
| `round3_adversarial_parity/pam_entitlements_list_missing_location_exit_2` | `gcloud pam entitlements list --format=json` | local | EXACT | 517.56 | 2.82 | **183.3x** |
| `round3_adversarial_parity/iam_sa_keys_list_managed_by_user_exact` | `gcloud iam service-accounts keys list --iam-account=runner@demo-proj.iam.gserviceaccount.com --managed-by=user --format=json` | EXACT (1 req) | EXACT | 578.55 | 6.85 | **84.4x** |
| `round3_adversarial_parity/iam_sa_keys_delete_exact` | `gcloud iam service-accounts keys delete abcdef1234567890 --iam-account=runner@demo-proj.iam.gserviceaccount.com --quiet` | EXACT (1 req) | EXACT | 557.52 | 6.82 | **81.8x** |
| `round3_adversarial_parity/projects_add_iam_policy_binding_with_condition_exact` | `gcloud projects add-iam-policy-binding demo-proj --member=serviceAccount:runner@demo-proj.iam.gserviceaccount.com --role=roles/logging.viewer --condition=expression=request.time < timestamp("2027-01-01T00:00:00Z"),title=parity-temp-cond --format=json` | EXACT (2 req) | EXACT | 712.12 | 11.68 | **61.0x** |
| `round3_adversarial_parity/projects_add_iam_policy_binding_basic_role_condition_rejected_exact` | `gcloud projects add-iam-policy-binding demo-proj --member=serviceAccount:runner@demo-proj.iam.gserviceaccount.com --role=roles/viewer --condition=expression=request.time < timestamp("2027-01-01T00:00:00Z"),title=parity-temp-cond` | local | EXACT | 518.94 | 2.13 | **243.6x** |
| `round3_adversarial_parity/projects_remove_iam_policy_binding_exact` | `gcloud projects remove-iam-policy-binding demo-proj --member=user:admin@example.com --role=roles/owner --format=json` | EXACT (2 req) | EXACT | 726.41 | 10.74 | **67.6x** |
| `round3_adversarial_parity/format_unquoted_value_terminator_comma_exit_1` | `gcloud config list --format=value[terminator=,](core.project)` | local | EXACT | 524.19 | 1.89 | **278.1x** |
| `round3_adversarial_parity/dataflow_jobs_list_no_region_warning_exact` | `gcloud dataflow jobs list --format=json` | EXACT (1 req) | EXACT | 605.41 | 6.87 | **88.1x** |
| `round4_adversarial_parity/format_list_two_columns_multiline` | `gcloud config list --format=list(core.project,compute.region)` | local | EXACT | 577.33 | 2.18 | **265.3x** |
| `round4_adversarial_parity/format_text_config_leaf_keys` | `gcloud config list --format=text(core.project,compute.region)` | local | EXACT | 544.62 | 1.92 | **283.5x** |
| `round4_adversarial_parity/format_flattened_config_leaf_keys` | `gcloud config list --format=flattened(core.project,compute.region)` | local | EXACT | 517.10 | 1.91 | **271.3x** |
| `round4_adversarial_parity/format_text_custom_label` | `gcloud config list --format=text(core.project:label=my_proj,compute.region)` | local | EXACT | 523.28 | 1.94 | **269.9x** |
| `round4_adversarial_parity/format_object_python_repr` | `gcloud config list core/project --format=object` | local | EXACT | 474.14 | 2.08 | **228.4x** |
| `round4_adversarial_parity/projection_firstof_chained_upper` | `gcloud config list --format=value(firstof(core.missing, compute.zone).upper())` | local | EXACT | 519.76 | 1.95 | **266.3x** |
| `round4_adversarial_parity/config_list_bare_section_without_slash_exit_1` | `gcloud config list compute` | local | EXACT | 472.33 | 2.17 | **218.1x** |
| `round4_adversarial_parity/info_basic_operating_system_json` | `gcloud info --format=json(basic.operating_system)` | local | EXACT | 541.04 | 2.29 | **236.0x** |
| `round4_adversarial_parity/config_list_empty_format_uses_default` | `gcloud config list --format=` | local | EXACT | 547.50 | 2.60 | **210.3x** |
| `round4_adversarial_parity/filter_grouped_leading_dash_not` | `gcloud projects list --filter=(-name~^Beta) --format=value(projectId)` | EXACT (1 req) | EXACT | 608.82 | 7.20 | **84.5x** |
| `round4_adversarial_parity/format_disable_with_projection` | `gcloud config list --format=disable(core.project)` | local | EXACT | 512.62 | 2.00 | **255.7x** |
| `round4_adversarial_parity/config_list_with_quiet_flag` | `gcloud config list --quiet` | local | EXACT | 540.61 | 2.01 | **269.1x** |
| `round4_adversarial_parity/version_with_extra_flag_matches_python` | `gcloud --version --not-a-real-flag` | local | EXACT | 499.53 | 1.99 | **251.7x** |
| `round4_adversarial_parity/bare_topic_exit_2` | `gcloud topic` | local | EXACT | 515.16 | 4.61 | **111.8x** |
| `round4_adversarial_parity/projects_describe_positional_help` | `gcloud projects describe demo-proj --help` | local | EXACT | 526.91 | 2.44 | **216.0x** |
| `round4_adversarial_parity/projects_list_repeated_sort_by_last_wins` | `gcloud projects list --sort-by=projectId --sort-by=~projectId --format=value(projectId)` | EXACT (1 req) | EXACT | 580.82 | 6.61 | **87.9x** |
| `round4_adversarial_parity/filter_quoted_double_equals_valid` | `gcloud projects list --filter=name="a==b" --format=value(projectId)` | EXACT (1 req) | EXACT | 575.09 | 6.50 | **88.5x** |
| `round4_adversarial_parity/filter_empty_parens_noop` | `gcloud projects list --filter=()` | EXACT (1 req) | EXACT | 582.05 | 6.80 | **85.6x** |
| `round4_adversarial_parity/filter_dangling_or_exit_1` | `gcloud projects list --filter=projectId=demo-proj OR` | local | EXACT | 469.25 | 2.05 | **229.0x** |
| `round5_adversarial_parity/config_set_core_http_timeout` | `gcloud config set core/http_timeout 120` | local | EXACT | 514.97 | 2.81 | **183.5x** |
| `round5_adversarial_parity/config_list_unknown_section_exit_1` | `gcloud config list bogus/` | local | EXACT | 479.74 | 2.08 | **230.9x** |
| `round5_adversarial_parity/beta_version_rejected_exit_2` | `gcloud beta --version` | local | EXACT | 422.99 | 1.62 | **260.9x** |
| `round5_adversarial_parity/alpha_version_invalid_choice_exit_2` | `gcloud alpha version` | local | EXACT | 892.35 | 1.64 | **543.1x** |
| `round5_adversarial_parity/project_short_flag_value_rejected_exit_2` | `gcloud --project -h version` | local | EXACT | 930.66 | 1.56 | **597.0x** |
| `round5_adversarial_parity/format_slice_single_index` | `gcloud projects list --limit=1 --format=value(projectId.slice(1))` | EXACT (1 req) | EXACT | 610.63 | 6.81 | **89.7x** |
| `round5_adversarial_parity/format_default_modifier_box` | `gcloud projects list --limit=1 --format=[box]` | EXACT (1 req) | EXACT | 591.40 | 6.30 | **93.8x** |
| `round5_adversarial_parity/format_flattened_nested_object` | `gcloud config list --format=flattened(core)` | local | EXACT | 517.94 | 2.04 | **253.5x** |
| `round5_adversarial_parity/format_config_export` | `gcloud config list --format=config[export]` | local | EXACT | 532.30 | 2.11 | **251.9x** |
| `round5_adversarial_parity/version_empty_format_default` | `gcloud version --format=` | local | EXACT | 490.63 | 1.79 | **273.6x** |
| `round5_adversarial_parity/filter_utf8_unquoted_non_ascii` | `gcloud config configurations list --filter=name=café --format=json` | local | EXACT | 504.18 | 2.33 | **215.9x** |
| `round5_adversarial_parity/filter_adjacent_trailing_equals_term` | `gcloud config configurations list --filter=name!=foo= name=default --format=value(name)` | local | EXACT | 525.08 | 2.30 | **228.7x** |
| `round5_adversarial_parity/filter_escaped_quote_double_equals` | `gcloud config configurations list --filter=name="a\"==b" --format=json` | local | EXACT | 511.48 | 2.30 | **222.5x** |
| `round5_adversarial_parity/filter_lt_list_rejected_exit_1` | `gcloud projects list --filter=projectId<(1)` | local | EXACT | 455.79 | 1.96 | **232.5x** |
| `round5_adversarial_parity/filter_empty_in_list_matches_zero` | `gcloud projects list --filter=projectId=() --format=json` | EXACT (1 req) | EXACT | 589.29 | 6.71 | **87.8x** |
| `round5_adversarial_parity/firstof_method_chained` | `gcloud config list --format=value(core.firstof(missing, project))` | local | EXACT | 509.74 | 2.01 | **253.9x** |
| `round5_adversarial_parity/meridian_ga_rejected_exit_2` | `gcloud meridian` | local | EXACT | 973.68 | 2.49 | **391.0x** |
| `round5_adversarial_parity/compute_machine_types_memory_gb` | `gcloud compute machine-types list --zones=us-central1-a` | EXACT (1 req) | EXACT | 819.85 | 7.13 | **115.1x** |
| `round6_adversarial_parity/config_set_storage_check_hashes_never` | `gcloud config set storage/check_hashes never` | local | EXACT | 564.19 | 3.21 | **175.9x** |
| `round6_adversarial_parity/config_list_api_endpoint_overrides_unset` | `gcloud config list api_endpoint_overrides/compute` | local | EXACT | 550.74 | 2.51 | **219.5x** |
| `round6_adversarial_parity/config_list_format_bracket_export` | `gcloud config list --format=[export]` | local | EXACT | 526.64 | 2.06 | **255.0x** |
| `round6_adversarial_parity/config_list_format_paren_projection` | `gcloud config list --format=(core.project)` | local | EXACT | 594.35 | 2.09 | **284.9x** |
| `round6_adversarial_parity/projects_table_space_before_paren` | `gcloud projects list --limit=2 --format=table (projectId,name)` | EXACT (1 req) | EXACT | 593.01 | 6.73 | **88.2x** |
| `round6_adversarial_parity/projects_format_no_box_override` | `gcloud projects list --limit=2 --format=table[box,no-box](projectId,name)` | EXACT (1 req) | EXACT | 588.30 | 7.37 | **79.9x** |
| `round6_adversarial_parity/projects_format_title_override` | `gcloud projects list --limit=2 --format=table[box,title='Old',title='Custom'](projectId,name)` | EXACT (1 req) | EXACT | 574.02 | 6.66 | **86.3x** |
| `round6_adversarial_parity/config_configs_flattened_custom_sep` | `gcloud config configurations list --format=flattened[separator='=']` | local | EXACT | 491.42 | 2.05 | **240.1x** |
| `round6_adversarial_parity/alpha_version_help_rejected_exit_2` | `gcloud alpha version --help` | local | EXACT | 863.56 | 2.06 | **418.6x** |
| `round6_adversarial_parity/meridian_help_rejected_exit_2` | `gcloud meridian --help` | local | EXACT | 912.82 | 2.42 | **376.4x** |
| `round6_adversarial_parity/beta_config_list_page_size_rejected_exit_2` | `gcloud beta config list --page-size=5` | local | EXACT | 424.46 | 1.85 | **229.1x** |
| `round6_adversarial_parity/topic_formats_unknown_flag_rejected_exit_2` | `gcloud topic formats --bogus` | local | EXACT | 412.91 | 2.42 | **170.5x** |
| `round6_adversarial_parity/filter_empty_lhs_rejected_exit_1` | `gcloud config configurations list --filter==foo` | local | EXACT | 433.26 | 1.99 | **217.8x** |
| `round6_adversarial_parity/filter_compound_empty_parens_rejected_exit_1` | `gcloud config configurations list --filter=name=default AND ()` | local | EXACT | 437.91 | 1.57 | **278.9x** |
| `round6_adversarial_parity/beta_ids_operations_list_track_isolated_exit_2` | `gcloud beta ids operations list` | local | EXACT | 418.82 | 2.22 | **189.0x** |
