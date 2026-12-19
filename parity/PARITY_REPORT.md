# gcloud-rs Byte-for-Byte Parity & Benchmark Report

- **Upstream Google Cloud SDK**: `594.0.0` (`python/3.14.10`)
- **Parity Pass Rate**: **328/328** (100.0%)
- **Wire Byte-for-Byte Exact**: **187/187**
- **Speedup vs Python gcloud**: **median 109.5x** (mean 158.3x, max 587.7x; median Python `564.18ms` vs Rust `6.26ms`)

| Suite / Case | Command | Wire Parity | Output Parity | Python (ms) | Rust (ms) | Speedup |
|---|---|---|---|---:|---:|---:|
| `config/set_project` | `gcloud config set project demo-proj` | local | EXACT | 599.73 | 4.99 | **120.3x** |
| `config/get_value_project` | `gcloud config get-value project` | local | EXACT | 485.84 | 2.01 | **242.1x** |
| `config/get_project` | `gcloud config get core/project` | local | EXACT | 469.81 | 2.23 | **210.6x** |
| `config/get_value_unset` | `gcloud config get-value compute/zone` | local | EXACT | 496.52 | 2.24 | **222.1x** |
| `config/unset_project` | `gcloud config unset project` | local | EXACT | 502.49 | 3.77 | **133.1x** |
| `config/list_properties` | `gcloud config list` | local | EXACT | 568.70 | 2.19 | **259.6x** |
| `config/list_properties_json` | `gcloud config list --format=json` | local | EXACT | 544.65 | 2.27 | **239.5x** |
| `config/configurations_list` | `gcloud config configurations list` | local | EXACT | 553.70 | 2.27 | **244.4x** |
| `config/configurations_create` | `gcloud config configurations create staging` | local | EXACT | 594.30 | 2.46 | **241.9x** |
| `config/configurations_create_no_activate` | `gcloud config configurations create staging --no-activate` | local | EXACT | 529.01 | 2.24 | **236.3x** |
| `auth/print_access_token_from_file` | `gcloud auth print-access-token` | local | EXACT | 538.73 | 2.23 | **241.3x** |
| `auth/auth_list_empty` | `gcloud auth list` | local | EXACT | 521.17 | 2.12 | **245.6x** |
| `projects/list_default_table` | `gcloud projects list` | EXACT (1 req) | EXACT | 567.98 | 6.45 | **88.0x** |
| `projects/list_json` | `gcloud projects list --format=json` | EXACT (1 req) | EXACT | 560.88 | 6.76 | **82.9x** |
| `projects/list_value_projection` | `gcloud projects list --format=value(projectId,projectNumber)` | EXACT (1 req) | EXACT | 591.37 | 6.78 | **87.2x** |
| `projects/list_filter` | `gcloud projects list --filter=projectId=demo-proj` | EXACT (1 req) | EXACT | 582.28 | 6.78 | **85.8x** |
| `projects/list_sort_and_limit` | `gcloud projects list --sort-by=~projectId --limit=2` | EXACT (1 req) | EXACT | 569.99 | 6.47 | **88.1x** |
| `projects/list_paginated` | `gcloud projects list --page-size=2` | EXACT (1 req) | EXACT | 595.32 | 6.69 | **88.9x** |
| `projects/describe_project` | `gcloud projects describe demo-proj` | EXACT (1 req) | EXACT | 595.33 | 8.71 | **68.4x** |
| `projects/describe_project_json` | `gcloud projects describe demo-proj --format=json` | EXACT (1 req) | EXACT | 590.09 | 6.65 | **88.7x** |
| `projects/get_iam_policy` | `gcloud projects get-iam-policy demo-proj` | EXACT (1 req) | EXACT | 640.09 | 8.29 | **77.2x** |
| `projects/organizations_list` | `gcloud organizations list` | EXACT (1 req) | EXACT | 623.79 | 6.75 | **92.5x** |
| `projects/organizations_describe` | `gcloud organizations describe 111222333444` | EXACT (1 req) | EXACT | 596.16 | 8.97 | **66.4x** |
| `projects/folders_list` | `gcloud resource-manager folders list --organization=111222333444` | EXACT (1 req) | EXACT | 606.24 | 6.65 | **91.1x** |
| `projects/folders_describe` | `gcloud resource-manager folders describe 444555666` | EXACT (1 req) | EXACT | 569.03 | 8.60 | **66.2x** |
| `compute/instances_list` | `gcloud compute instances list` | EXACT (1 req) | EXACT | 849.71 | 6.72 | **126.4x** |
| `compute/instances_list_zonal` | `gcloud compute instances list --zones=us-central1-a` | EXACT (1 req) | EXACT | 837.57 | 6.58 | **127.3x** |
| `compute/instances_describe` | `gcloud compute instances describe web-1 --zone=us-central1-a` | EXACT (1 req) | EXACT | 804.11 | 8.54 | **94.1x** |
| `compute/zones_list` | `gcloud compute zones list` | EXACT (1 req) | EXACT | 817.63 | 6.79 | **120.4x** |
| `compute/zones_describe` | `gcloud compute zones describe us-central1-a` | EXACT (1 req) | EXACT | 779.36 | 8.52 | **91.5x** |
| `compute/regions_list` | `gcloud compute regions list` | EXACT (1 req) | EXACT | 836.21 | 6.57 | **127.2x** |
| `compute/networks_list` | `gcloud compute networks list` | EXACT (1 req) | EXACT | 893.15 | 6.84 | **130.5x** |
| `compute/networks_describe` | `gcloud compute networks describe default` | EXACT (1 req) | EXACT | 863.01 | 8.51 | **101.4x** |
| `compute/firewall_rules_describe` | `gcloud compute firewall-rules describe default-allow-ssh` | EXACT (1 req) | EXACT | 798.19 | 9.19 | **86.8x** |
| `compute/project_info_describe` | `gcloud compute project-info describe` | EXACT (1 req) | EXACT | 802.90 | 8.58 | **93.6x** |
| `iam_services_billing/iam_sa_list` | `gcloud iam service-accounts list` | EXACT (1 req) | EXACT | 608.71 | 6.97 | **87.3x** |
| `iam_services_billing/iam_sa_describe` | `gcloud iam service-accounts describe runner@demo-proj.iam.gserviceaccount.com` | EXACT (1 req) | EXACT | 573.78 | 8.70 | **66.0x** |
| `iam_services_billing/iam_sa_keys_list` | `gcloud iam service-accounts keys list --iam-account=runner@demo-proj.iam.gserviceaccount.com` | EXACT (1 req) | EXACT | 573.44 | 6.35 | **90.3x** |
| `iam_services_billing/iam_roles_describe` | `gcloud iam roles describe roles/viewer` | EXACT (1 req) | EXACT | 561.79 | 8.04 | **69.8x** |
| `iam_services_billing/services_list` | `gcloud services list` | EXACT (1 req) | EXACT | 568.65 | 7.01 | **81.1x** |
| `iam_services_billing/billing_accounts_list` | `gcloud billing accounts list` | EXACT (1 req) | EXACT | 567.57 | 6.61 | **85.9x** |
| `iam_services_billing/billing_accounts_describe` | `gcloud billing accounts describe 012345-6789AB-CDEF01` | EXACT (1 req) | EXACT | 584.95 | 8.89 | **65.8x** |
| `iam_services_billing/billing_projects_describe` | `gcloud billing projects describe demo-proj` | EXACT (1 req) | EXACT | 568.63 | 8.94 | **63.6x** |
| `cloud_services/pubsub_topics_list` | `gcloud pubsub topics list` | EXACT (1 req) | EXACT | 650.61 | 8.99 | **72.4x** |
| `cloud_services/pubsub_topics_describe` | `gcloud pubsub topics describe events` | EXACT (1 req) | EXACT | 588.70 | 8.67 | **67.9x** |
| `cloud_services/pubsub_subscriptions_list` | `gcloud pubsub subscriptions list` | EXACT (1 req) | EXACT | 622.08 | 8.52 | **73.0x** |
| `cloud_services/secrets_list` | `gcloud secrets list` | EXACT (1 req) | EXACT | 591.56 | 6.99 | **84.6x** |
| `cloud_services/secrets_describe` | `gcloud secrets describe db-password` | EXACT (1 req) | EXACT | 610.72 | 8.93 | **68.4x** |
| `cloud_services/secrets_versions_list` | `gcloud secrets versions list db-password` | EXACT (1 req) | EXACT | 623.71 | 7.09 | **88.0x** |
| `cloud_services/secrets_versions_access` | `gcloud secrets versions access 1 --secret=db-password` | EXACT (1 req) | EXACT | 605.08 | 6.67 | **90.8x** |
| `cloud_services/dns_zones_list` | `gcloud dns managed-zones list` | EXACT (1 req) | EXACT | 593.07 | 6.74 | **88.0x** |
| `cloud_services/dns_zones_describe` | `gcloud dns managed-zones describe example-zone` | EXACT (1 req) | EXACT | 627.20 | 8.11 | **77.3x** |
| `cloud_services/kms_keyrings_list` | `gcloud kms keyrings list --location=global` | EXACT (1 req) | EXACT | 589.61 | 6.56 | **89.9x** |
| `cloud_services/kms_keys_list` | `gcloud kms keys list --location=global --keyring=prod-ring` | EXACT (1 req) | EXACT | 594.62 | 6.43 | **92.4x** |
| `cloud_services/sql_instances_list` | `gcloud sql instances list` | EXACT (1 req) | EXACT | 609.48 | 6.41 | **95.1x** |
| `cloud_services/sql_instances_describe` | `gcloud sql instances describe prod-pg` | EXACT (1 req) | EXACT | 618.95 | 8.67 | **71.4x** |
| `cloud_services/sql_databases_list` | `gcloud sql databases list --instance=prod-pg` | EXACT (1 req) | EXACT | 624.97 | 6.66 | **93.9x** |
| `cloud_services/artifacts_repos_list` | `gcloud artifacts repositories list --location=us-central1` | EXACT (1 req) | EXACT | 689.01 | 6.94 | **99.3x** |
| `cloud_services/builds_list` | `gcloud builds list` | EXACT (1 req) | EXACT | 725.32 | 6.79 | **106.8x** |
| `cloud_services/builds_describe` | `gcloud builds describe b-1001` | EXACT (1 req) | EXACT | 679.57 | 8.29 | **82.0x** |
| `cloud_services/container_clusters_list` | `gcloud container clusters list` | EXACT (1 req) | EXACT | 818.63 | 6.97 | **117.4x** |
| `cloud_services/container_clusters_describe` | `gcloud container clusters describe prod-cluster --region=us-central1` | EXACT (1 req) | EXACT | 790.74 | 8.43 | **93.8x** |
| `cloud_services/logging_logs_list` | `gcloud logging logs list` | EXACT (1 req) | EXACT | 565.53 | 6.04 | **93.6x** |
| `cloud_services/logging_sinks_list` | `gcloud logging sinks list` | EXACT (1 req) | EXACT | 598.48 | 6.63 | **90.2x** |
| `mutations_formats_errors/format_csv` | `gcloud projects list --format=csv(projectId,name)` | EXACT (1 req) | EXACT | 580.37 | 6.60 | **88.0x** |
| `mutations_formats_errors/format_yaml` | `gcloud projects list --format=yaml` | EXACT (1 req) | EXACT | 571.17 | 11.00 | **51.9x** |
| `mutations_formats_errors/format_none` | `gcloud projects list --format=none` | EXACT (1 req) | EXACT | 562.35 | 6.72 | **83.7x** |
| `mutations_formats_errors/compute_zones_uri` | `gcloud compute zones list --uri` | EXACT (1 req) | EXACT | 769.73 | 6.74 | **114.1x** |
| `mutations_formats_errors/compute_instances_filter_running` | `gcloud compute instances list --filter=status=RUNNING` | EXACT (1 req) | EXACT | 785.02 | 6.46 | **121.4x** |
| `mutations_formats_errors/compute_networks_json` | `gcloud compute networks list --format=json` | EXACT (1 req) | EXACT | 821.28 | 6.86 | **119.8x** |
| `mutations_formats_errors/pubsub_topics_create` | `gcloud pubsub topics create new-topic` | EXACT (1 req) | EXACT | 636.55 | 8.24 | **77.3x** |
| `mutations_formats_errors/pubsub_topics_delete` | `gcloud pubsub topics delete events` | EXACT (1 req) | EXACT | 596.66 | 6.78 | **88.0x** |
| `mutations_formats_errors/pubsub_topics_publish` | `gcloud pubsub topics publish events --message=hello-rust` | EXACT (1 req) | EXACT | 624.03 | 7.74 | **80.6x** |
| `mutations_formats_errors/iam_sa_create` | `gcloud iam service-accounts create ci-bot --display-name=CI Bot` | EXACT (1 req) | EXACT | 580.11 | 6.44 | **90.0x** |
| `mutations_formats_errors/iam_sa_delete` | `gcloud iam service-accounts delete runner@demo-proj.iam.gserviceaccount.com --quiet` | EXACT (1 req) | EXACT | 543.24 | 6.36 | **85.4x** |
| `mutations_formats_errors/projects_delete_quiet` | `gcloud projects delete beta-proj --quiet` | EXACT (1 req) | EXACT | 1535.02 | 37.30 | **41.2x** |
| `mutations_formats_errors/projects_undelete` | `gcloud projects undelete demo-proj` | EXACT (1 req) | EXACT | 4378.12 | 35.81 | **122.2x** |
| `mutations_formats_errors/error_404_project_not_found` | `gcloud projects describe does-not-exist-proj` | EXACT (1 req) | EXACT | 3474.68 | 31.96 | **108.7x** |
| `declarative_yaml/workflows_list_declarative` | `gcloud workflows list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 3959.22 | 43.95 | **90.1x** |
| `declarative_yaml/workflows_describe_declarative` | `gcloud workflows describe my-wf --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 4584.24 | 44.22 | **103.7x** |
| `declarative_yaml/active_directory_domains_list_declarative` | `gcloud active-directory domains list --format=json` | EXACT (1 req) | EXACT | 3952.72 | 42.05 | **94.0x** |
| `data_services/spanner_instances_list` | `gcloud spanner instances list --format=json` | EXACT (1 req) | EXACT | 1261.28 | 5.99 | **210.7x** |
| `data_services/spanner_instances_describe` | `gcloud spanner instances describe prod-spanner` | EXACT (1 req) | EXACT | 564.58 | 8.49 | **66.5x** |
| `data_services/spanner_databases_list` | `gcloud spanner databases list --instance=prod-spanner --format=json` | EXACT (1 req) | EXACT | 559.53 | 6.24 | **89.7x** |
| `data_services/spanner_databases_describe` | `gcloud spanner databases describe orders --instance=prod-spanner` | EXACT (1 req) | EXACT | 555.89 | 8.18 | **67.9x** |
| `data_services/bigtable_instances_list` | `gcloud bigtable instances list --format=json` | EXACT (1 req) | EXACT | 542.91 | 6.50 | **83.6x** |
| `data_services/bigtable_instances_describe` | `gcloud bigtable instances describe bt-prod` | EXACT (1 req) | EXACT | 532.97 | 7.75 | **68.8x** |
| `data_services/bigtable_clusters_list` | `gcloud bigtable clusters list --format=json` | EXACT (1 req) | EXACT | 556.17 | 6.38 | **87.2x** |
| `data_services/firestore_databases_list` | `gcloud firestore databases list --format=json` | EXACT (1 req) | EXACT | 484.95 | 6.19 | **78.4x** |
| `data_services/firestore_databases_describe` | `gcloud firestore databases describe --database=(default)` | EXACT (1 req) | EXACT | 502.50 | 8.12 | **61.9x** |
| `data_services/alloydb_clusters_list` | `gcloud alloydb clusters list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 509.21 | 6.26 | **81.3x** |
| `data_services/alloydb_clusters_describe` | `gcloud alloydb clusters describe alloy-1 --region=us-central1` | EXACT (1 req) | EXACT | 529.68 | 7.94 | **66.7x** |
| `data_services/dataproc_clusters_list` | `gcloud dataproc clusters list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 580.75 | 5.83 | **99.6x** |
| `data_services/dataproc_clusters_describe` | `gcloud dataproc clusters describe spark-1 --region=us-central1` | EXACT (1 req) | EXACT | 534.66 | 8.00 | **66.8x** |
| `data_services/composer_environments_list` | `gcloud composer environments list --locations=us-central1 --format=json` | EXACT (1 req) | EXACT | 582.24 | 5.72 | **101.7x** |
| `data_services/scheduler_jobs_list` | `gcloud scheduler jobs list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 556.48 | 6.30 | **88.3x** |
| `data_services/scheduler_jobs_describe` | `gcloud scheduler jobs describe daily-backup --location=us-central1` | EXACT (1 req) | EXACT | 553.42 | 7.71 | **71.8x** |
| `platform_ai_security/tasks_queues_list` | `gcloud tasks queues list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 531.98 | 6.28 | **84.7x** |
| `platform_ai_security/tasks_queues_describe` | `gcloud tasks queues describe email-queue --location=us-central1` | EXACT (1 req) | EXACT | 539.59 | 7.66 | **70.5x** |
| `platform_ai_security/monitoring_policies_list` | `gcloud monitoring policies list --format=json` | EXACT (1 req) | EXACT | 605.41 | 6.32 | **95.7x** |
| `platform_ai_security/monitoring_channels_list_beta` | `gcloud beta monitoring channels list --format=json` | EXACT (1 req) | EXACT | 536.13 | 6.05 | **88.6x** |
| `platform_ai_security/deploy_pipelines_list` | `gcloud deploy delivery-pipelines list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 528.05 | 6.22 | **84.8x** |
| `platform_ai_security/eventarc_triggers_list` | `gcloud eventarc triggers list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 518.63 | 5.88 | **88.3x** |
| `platform_ai_security/redis_instances_list` | `gcloud redis instances list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 539.55 | 6.21 | **86.8x** |
| `platform_ai_security/redis_instances_describe` | `gcloud redis instances describe cache-1 --region=us-central1` | EXACT (1 req) | EXACT | 549.61 | 7.25 | **75.8x** |
| `platform_ai_security/memcache_instances_list` | `gcloud memcache instances list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 544.10 | 6.31 | **86.3x** |
| `platform_ai_security/filestore_instances_describe` | `gcloud filestore instances describe nfs-1 --zone=us-central1-a` | EXACT (1 req) | EXACT | 552.52 | 8.41 | **65.7x** |
| `platform_ai_security/app_describe` | `gcloud app describe` | EXACT (1 req) | EXACT | 566.36 | 7.94 | **71.3x** |
| `platform_ai_security/ai_custom_jobs_list` | `gcloud ai custom-jobs list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 635.10 | 6.21 | **102.2x** |
| `platform_ai_security/ai_models_list` | `gcloud ai models list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 630.65 | 6.45 | **97.8x** |
| `platform_ai_security/ai_endpoints_list` | `gcloud ai endpoints list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 680.16 | 6.58 | **103.3x** |
| `platform_ai_security/org_policies_list` | `gcloud org-policies list --project=demo-proj --format=json` | EXACT (1 req) | EXACT | 567.42 | 6.85 | **82.9x** |
| `platform_ai_security/privateca_pools_list` | `gcloud privateca pools list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 580.98 | 6.61 | **87.9x** |
| `platform_ai_security/api_gateway_apis_list` | `gcloud api-gateway apis list --format=json` | EXACT (1 req) | EXACT | 574.92 | 6.70 | **85.8x** |
| `storage_and_tracks/beta_projects_list` | `gcloud beta projects list` | EXACT (1 req) | EXACT | 584.50 | 6.62 | **88.3x** |
| `storage_and_tracks/alpha_projects_describe` | `gcloud alpha projects describe demo-proj` | EXACT (1 req) | EXACT | 591.60 | 8.29 | **71.4x** |
| `storage_and_tracks/beta_compute_zones_list` | `gcloud beta compute zones list` | EXACT (1 req) | EXACT | 880.80 | 6.78 | **130.0x** |
| `storage_and_tracks/container_clusters_get_credentials` | `gcloud container clusters get-credentials prod-cluster --region=us-central1` | EXACT (1 req) | EXACT | 781.27 | 7.34 | **106.5x** |
| `real_world_fidelity/iam_sa_list_proto3_json` | `gcloud iam service-accounts list --format=json` | EXACT (1 req) | EXACT | 508.37 | 5.87 | **86.6x** |
| `real_world_fidelity/iam_sa_list_proto3_table` | `gcloud iam service-accounts list` | EXACT (1 req) | EXACT | 526.28 | 6.59 | **79.8x** |
| `real_world_fidelity/logging_logs_list_json` | `gcloud logging logs list --format=json` | EXACT (1 req) | EXACT | 516.13 | 6.32 | **81.6x** |
| `real_world_fidelity/org_policies_list_missing_scope` | `gcloud org-policies list --format=json` | local | EXACT | 381.77 | 1.76 | **217.3x** |
| `real_world_fidelity/projects_describe_retry_429` | `gcloud projects describe flaky-429-proj --format=json` | EXACT (2 req) | EXACT | 1516.79 | 1006.50 | **1.5x** |
| `real_world_fidelity/projects_describe_retry_503` | `gcloud projects describe flaky-503-proj --format=json` | EXACT (2 req) | EXACT | 2172.95 | 1006.70 | **2.2x** |
| `real_world_fidelity/billing_project_describe_disabled` | `gcloud billing projects describe billing-disabled-proj --format=json` | EXACT (1 req) | EXACT | 514.99 | 5.68 | **90.7x** |
| `real_world_fidelity/kms_keyrings_billing_disabled_400` | `gcloud kms keyrings list --project=billing-disabled-proj --location=global --format=json` | EXACT (1 req) | EXACT | 534.93 | 6.21 | **86.2x** |
| `real_world_fidelity/alloydb_clusters_billing_disabled_403` | `gcloud alloydb clusters list --project=billing-disabled-proj --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 551.20 | 6.11 | **90.2x** |
| `pagination_auth_formats/services_list_paginated_2req_keepalive` | `gcloud services list --page-size=1 --format=json` | EXACT (2 req) | EXACT | 527.07 | 6.58 | **80.1x** |
| `pagination_auth_formats/services_list_paginated_early_limit` | `gcloud services list --page-size=1 --limit=1 --format=json` | EXACT (1 req) | EXACT | 513.96 | 6.01 | **85.5x** |
| `pagination_auth_formats/projects_list_paginated_all` | `gcloud projects list --page-size=2 --format=json` | EXACT (1 req) | EXACT | 532.44 | 6.33 | **84.1x** |
| `pagination_auth_formats/projects_list_paginated_early_limit` | `gcloud projects list --page-size=2 --limit=2 --format=json` | EXACT (1 req) | EXACT | 534.11 | 6.25 | **85.4x** |
| `pagination_auth_formats/pubsub_list_with_quota_project_header` | `gcloud pubsub topics list --format=json` | EXACT (1 req) | EXACT | 547.15 | 5.95 | **92.0x** |
| `pagination_auth_formats/format_value_multi_col` | `gcloud projects list --format=value(projectId,name)` | EXACT (1 req) | EXACT | 544.17 | 6.11 | **89.1x** |
| `pagination_auth_formats/format_csv_multi_col` | `gcloud projects list --format=csv(projectId,name)` | EXACT (1 req) | EXACT | 547.55 | 6.03 | **90.8x** |
| `pagination_auth_formats/format_list_bullet` | `gcloud projects list --format=list(projectId)` | EXACT (1 req) | EXACT | 538.84 | 6.23 | **86.5x** |
| `pagination_auth_formats/format_text_key_val` | `gcloud projects describe demo-proj --format=text(projectId,name)` | EXACT (1 req) | EXACT | 529.61 | 6.02 | **88.0x** |
| `pagination_auth_formats/format_flattened` | `gcloud projects describe demo-proj --format=flattened(projectId,name)` | EXACT (1 req) | EXACT | 522.51 | 6.37 | **82.0x** |
| `pagination_auth_formats/format_get_single` | `gcloud projects describe demo-proj --format=get(projectId)` | EXACT (1 req) | EXACT | 536.48 | 6.49 | **82.7x** |
| `pagination_auth_formats/sort_by_reverse_project_id` | `gcloud projects list --sort-by=~projectId --format=value(projectId)` | EXACT (1 req) | EXACT | 577.81 | 6.21 | **93.0x** |
| `pagination_auth_formats/filter_compound_or` | `gcloud projects list --filter=projectId=alpha-proj OR projectId=beta-proj --format=value(projectId)` | EXACT (1 req) | EXACT | 542.60 | 6.55 | **82.8x** |
| `pagination_auth_formats/compute_instances_flatten_nics` | `gcloud compute instances list --flatten=networkInterfaces[] --format=value(name,networkInterfaces.networkIP)` | EXACT (1 req) | EXACT | 807.96 | 6.67 | **121.2x** |
| `discrepancy_report_fixes/unrecognized_flag_rejected_exit_2` | `gcloud projects list --not-a-real-flag` | local | EXACT | 427.66 | 2.44 | **174.9x** |
| `discrepancy_report_fixes/compute_routers_list_aggregated` | `gcloud compute routers list --format=json` | EXACT (1 req) | EXACT | 846.34 | 6.53 | **129.6x** |
| `discrepancy_report_fixes/artifacts_repos_list_all_locations` | `gcloud artifacts repositories list --format=json` | EXACT (2 req) | EXACT | 682.11 | 10.83 | **63.0x** |
| `discrepancy_report_fixes/storage_ls_empty_project_exits_1` | `gcloud storage ls --project=empty-storage-proj` | EXACT (1 req) | EXACT | 744.28 | 6.71 | **111.0x** |
| `discrepancy_report_fixes/monitoring_channels_ga_rejected_exit_2` | `gcloud monitoring channels list --format=json` | local | EXACT | 433.56 | 1.90 | **228.4x** |
| `discrepancy_report_fixes/config_get_value_unknown_prop_exit_1` | `gcloud config get-value core/nonexistent_prop` | local | EXACT | 486.73 | 2.08 | **233.4x** |
| `discrepancy_report_fixes/projects_get_iam_policy_urlsafe_etag` | `gcloud projects get-iam-policy demo-proj --format=json` | EXACT (1 req) | EXACT | 612.83 | 6.43 | **95.3x** |
| `discrepancy_report_fixes/artifacts_locations_list_projected_json` | `gcloud artifacts locations list --format=json` | EXACT (1 req) | EXACT | 632.80 | 6.18 | **102.3x** |
| `discrepancy_report_fixes/compute_project_info_quota_floats` | `gcloud compute project-info describe --format=json` | EXACT (1 req) | EXACT | 744.98 | 6.21 | **120.1x** |
| `discrepancy_report_fixes/format_table_unicode_box` | `gcloud compute zones list --format=table[box](name,status)` | EXACT (1 req) | EXACT | 787.51 | 6.42 | **122.7x** |
| `discrepancy_report_fixes/format_flattened_bare_sorted_aligned` | `gcloud projects describe demo-proj --format=flattened` | EXACT (1 req) | EXACT | 557.32 | 7.00 | **79.6x** |
| `version_help_errors/version_flag_exact` | `gcloud --version` | local | EXACT | 490.70 | 1.99 | **247.2x** |
| `version_help_errors/version_cmd_exact` | `gcloud version` | local | EXACT | 510.11 | 1.79 | **285.0x** |
| `version_help_errors/version_json_exact` | `gcloud version --format=json` | local | EXACT | 494.90 | 2.05 | **241.4x** |
| `version_help_errors/projects_list_help_exact` | `gcloud projects list --help` | local | EXACT | 577.88 | 2.60 | **222.0x** |
| `version_help_errors/projects_describe_help_exact` | `gcloud projects describe --help` | local | EXACT | 535.41 | 2.66 | **201.3x** |
| `version_help_errors/projects_group_help_exact` | `gcloud projects --help` | local | EXACT | 579.83 | 2.53 | **229.1x** |
| `version_help_errors/help_subcommand_projects_list_exact` | `gcloud help projects list` | local | EXACT | 555.36 | 2.55 | **217.9x** |
| `version_help_errors/storage_buckets_list_help_exact` | `gcloud storage buckets list --help` | local | EXACT | 758.70 | 3.52 | **215.4x** |
| `version_help_errors/bare_gcloud_exit_2` | `gcloud ` | local | EXACT | 851.69 | 1.86 | **457.2x** |
| `version_help_errors/invalid_top_level_command_exit_2` | `gcloud not-a-real-command` | local | EXACT | 914.85 | 2.21 | **414.1x** |
| `version_help_errors/projects_describe_missing_arg_exit_2_exact` | `gcloud projects describe` | local | EXACT | 440.36 | 1.79 | **245.5x** |
| `version_help_errors/projects_missing_subcmd_exit_2_exact` | `gcloud projects` | local | EXACT | 570.08 | 2.74 | **208.3x** |
| `version_help_errors/config_missing_subcmd_exit_2_exact` | `gcloud config` | local | EXACT | 512.66 | 2.46 | **208.8x** |
| `version_help_errors/projects_invalid_subcmd_exit_2_exact` | `gcloud projects not-a-real-subcmd` | local | EXACT | 604.02 | 2.27 | **266.1x** |
| `version_help_errors/empty_list_stderr_storage_buckets` | `gcloud storage buckets list --project=empty-storage-proj` | EXACT (1 req) | EXACT | 728.17 | 6.37 | **114.3x** |
| `version_help_errors/empty_list_stderr_config_configurations_filtered` | `gcloud config configurations list --filter=name=nonexistent-xyz` | local | EXACT | 475.84 | 2.01 | **236.5x** |
| `deep_parity_extensions/compute_regions_list_quota_table` | `gcloud compute regions list` | EXACT (1 req) | EXACT | 799.11 | 6.78 | **117.9x** |
| `deep_parity_extensions/iam_roles_describe_long_yaml_wrap` | `gcloud iam roles describe roles/editor` | EXACT (1 req) | EXACT | 535.78 | 8.29 | **64.6x** |
| `deep_parity_extensions/config_list_all_core_section` | `gcloud config list --all core/` | local | EXACT | 488.64 | 2.29 | **213.7x** |
| `deep_parity_extensions/config_list_all_core_json` | `gcloud config list --all core/ --format=json` | local | EXACT | 487.02 | 2.15 | **226.9x** |
| `deep_parity_extensions/config_list_all_compute_section` | `gcloud config list --all compute/` | local | EXACT | 531.98 | 2.29 | **232.0x** |
| `deep_parity_extensions/config_list_all_missing_slash_exit_1` | `gcloud config list --all core` | local | EXACT | 437.74 | 2.12 | **206.1x** |
| `deep_parity_extensions/config_set_unknown_prop_exit_1` | `gcloud config set core/nonexistent_prop foo` | local | EXACT | 504.99 | 2.01 | **250.7x** |
| `deep_parity_extensions/config_unset_unknown_prop_exit_1` | `gcloud config unset core/nonexistent_prop` | local | EXACT | 423.49 | 1.83 | **231.0x** |
| `deep_parity_extensions/config_set_missing_args_exit_2` | `gcloud config set` | local | EXACT | 474.42 | 2.35 | **201.8x** |
| `deep_parity_extensions/config_unset_missing_args_exit_2` | `gcloud config unset` | local | EXACT | 412.05 | 1.85 | **223.2x** |
| `deep_parity_extensions/config_get_missing_args_exit_2` | `gcloud config get` | local | EXACT | 435.29 | 1.80 | **242.2x** |
| `deep_parity_extensions/config_configurations_describe_missing_exit_1` | `gcloud config configurations describe nonexistent_cfg` | local | EXACT | 416.55 | 1.89 | **221.0x** |
| `deep_parity_extensions/topic_formats_exact` | `gcloud topic formats` | local | EXACT | 591.14 | 2.34 | **252.7x** |
| `deep_parity_extensions/topic_filters_exact` | `gcloud topic filters` | local | EXACT | 654.77 | 2.55 | **257.0x** |
| `deep_parity_extensions/short_help_projects_list` | `gcloud projects list -h` | local | EXACT | 418.30 | 2.40 | **174.1x** |
| `deep_parity_extensions/short_help_projects_group` | `gcloud projects -h` | local | EXACT | 546.33 | 2.52 | **217.1x** |
| `deep_parity_extensions/short_help_projects_describe` | `gcloud projects describe -h` | local | EXACT | 453.62 | 2.62 | **172.9x** |
| `deep_parity_extensions/short_help_config_set` | `gcloud config set -h` | local | EXACT | 522.49 | 3.31 | **157.9x** |
| `deep_parity_extensions/projects_list_regex_filter` | `gcloud projects list --filter=projectId~^demo- --format=value(projectId)` | EXACT (1 req) | EXACT | 582.30 | 7.18 | **81.1x** |
| `deep_parity_extensions/projects_list_no_user_output_enabled` | `gcloud projects list --no-user-output-enabled` | EXACT (1 req) | EXACT | 596.43 | 6.63 | **90.0x** |
| `deep_parity_extensions/config_list_no_user_output_enabled` | `gcloud config list --no-user-output-enabled` | local | EXACT | 549.12 | 2.13 | **257.4x** |
| `deep_parity_extensions/projects_list_text_projected_exact` | `gcloud projects list --format=text(projectId,name)` | EXACT (1 req) | EXACT | 563.36 | 6.43 | **87.6x** |
| `deep_parity_extensions/projects_list_flattened_projected_exact` | `gcloud projects list --format=flattened(projectId,name)` | EXACT (1 req) | EXACT | 595.09 | 6.78 | **87.7x** |
| `deep_parity_extensions/info_basic_version_value` | `gcloud info --format=value(basic.version)` | local | EXACT | 535.08 | 2.20 | **243.6x** |
| `deep_parity_extensions/info_config_active_name_value` | `gcloud info --format=value(config.active_config_name)` | local | EXACT | 547.12 | 2.27 | **240.6x** |
| `deep_parity_extensions/info_config_universe_domain_value` | `gcloud info --format=value(config.universe_domain)` | local | EXACT | 535.60 | 2.10 | **255.5x** |
| `adversarial_and_emulator_parity/unknown_short_flag_exit_2` | `gcloud projects list -z` | local | EXACT | 469.93 | 1.77 | **265.3x** |
| `adversarial_and_emulator_parity/invalid_verbosity_exit_2` | `gcloud projects list --verbosity=bogus` | local | EXACT | 463.69 | 1.92 | **241.0x** |
| `adversarial_and_emulator_parity/limit_on_non_list_exit_2` | `gcloud projects describe demo-proj --limit=1` | local | EXACT | 464.66 | 1.99 | **233.6x** |
| `adversarial_and_emulator_parity/invalid_filter_unbalanced_paren_exit_1` | `gcloud projects list --filter=(projectId=demo-proj` | local | EXACT | 524.54 | 2.03 | **258.9x** |
| `adversarial_and_emulator_parity/invalid_format_unknown_exit_1` | `gcloud projects list --format=bogusformat()` | local | EXACT | 543.63 | 1.97 | **275.4x** |
| `adversarial_and_emulator_parity/filter_spaced_operator_exact` | `gcloud services list --filter=config.name = compute.googleapis.com --format=value(config.name)` | EXACT (1 req) | EXACT | 576.95 | 7.24 | **79.7x** |
| `adversarial_and_emulator_parity/filter_wildcard_colon_exact` | `gcloud services list --filter=config.name:comp* --format=value(config.name)` | EXACT (1 req) | EXACT | 585.52 | 7.61 | **77.0x** |
| `adversarial_and_emulator_parity/filter_regex_escape_digits_exact` | `gcloud projects list --filter=projectNumber ~ "^123\d+" --format=value(projectId)` | EXACT (1 req) | EXACT | 603.99 | 7.47 | **80.9x** |
| `adversarial_and_emulator_parity/filter_in_list_syntax_exact` | `gcloud services list --filter=config.name=(compute.googleapis.com, iam.googleapis.com) --format=value(config.name)` | EXACT (1 req) | EXACT | 595.90 | 6.75 | **88.3x** |
| `adversarial_and_emulator_parity/filter_negative_literal_after_op_exact` | `gcloud services list --filter=config.name = compute.googleapis.com AND config.name != -compute --format=value(config.name)` | EXACT (1 req) | EXACT | 599.62 | 6.63 | **90.4x** |
| `adversarial_and_emulator_parity/format_json_projection_exact` | `gcloud projects list --limit=2 --format=json(projectId,name)` | EXACT (1 req) | EXACT | 596.97 | 6.62 | **90.2x** |
| `adversarial_and_emulator_parity/format_yaml_projection_exact` | `gcloud projects list --limit=1 --format=yaml(projectId)` | EXACT (1 req) | EXACT | 610.10 | 7.98 | **76.4x** |
| `adversarial_and_emulator_parity/format_boxed_table_with_title_exact` | `gcloud projects list --limit=2 --format=table[box,title='Projects'](projectId,name)` | EXACT (1 req) | EXACT | 578.72 | 6.86 | **84.4x** |
| `adversarial_and_emulator_parity/format_quoted_bracket_in_title_exact` | `gcloud projects list --limit=1 --format=table[title='a]b'](projectId)` | EXACT (1 req) | EXACT | 645.19 | 6.89 | **93.6x** |
| `adversarial_and_emulator_parity/config_list_single_property_exact` | `gcloud config list core/project` | local | EXACT | 566.38 | 2.31 | **245.0x** |
| `adversarial_and_emulator_parity/config_list_unset_single_property_exact` | `gcloud config list core/project` | local | EXACT | 552.46 | 2.49 | **221.5x** |
| `adversarial_and_emulator_parity/config_list_unqualified_property_exact` | `gcloud config list project` | local | EXACT | 570.04 | 2.32 | **245.5x** |
| `adversarial_and_emulator_parity/config_list_no_all_exact` | `gcloud config list --no-all` | local | EXACT | 538.12 | 2.26 | **238.3x** |
| `adversarial_and_emulator_parity/config_list_no_quiet_exit_2` | `gcloud config list --no-quiet` | local | EXACT | 466.40 | 1.93 | **242.2x** |
| `adversarial_and_emulator_parity/config_set_invalid_bool_exit_1` | `gcloud config set core/disable_usage_reporting notabool` | local | EXACT | 560.54 | 2.03 | **276.1x** |
| `adversarial_and_emulator_parity/config_configurations_delete_missing_arg_exit_2` | `gcloud config configurations delete` | local | EXACT | 469.29 | 1.97 | **238.3x** |
| `adversarial_and_emulator_parity/spanner_instances_list_default_table_exact` | `gcloud spanner instances list` | EXACT (1 req) | EXACT | 614.85 | 6.48 | **94.9x** |
| `adversarial_and_emulator_parity/spanner_databases_list_default_table_exact` | `gcloud spanner databases list --instance=prod-spanner` | EXACT (1 req) | EXACT | 618.72 | 7.06 | **87.7x** |
| `adversarial_and_emulator_parity/beta_compute_zones_list_api_version_exact` | `gcloud beta compute zones list --limit=2 --format=json` | EXACT (1 req) | EXACT | 867.49 | 6.76 | **128.3x** |
| `adversarial_and_emulator_parity/iam_roles_list_project_flag_exact` | `gcloud iam roles list --project=demo-proj --format=json` | EXACT (1 req) | EXACT | 598.74 | 6.68 | **89.6x** |
| `adversarial_and_emulator_parity/storage_buckets_list_display_schema_json` | `gcloud storage buckets list --format=json` | EXACT (1 req) | EXACT | 805.14 | 6.69 | **120.3x** |
| `adversarial_and_emulator_parity/storage_buckets_describe_display_schema_json` | `gcloud storage buckets describe gs://demo-bucket-1 --format=json` | EXACT (1 req) | EXACT | 794.95 | 6.46 | **123.0x** |
| `round3_adversarial_parity/format_config_ini_exact` | `gcloud projects list --limit=1 --format=config(projectId,name)` | EXACT (1 req) | EXACT | 573.46 | 6.85 | **83.7x** |
| `round3_adversarial_parity/format_value_terminator_exact` | `gcloud projects list --limit=2 --format=value[terminator=','](projectId)` | EXACT (1 req) | EXACT | 602.84 | 6.99 | **86.2x** |
| `round3_adversarial_parity/format_table_no_pad_exact` | `gcloud projects list --limit=2 --format=table[no-pad](projectId,name)` | EXACT (1 req) | EXACT | 604.07 | 6.84 | **88.3x** |
| `round3_adversarial_parity/format_table_space_before_proj_exact` | `gcloud projects list --limit=2 --format=table[no-heading] (projectId,name)` | EXACT (1 req) | EXACT | 632.04 | 6.51 | **97.1x** |
| `round3_adversarial_parity/format_json_with_transform_exact` | `gcloud projects list --limit=1 --format=json(projectId.upper())` | EXACT (1 req) | EXACT | 581.04 | 6.98 | **83.3x** |
| `round3_adversarial_parity/format_yesno_positional_exact` | `gcloud services list --limit=2 --format=value(config.name.yesno('Y','N'))` | EXACT (1 req) | EXACT | 567.24 | 6.85 | **82.8x** |
| `round3_adversarial_parity/format_slice_string_chars_exact` | `gcloud projects list --limit=1 --format=value(projectId.slice(0:4))` | EXACT (1 req) | EXACT | 602.27 | 6.83 | **88.2x** |
| `round3_adversarial_parity/format_slice_negative_index_exact` | `gcloud projects list --limit=1 --format=value(projectId.slice(-4:))` | EXACT (1 req) | EXACT | 588.27 | 6.64 | **88.6x** |
| `round3_adversarial_parity/format_bare_table_empty_proj_exit_1` | `gcloud projects list --limit=1 --format=table` | local | EXACT | 512.71 | 1.98 | **259.6x** |
| `round3_adversarial_parity/format_bare_csv_empty_proj_exit_1` | `gcloud projects list --limit=1 --format=csv` | local | EXACT | 517.82 | 2.02 | **256.3x** |
| `round3_adversarial_parity/format_bare_value_empty_proj_exit_1` | `gcloud projects list --limit=1 --format=value` | local | EXACT | 529.16 | 1.95 | **271.1x** |
| `round3_adversarial_parity/filter_mixed_and_or_unparenthesized_exit_1` | `gcloud services list --filter=config.name=a AND config.name=b OR config.name=c` | local | EXACT | 504.35 | 1.89 | **266.4x** |
| `round3_adversarial_parity/filter_double_equals_exit_1` | `gcloud services list --filter=config.name==compute.googleapis.com` | local | EXACT | 502.66 | 2.09 | **240.5x** |
| `round3_adversarial_parity/filter_not_equal_in_list_exit_1` | `gcloud services list --filter=config.name!=(compute.googleapis.com,iam.googleapis.com)` | local | EXACT | 498.98 | 1.83 | **273.3x** |
| `round3_adversarial_parity/filter_invalid_regex_exit_1` | `gcloud services list --filter=config.name~[invalid` | local | EXACT | 491.50 | 1.94 | **253.4x** |
| `round3_adversarial_parity/filter_equals_no_wildcard_glob_exact` | `gcloud services list --filter=config.name=comp* --format=value(config.name)` | EXACT (1 req) | EXACT | 545.85 | 6.78 | **80.6x** |
| `round3_adversarial_parity/unknown_command_help_flag_exit_2` | `gcloud definitely-not-a-command --help` | local | EXACT | 966.65 | 2.19 | **442.4x** |
| `round3_adversarial_parity/unknown_command_short_help_exit_2` | `gcloud definitely-not-a-command -h` | local | EXACT | 984.70 | 1.99 | **494.1x** |
| `round3_adversarial_parity/unknown_topic_exit_2` | `gcloud topic definitely-not-a-topic` | local | EXACT | 573.35 | 2.49 | **230.4x** |
| `round3_adversarial_parity/bare_beta_track_exit_2` | `gcloud beta` | local | EXACT | 926.01 | 2.39 | **386.8x** |
| `round3_adversarial_parity/missing_flag_value_before_next_flag_exit_2` | `gcloud projects list --project --format=json` | local | EXACT | 444.68 | 1.46 | **304.8x** |
| `round3_adversarial_parity/config_set_none_configuration_exit_1` | `gcloud config set core/project demo-proj --configuration=NONE` | local | EXACT | 540.68 | 2.17 | **249.0x** |
| `round3_adversarial_parity/config_list_page_size_rejected_exit_2` | `gcloud config list --page-size=5` | local | EXACT | 494.89 | 1.91 | **259.5x** |
| `round3_adversarial_parity/auth_list_uri_rejected_exit_2` | `gcloud auth list --uri` | local | EXACT | 624.52 | 10.86 | **57.5x** |
| `round3_adversarial_parity/auth_list_filter_account_exact` | `gcloud auth list --filter-account=nonexistent@example.com --format=json` | local | EXACT | 3403.41 | 12.57 | **270.8x** |
| `round3_adversarial_parity/topic_configurations_bullets_exact` | `gcloud topic configurations` | local | EXACT | 8956.98 | 19.32 | **463.7x** |
| `round3_adversarial_parity/help_config_set_bullets_exact` | `gcloud help config set` | local | EXACT | 8819.96 | 20.36 | **433.2x** |
| `round3_adversarial_parity/projects_list_client_side_number_filter_exact` | `gcloud projects list --filter=projectNumber>200000000000 --format=value(projectId)` | EXACT (1 req) | EXACT | 3836.31 | 35.04 | **109.5x** |
| `round3_adversarial_parity/edge_cache_removed_location_flag_rejected_exit_2` | `gcloud edge-cache keysets list --location=us-central1 --format=json` | local | EXACT | 1765.31 | 3.49 | **506.3x** |
| `round3_adversarial_parity/edge_cache_keysets_list_global_wire_exact` | `gcloud edge-cache keysets list --format=json` | EXACT (1 req) | EXACT | 588.02 | 7.40 | **79.5x** |
| `round3_adversarial_parity/pubsub_lite_operations_list_regional_and_project_num_wire_exact` | `gcloud pubsub lite-operations list --location=us-central1 --format=json` | EXACT (2 req) | EXACT | 577.32 | 11.24 | **51.3x** |
| `round3_adversarial_parity/beyondcorp_operations_list_missing_location_exit_2` | `gcloud beyondcorp operations list --format=json` | local | EXACT | 427.24 | 2.41 | **177.1x** |
| `round3_adversarial_parity/pam_entitlements_list_missing_location_exit_2` | `gcloud pam entitlements list --format=json` | local | EXACT | 481.01 | 2.95 | **162.9x** |
| `round3_adversarial_parity/iam_sa_keys_list_managed_by_user_exact` | `gcloud iam service-accounts keys list --iam-account=runner@demo-proj.iam.gserviceaccount.com --managed-by=user --format=json` | EXACT (1 req) | EXACT | 558.47 | 6.21 | **90.0x** |
| `round3_adversarial_parity/iam_sa_keys_delete_exact` | `gcloud iam service-accounts keys delete abcdef1234567890 --iam-account=runner@demo-proj.iam.gserviceaccount.com --quiet` | EXACT (1 req) | EXACT | 513.82 | 6.62 | **77.6x** |
| `round3_adversarial_parity/projects_add_iam_policy_binding_with_condition_exact` | `gcloud projects add-iam-policy-binding demo-proj --member=serviceAccount:runner@demo-proj.iam.gserviceaccount.com --role=roles/logging.viewer --condition=expression=request.time < timestamp("2027-01-01T00:00:00Z"),title=parity-temp-cond --format=json` | EXACT (2 req) | EXACT | 652.05 | 10.47 | **62.3x** |
| `round3_adversarial_parity/projects_add_iam_policy_binding_basic_role_condition_rejected_exact` | `gcloud projects add-iam-policy-binding demo-proj --member=serviceAccount:runner@demo-proj.iam.gserviceaccount.com --role=roles/viewer --condition=expression=request.time < timestamp("2027-01-01T00:00:00Z"),title=parity-temp-cond` | local | EXACT | 484.94 | 2.12 | **229.3x** |
| `round3_adversarial_parity/projects_remove_iam_policy_binding_exact` | `gcloud projects remove-iam-policy-binding demo-proj --member=user:admin@example.com --role=roles/owner --format=json` | EXACT (2 req) | EXACT | 651.22 | 9.46 | **68.9x** |
| `round3_adversarial_parity/format_unquoted_value_terminator_comma_exit_1` | `gcloud config list --format=value[terminator=,](core.project)` | local | EXACT | 491.42 | 1.81 | **270.9x** |
| `round3_adversarial_parity/dataflow_jobs_list_no_region_warning_exact` | `gcloud dataflow jobs list --format=json` | EXACT (1 req) | EXACT | 558.29 | 6.44 | **86.6x** |
| `round4_adversarial_parity/format_list_two_columns_multiline` | `gcloud config list --format=list(core.project,compute.region)` | local | EXACT | 488.22 | 1.99 | **245.8x** |
| `round4_adversarial_parity/format_text_config_leaf_keys` | `gcloud config list --format=text(core.project,compute.region)` | local | EXACT | 484.50 | 2.02 | **239.3x** |
| `round4_adversarial_parity/format_flattened_config_leaf_keys` | `gcloud config list --format=flattened(core.project,compute.region)` | local | EXACT | 486.56 | 1.87 | **259.9x** |
| `round4_adversarial_parity/format_text_custom_label` | `gcloud config list --format=text(core.project:label=my_proj,compute.region)` | local | EXACT | 500.45 | 1.91 | **261.9x** |
| `round4_adversarial_parity/format_object_python_repr` | `gcloud config list core/project --format=object` | local | EXACT | 451.73 | 3.17 | **142.7x** |
| `round4_adversarial_parity/projection_firstof_chained_upper` | `gcloud config list --format=value(firstof(core.missing, compute.zone).upper())` | local | EXACT | 482.34 | 2.10 | **229.8x** |
| `round4_adversarial_parity/config_list_bare_section_without_slash_exit_1` | `gcloud config list compute` | local | EXACT | 429.89 | 2.04 | **210.2x** |
| `round4_adversarial_parity/info_basic_operating_system_json` | `gcloud info --format=json(basic.operating_system)` | local | EXACT | 494.51 | 2.16 | **228.5x** |
| `round4_adversarial_parity/config_list_empty_format_uses_default` | `gcloud config list --format=` | local | EXACT | 520.48 | 2.00 | **259.9x** |
| `round4_adversarial_parity/filter_grouped_leading_dash_not` | `gcloud projects list --filter=(-name~^Beta) --format=value(projectId)` | EXACT (1 req) | EXACT | 585.94 | 6.87 | **85.3x** |
| `round4_adversarial_parity/format_disable_with_projection` | `gcloud config list --format=disable(core.project)` | local | EXACT | 508.18 | 2.21 | **230.4x** |
| `round4_adversarial_parity/config_list_with_quiet_flag` | `gcloud config list --quiet` | local | EXACT | 518.81 | 2.06 | **252.0x** |
| `round4_adversarial_parity/version_with_extra_flag_matches_python` | `gcloud --version --not-a-real-flag` | local | EXACT | 486.23 | 1.94 | **250.1x** |
| `round4_adversarial_parity/bare_topic_exit_2` | `gcloud topic` | local | EXACT | 482.82 | 4.39 | **110.0x** |
| `round4_adversarial_parity/projects_describe_positional_help` | `gcloud projects describe demo-proj --help` | local | EXACT | 487.54 | 2.54 | **192.3x** |
| `round4_adversarial_parity/projects_list_repeated_sort_by_last_wins` | `gcloud projects list --sort-by=projectId --sort-by=~projectId --format=value(projectId)` | EXACT (1 req) | EXACT | 573.51 | 6.63 | **86.5x** |
| `round4_adversarial_parity/filter_quoted_double_equals_valid` | `gcloud projects list --filter=name="a==b" --format=value(projectId)` | EXACT (1 req) | EXACT | 547.41 | 6.43 | **85.1x** |
| `round4_adversarial_parity/filter_empty_parens_noop` | `gcloud projects list --filter=()` | EXACT (1 req) | EXACT | 565.98 | 6.77 | **83.6x** |
| `round4_adversarial_parity/filter_dangling_or_exit_1` | `gcloud projects list --filter=projectId=demo-proj OR` | local | EXACT | 443.67 | 1.94 | **229.2x** |
| `round5_adversarial_parity/config_set_core_http_timeout` | `gcloud config set core/http_timeout 120` | local | EXACT | 499.78 | 2.92 | **171.0x** |
| `round5_adversarial_parity/config_list_unknown_section_exit_1` | `gcloud config list bogus/` | local | EXACT | 443.55 | 2.09 | **211.8x** |
| `round5_adversarial_parity/beta_version_rejected_exit_2` | `gcloud beta --version` | local | EXACT | 388.05 | 1.51 | **257.3x** |
| `round5_adversarial_parity/alpha_version_invalid_choice_exit_2` | `gcloud alpha version` | local | EXACT | 846.23 | 1.69 | **501.9x** |
| `round5_adversarial_parity/project_short_flag_value_rejected_exit_2` | `gcloud --project -h version` | local | EXACT | 818.69 | 1.39 | **587.7x** |
| `round5_adversarial_parity/format_slice_single_index` | `gcloud projects list --limit=1 --format=value(projectId.slice(1))` | EXACT (1 req) | EXACT | 547.71 | 6.31 | **86.8x** |
| `round5_adversarial_parity/format_default_modifier_box` | `gcloud projects list --limit=1 --format=[box]` | EXACT (1 req) | EXACT | 564.18 | 6.49 | **87.0x** |
| `round5_adversarial_parity/format_flattened_nested_object` | `gcloud config list --format=flattened(core)` | local | EXACT | 495.66 | 1.95 | **254.4x** |
| `round5_adversarial_parity/format_config_export` | `gcloud config list --format=config[export]` | local | EXACT | 500.00 | 2.02 | **247.3x** |
| `round5_adversarial_parity/version_empty_format_default` | `gcloud version --format=` | local | EXACT | 487.65 | 1.84 | **264.5x** |
| `round5_adversarial_parity/filter_utf8_unquoted_non_ascii` | `gcloud config configurations list --filter=name=café --format=json` | local | EXACT | 504.74 | 2.15 | **234.2x** |
| `round5_adversarial_parity/filter_adjacent_trailing_equals_term` | `gcloud config configurations list --filter=name!=foo= name=default --format=value(name)` | local | EXACT | 509.87 | 2.11 | **241.2x** |
| `round5_adversarial_parity/filter_escaped_quote_double_equals` | `gcloud config configurations list --filter=name="a\"==b" --format=json` | local | EXACT | 514.21 | 2.19 | **234.6x** |
| `round5_adversarial_parity/filter_lt_list_rejected_exit_1` | `gcloud projects list --filter=projectId<(1)` | local | EXACT | 460.35 | 1.90 | **242.2x** |
| `round5_adversarial_parity/filter_empty_in_list_matches_zero` | `gcloud projects list --filter=projectId=() --format=json` | EXACT (1 req) | EXACT | 572.49 | 6.53 | **87.7x** |
| `round5_adversarial_parity/firstof_method_chained` | `gcloud config list --format=value(core.firstof(missing, project))` | local | EXACT | 504.77 | 1.93 | **262.2x** |
| `round5_adversarial_parity/meridian_ga_rejected_exit_2` | `gcloud meridian` | local | EXACT | 931.70 | 2.53 | **368.0x** |
| `round5_adversarial_parity/compute_machine_types_memory_gb` | `gcloud compute machine-types list --zones=us-central1-a` | EXACT (1 req) | EXACT | 808.03 | 5.92 | **136.4x** |
| `round6_adversarial_parity/config_set_storage_check_hashes_never` | `gcloud config set storage/check_hashes never` | local | EXACT | 520.52 | 2.89 | **180.0x** |
| `round6_adversarial_parity/config_list_api_endpoint_overrides_unset` | `gcloud config list api_endpoint_overrides/compute` | local | EXACT | 524.98 | 2.45 | **214.5x** |
| `round6_adversarial_parity/config_list_format_bracket_export` | `gcloud config list --format=[export]` | local | EXACT | 510.13 | 1.90 | **267.9x** |
| `round6_adversarial_parity/config_list_format_paren_projection` | `gcloud config list --format=(core.project)` | local | EXACT | 512.89 | 2.01 | **254.7x** |
| `round6_adversarial_parity/projects_table_space_before_paren` | `gcloud projects list --limit=2 --format=table (projectId,name)` | EXACT (1 req) | EXACT | 564.83 | 6.54 | **86.4x** |
| `round6_adversarial_parity/projects_format_no_box_override` | `gcloud projects list --limit=2 --format=table[box,no-box](projectId,name)` | EXACT (1 req) | EXACT | 606.60 | 6.64 | **91.3x** |
| `round6_adversarial_parity/projects_format_title_override` | `gcloud projects list --limit=2 --format=table[box,title='Old',title='Custom'](projectId,name)` | EXACT (1 req) | EXACT | 567.39 | 6.70 | **84.7x** |
| `round6_adversarial_parity/config_configs_flattened_custom_sep` | `gcloud config configurations list --format=flattened[separator='=']` | local | EXACT | 520.76 | 2.21 | **235.9x** |
| `round6_adversarial_parity/alpha_version_help_rejected_exit_2` | `gcloud alpha version --help` | local | EXACT | 902.50 | 2.30 | **392.7x** |
| `round6_adversarial_parity/meridian_help_rejected_exit_2` | `gcloud meridian --help` | local | EXACT | 1045.40 | 2.59 | **403.5x** |
| `round6_adversarial_parity/beta_config_list_page_size_rejected_exit_2` | `gcloud beta config list --page-size=5` | local | EXACT | 467.99 | 1.79 | **260.9x** |
| `round6_adversarial_parity/topic_formats_unknown_flag_rejected_exit_2` | `gcloud topic formats --bogus` | local | EXACT | 420.42 | 2.57 | **163.5x** |
| `round6_adversarial_parity/filter_empty_lhs_rejected_exit_1` | `gcloud config configurations list --filter==foo` | local | EXACT | 465.95 | 1.99 | **234.6x** |
| `round6_adversarial_parity/filter_compound_empty_parens_rejected_exit_1` | `gcloud config configurations list --filter=name=default AND ()` | local | EXACT | 464.79 | 1.73 | **269.3x** |
| `round6_adversarial_parity/beta_ids_operations_list_track_isolated_exit_2` | `gcloud beta ids operations list` | local | EXACT | 408.13 | 2.55 | **160.3x** |
| `round7_adversarial_parity/config_list_format_default_is_yaml` | `gcloud config list --format=default` | local | EXACT | 510.58 | 4.01 | **127.3x** |
| `round7_adversarial_parity/config_configurations_list_format_default_is_yaml` | `gcloud config configurations list --format=default` | local | EXACT | 584.60 | 4.95 | **118.2x** |
| `round7_adversarial_parity/config_set_functions_gen2_bogus_rejected` | `gcloud config set functions/gen2 bogus` | local | EXACT | 532.59 | 2.25 | **236.2x** |
| `round7_adversarial_parity/config_set_functions_gen2_true` | `gcloud config set functions/gen2 true` | local | EXACT | 515.13 | 2.85 | **180.9x** |
| `round7_adversarial_parity/config_configurations_activate_none` | `gcloud config configurations activate NONE` | local | EXACT | 538.31 | 1.83 | **293.8x** |
| `round7_adversarial_parity/beta_managed_kafka_alpha_only_help_rejected_exit_2` | `gcloud beta managed-kafka schema-registries subjects describe --help` | local | EXACT | 502.20 | 2.40 | **209.0x** |
| `round7_adversarial_parity/beta_ids_operations_list_help_rejected_exit_2` | `gcloud beta ids operations list --help` | local | EXACT | 399.92 | 2.23 | **179.3x** |
| `round7_adversarial_parity/beta_bogus_help_rejected_exit_2` | `gcloud beta bogus --help` | local | EXACT | 958.04 | 1.98 | **483.1x** |
| `round7_adversarial_parity/filter_bare_eq_parens_rejected_exit_1` | `gcloud config configurations list --filter==()` | local | EXACT | 454.68 | 1.83 | **247.8x** |
| `round7_adversarial_parity/filter_spaced_eq_literal_rhs_valid` | `gcloud config configurations list --filter=name = = default` | local | EXACT | 487.46 | 2.08 | **234.2x** |
| `round7_adversarial_parity/filter_spaced_bang_eq_rejected_exit_1` | `gcloud config configurations list --filter=name ! = default` | local | EXACT | 456.67 | 1.86 | **245.7x** |
| `round7_adversarial_parity/config_configurations_flattened_nopad_sep_projected` | `gcloud config configurations list --format=flattened[no-pad,separator='='](name)` | local | EXACT | 492.26 | 2.15 | **228.5x** |
| `round7_adversarial_parity/config_list_export_then_no_export` | `gcloud config list --format=config[export,no-export]` | local | EXACT | 536.83 | 1.98 | **270.9x** |
| `round7_adversarial_parity/config_list_export_then_unset` | `gcloud config list --format=config[export,unset]` | local | EXACT | 535.78 | 2.06 | **259.7x** |
| `round7_adversarial_parity/projects_list_uri_with_empty_format` | `gcloud projects list --limit=2 --uri --format=` | EXACT (1 req) | EXACT | 556.02 | 6.67 | **83.4x** |
