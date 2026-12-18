# gcloud-rs Byte-for-Byte Parity & Benchmark Report

- **Upstream Google Cloud SDK**: `594.0.0` (`python/3.14.10`)
- **Parity Pass Rate**: **221/221** (100.0%)
- **Wire Byte-for-Byte Exact**: **158/158**
- **Speedup vs Python gcloud**: **median 110.5x** (mean 143.2x, max 593.8x; median Python `506.50ms` vs Rust `4.92ms`)

| Suite / Case | Command | Wire Parity | Output Parity | Python (ms) | Rust (ms) | Speedup |
|---|---|---|---|---:|---:|---:|
| `config/set_project` | `gcloud config set project demo-proj` | local | EXACT | 463.87 | 1.21 | **383.0x** |
| `config/get_value_project` | `gcloud config get-value project` | local | EXACT | 407.17 | 3.06 | **133.2x** |
| `config/get_project` | `gcloud config get core/project` | local | EXACT | 418.82 | 2.26 | **185.2x** |
| `config/get_value_unset` | `gcloud config get-value compute/zone` | local | EXACT | 412.91 | 1.55 | **267.1x** |
| `config/unset_project` | `gcloud config unset project` | local | EXACT | 420.50 | 2.79 | **150.7x** |
| `config/list_properties` | `gcloud config list` | local | EXACT | 471.27 | 1.56 | **301.1x** |
| `config/list_properties_json` | `gcloud config list --format=json` | local | EXACT | 458.52 | 1.45 | **316.2x** |
| `config/configurations_list` | `gcloud config configurations list` | local | EXACT | 443.42 | 2.93 | **151.3x** |
| `config/configurations_create` | `gcloud config configurations create staging` | local | EXACT | 466.09 | 1.59 | **293.3x** |
| `config/configurations_create_no_activate` | `gcloud config configurations create staging --no-activate` | local | EXACT | 448.53 | 1.74 | **258.4x** |
| `auth/print_access_token_from_file` | `gcloud auth print-access-token` | local | EXACT | 464.52 | 2.73 | **170.3x** |
| `auth/auth_list_empty` | `gcloud auth list` | local | EXACT | 428.45 | 2.35 | **182.3x** |
| `projects/list_default_table` | `gcloud projects list` | EXACT (1 req) | EXACT | 503.04 | 4.55 | **110.4x** |
| `projects/list_json` | `gcloud projects list --format=json` | EXACT (1 req) | EXACT | 501.87 | 4.83 | **103.9x** |
| `projects/list_value_projection` | `gcloud projects list --format=value(projectId,projectNumber)` | EXACT (1 req) | EXACT | 506.11 | 5.34 | **94.7x** |
| `projects/list_filter` | `gcloud projects list --filter=projectId=demo-proj` | EXACT (1 req) | EXACT | 494.74 | 4.27 | **116.0x** |
| `projects/list_sort_and_limit` | `gcloud projects list --sort-by=~projectId --limit=2` | EXACT (1 req) | EXACT | 495.90 | 4.08 | **121.5x** |
| `projects/list_paginated` | `gcloud projects list --page-size=2` | EXACT (1 req) | EXACT | 496.09 | 5.31 | **93.4x** |
| `projects/describe_project` | `gcloud projects describe demo-proj` | EXACT (1 req) | EXACT | 536.47 | 7.32 | **73.3x** |
| `projects/describe_project_json` | `gcloud projects describe demo-proj --format=json` | EXACT (1 req) | EXACT | 604.62 | 4.49 | **134.7x** |
| `projects/get_iam_policy` | `gcloud projects get-iam-policy demo-proj` | EXACT (1 req) | EXACT | 583.91 | 6.66 | **87.7x** |
| `projects/organizations_list` | `gcloud organizations list` | EXACT (1 req) | EXACT | 577.50 | 5.06 | **114.1x** |
| `projects/organizations_describe` | `gcloud organizations describe 111222333444` | EXACT (1 req) | EXACT | 555.80 | 8.06 | **68.9x** |
| `projects/folders_list` | `gcloud resource-manager folders list --organization=111222333444` | EXACT (1 req) | EXACT | 532.62 | 5.71 | **93.2x** |
| `projects/folders_describe` | `gcloud resource-manager folders describe 444555666` | EXACT (1 req) | EXACT | 529.69 | 7.27 | **72.9x** |
| `compute/instances_list` | `gcloud compute instances list` | EXACT (1 req) | EXACT | 796.71 | 6.32 | **126.0x** |
| `compute/instances_list_zonal` | `gcloud compute instances list --zones=us-central1-a` | EXACT (1 req) | EXACT | 763.28 | 4.98 | **153.3x** |
| `compute/instances_describe` | `gcloud compute instances describe web-1 --zone=us-central1-a` | EXACT (1 req) | EXACT | 786.03 | 6.77 | **116.0x** |
| `compute/zones_list` | `gcloud compute zones list` | EXACT (1 req) | EXACT | 803.52 | 5.21 | **154.3x** |
| `compute/zones_describe` | `gcloud compute zones describe us-central1-a` | EXACT (1 req) | EXACT | 764.99 | 7.66 | **99.9x** |
| `compute/regions_list` | `gcloud compute regions list` | EXACT (1 req) | EXACT | 797.99 | 5.44 | **146.7x** |
| `compute/networks_list` | `gcloud compute networks list` | EXACT (1 req) | EXACT | 852.61 | 5.65 | **151.0x** |
| `compute/networks_describe` | `gcloud compute networks describe default` | EXACT (1 req) | EXACT | 853.08 | 9.93 | **85.9x** |
| `compute/firewall_rules_describe` | `gcloud compute firewall-rules describe default-allow-ssh` | EXACT (1 req) | EXACT | 761.47 | 8.96 | **85.0x** |
| `compute/project_info_describe` | `gcloud compute project-info describe` | EXACT (1 req) | EXACT | 802.66 | 6.03 | **133.1x** |
| `iam_services_billing/iam_sa_list` | `gcloud iam service-accounts list` | EXACT (1 req) | EXACT | 547.38 | 6.67 | **82.1x** |
| `iam_services_billing/iam_sa_describe` | `gcloud iam service-accounts describe runner@demo-proj.iam.gserviceaccount.com` | EXACT (1 req) | EXACT | 534.09 | 6.42 | **83.2x** |
| `iam_services_billing/iam_sa_keys_list` | `gcloud iam service-accounts keys list --iam-account=runner@demo-proj.iam.gserviceaccount.com` | EXACT (1 req) | EXACT | 521.70 | 5.45 | **95.8x** |
| `iam_services_billing/iam_roles_describe` | `gcloud iam roles describe roles/viewer` | EXACT (1 req) | EXACT | 541.09 | 6.22 | **87.0x** |
| `iam_services_billing/services_list` | `gcloud services list` | EXACT (1 req) | EXACT | 546.77 | 5.05 | **108.3x** |
| `iam_services_billing/billing_accounts_list` | `gcloud billing accounts list` | EXACT (1 req) | EXACT | 544.48 | 5.26 | **103.5x** |
| `iam_services_billing/billing_accounts_describe` | `gcloud billing accounts describe 012345-6789AB-CDEF01` | EXACT (1 req) | EXACT | 553.94 | 7.13 | **77.7x** |
| `iam_services_billing/billing_projects_describe` | `gcloud billing projects describe demo-proj` | EXACT (1 req) | EXACT | 523.34 | 7.87 | **66.5x** |
| `cloud_services/pubsub_topics_list` | `gcloud pubsub topics list` | EXACT (1 req) | EXACT | 570.41 | 9.00 | **63.4x** |
| `cloud_services/pubsub_topics_describe` | `gcloud pubsub topics describe events` | EXACT (1 req) | EXACT | 522.75 | 6.89 | **75.8x** |
| `cloud_services/pubsub_subscriptions_list` | `gcloud pubsub subscriptions list` | EXACT (1 req) | EXACT | 558.76 | 8.42 | **66.4x** |
| `cloud_services/secrets_list` | `gcloud secrets list` | EXACT (1 req) | EXACT | 532.46 | 4.82 | **110.5x** |
| `cloud_services/secrets_describe` | `gcloud secrets describe db-password` | EXACT (1 req) | EXACT | 554.60 | 8.05 | **68.9x** |
| `cloud_services/secrets_versions_list` | `gcloud secrets versions list db-password` | EXACT (1 req) | EXACT | 566.41 | 4.87 | **116.4x** |
| `cloud_services/secrets_versions_access` | `gcloud secrets versions access 1 --secret=db-password` | EXACT (1 req) | EXACT | 534.31 | 5.13 | **104.2x** |
| `cloud_services/dns_zones_list` | `gcloud dns managed-zones list` | EXACT (1 req) | EXACT | 500.44 | 6.59 | **75.9x** |
| `cloud_services/dns_zones_describe` | `gcloud dns managed-zones describe example-zone` | EXACT (1 req) | EXACT | 476.20 | 6.67 | **71.4x** |
| `cloud_services/kms_keyrings_list` | `gcloud kms keyrings list --location=global` | EXACT (1 req) | EXACT | 514.95 | 5.33 | **96.5x** |
| `cloud_services/kms_keys_list` | `gcloud kms keys list --location=global --keyring=prod-ring` | EXACT (1 req) | EXACT | 537.34 | 4.83 | **111.2x** |
| `cloud_services/sql_instances_list` | `gcloud sql instances list` | EXACT (1 req) | EXACT | 546.67 | 5.92 | **92.3x** |
| `cloud_services/sql_instances_describe` | `gcloud sql instances describe prod-pg` | EXACT (1 req) | EXACT | 544.46 | 7.62 | **71.5x** |
| `cloud_services/sql_databases_list` | `gcloud sql databases list --instance=prod-pg` | EXACT (1 req) | EXACT | 534.22 | 5.34 | **99.9x** |
| `cloud_services/artifacts_repos_list` | `gcloud artifacts repositories list --location=us-central1` | EXACT (1 req) | EXACT | 626.30 | 4.80 | **130.5x** |
| `cloud_services/builds_list` | `gcloud builds list` | EXACT (1 req) | EXACT | 602.90 | 4.37 | **138.1x** |
| `cloud_services/builds_describe` | `gcloud builds describe b-1001` | EXACT (1 req) | EXACT | 590.79 | 6.03 | **98.0x** |
| `cloud_services/container_clusters_list` | `gcloud container clusters list` | EXACT (1 req) | EXACT | 718.34 | 5.63 | **127.6x** |
| `cloud_services/container_clusters_describe` | `gcloud container clusters describe prod-cluster --region=us-central1` | EXACT (1 req) | EXACT | 729.62 | 5.72 | **127.5x** |
| `cloud_services/logging_logs_list` | `gcloud logging logs list` | EXACT (1 req) | EXACT | 491.00 | 5.16 | **95.1x** |
| `cloud_services/logging_sinks_list` | `gcloud logging sinks list` | EXACT (1 req) | EXACT | 515.83 | 5.69 | **90.7x** |
| `mutations_formats_errors/format_csv` | `gcloud projects list --format=csv(projectId,name)` | EXACT (1 req) | EXACT | 484.42 | 6.79 | **71.4x** |
| `mutations_formats_errors/format_yaml` | `gcloud projects list --format=yaml` | EXACT (1 req) | EXACT | 507.01 | 8.00 | **63.4x** |
| `mutations_formats_errors/format_none` | `gcloud projects list --format=none` | EXACT (1 req) | EXACT | 512.91 | 6.76 | **75.9x** |
| `mutations_formats_errors/compute_zones_uri` | `gcloud compute zones list --uri` | EXACT (1 req) | EXACT | 742.73 | 6.17 | **120.3x** |
| `mutations_formats_errors/compute_instances_filter_running` | `gcloud compute instances list --filter=status=RUNNING` | EXACT (1 req) | EXACT | 682.20 | 5.94 | **114.8x** |
| `mutations_formats_errors/compute_networks_json` | `gcloud compute networks list --format=json` | EXACT (1 req) | EXACT | 797.34 | 5.04 | **158.3x** |
| `mutations_formats_errors/pubsub_topics_create` | `gcloud pubsub topics create new-topic` | EXACT (1 req) | EXACT | 585.39 | 5.84 | **100.3x** |
| `mutations_formats_errors/pubsub_topics_delete` | `gcloud pubsub topics delete events` | EXACT (1 req) | EXACT | 517.23 | 4.61 | **112.2x** |
| `mutations_formats_errors/pubsub_topics_publish` | `gcloud pubsub topics publish events --message=hello-rust` | EXACT (1 req) | EXACT | 553.35 | 6.09 | **90.9x** |
| `mutations_formats_errors/iam_sa_create` | `gcloud iam service-accounts create ci-bot --display-name=CI Bot` | EXACT (1 req) | EXACT | 508.13 | 4.82 | **105.5x** |
| `mutations_formats_errors/iam_sa_delete` | `gcloud iam service-accounts delete runner@demo-proj.iam.gserviceaccount.com --quiet` | EXACT (1 req) | EXACT | 502.76 | 6.50 | **77.4x** |
| `mutations_formats_errors/projects_delete_quiet` | `gcloud projects delete beta-proj --quiet` | EXACT (1 req) | EXACT | 527.44 | 5.95 | **88.6x** |
| `mutations_formats_errors/projects_undelete` | `gcloud projects undelete demo-proj` | EXACT (1 req) | EXACT | 555.21 | 6.21 | **89.4x** |
| `mutations_formats_errors/error_404_project_not_found` | `gcloud projects describe does-not-exist-proj` | EXACT (1 req) | EXACT | 457.26 | 4.82 | **94.9x** |
| `declarative_yaml/workflows_list_declarative` | `gcloud workflows list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 501.83 | 6.70 | **74.9x** |
| `declarative_yaml/workflows_describe_declarative` | `gcloud workflows describe my-wf --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 508.60 | 5.24 | **97.2x** |
| `declarative_yaml/active_directory_domains_list_declarative` | `gcloud active-directory domains list --format=json` | EXACT (1 req) | EXACT | 485.75 | 7.20 | **67.5x** |
| `data_services/spanner_instances_list` | `gcloud spanner instances list --format=json` | EXACT (1 req) | EXACT | 522.05 | 4.75 | **110.0x** |
| `data_services/spanner_instances_describe` | `gcloud spanner instances describe prod-spanner` | EXACT (1 req) | EXACT | 522.27 | 6.11 | **85.4x** |
| `data_services/spanner_databases_list` | `gcloud spanner databases list --instance=prod-spanner --format=json` | EXACT (1 req) | EXACT | 531.62 | 6.74 | **78.8x** |
| `data_services/spanner_databases_describe` | `gcloud spanner databases describe orders --instance=prod-spanner` | EXACT (1 req) | EXACT | 506.88 | 7.23 | **70.1x** |
| `data_services/bigtable_instances_list` | `gcloud bigtable instances list --format=json` | EXACT (1 req) | EXACT | 490.13 | 4.95 | **99.0x** |
| `data_services/bigtable_instances_describe` | `gcloud bigtable instances describe bt-prod` | EXACT (1 req) | EXACT | 493.19 | 6.38 | **77.3x** |
| `data_services/bigtable_clusters_list` | `gcloud bigtable clusters list --format=json` | EXACT (1 req) | EXACT | 531.74 | 4.77 | **111.5x** |
| `data_services/firestore_databases_list` | `gcloud firestore databases list --format=json` | EXACT (1 req) | EXACT | 488.86 | 4.80 | **101.8x** |
| `data_services/firestore_databases_describe` | `gcloud firestore databases describe --database=(default)` | EXACT (1 req) | EXACT | 489.76 | 5.84 | **83.9x** |
| `data_services/alloydb_clusters_list` | `gcloud alloydb clusters list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 497.18 | 6.08 | **81.8x** |
| `data_services/alloydb_clusters_describe` | `gcloud alloydb clusters describe alloy-1 --region=us-central1` | EXACT (1 req) | EXACT | 503.53 | 7.90 | **63.7x** |
| `data_services/dataproc_clusters_list` | `gcloud dataproc clusters list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 552.25 | 5.19 | **106.4x** |
| `data_services/dataproc_clusters_describe` | `gcloud dataproc clusters describe spark-1 --region=us-central1` | EXACT (1 req) | EXACT | 518.60 | 6.12 | **84.7x** |
| `data_services/composer_environments_list` | `gcloud composer environments list --locations=us-central1 --format=json` | EXACT (1 req) | EXACT | 547.29 | 3.88 | **140.9x** |
| `data_services/scheduler_jobs_list` | `gcloud scheduler jobs list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 538.52 | 7.03 | **76.6x** |
| `data_services/scheduler_jobs_describe` | `gcloud scheduler jobs describe daily-backup --location=us-central1` | EXACT (1 req) | EXACT | 524.93 | 5.20 | **100.9x** |
| `platform_ai_security/tasks_queues_list` | `gcloud tasks queues list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 545.16 | 4.55 | **119.8x** |
| `platform_ai_security/tasks_queues_describe` | `gcloud tasks queues describe email-queue --location=us-central1` | EXACT (1 req) | EXACT | 560.33 | 6.30 | **89.0x** |
| `platform_ai_security/monitoring_policies_list` | `gcloud monitoring policies list --format=json` | EXACT (1 req) | EXACT | 507.66 | 4.54 | **111.7x** |
| `platform_ai_security/monitoring_channels_list_beta` | `gcloud beta monitoring channels list --format=json` | EXACT (1 req) | EXACT | 491.79 | 5.12 | **96.0x** |
| `platform_ai_security/deploy_pipelines_list` | `gcloud deploy delivery-pipelines list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 516.32 | 6.39 | **80.8x** |
| `platform_ai_security/eventarc_triggers_list` | `gcloud eventarc triggers list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 494.04 | 4.77 | **103.6x** |
| `platform_ai_security/redis_instances_list` | `gcloud redis instances list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 532.04 | 4.92 | **108.0x** |
| `platform_ai_security/redis_instances_describe` | `gcloud redis instances describe cache-1 --region=us-central1` | EXACT (1 req) | EXACT | 510.67 | 6.41 | **79.7x** |
| `platform_ai_security/memcache_instances_list` | `gcloud memcache instances list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 511.63 | 4.91 | **104.1x** |
| `platform_ai_security/filestore_instances_describe` | `gcloud filestore instances describe nfs-1 --zone=us-central1-a` | EXACT (1 req) | EXACT | 517.46 | 7.14 | **72.4x** |
| `platform_ai_security/app_describe` | `gcloud app describe` | EXACT (1 req) | EXACT | 532.58 | 6.51 | **81.8x** |
| `platform_ai_security/ai_custom_jobs_list` | `gcloud ai custom-jobs list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 612.55 | 5.22 | **117.3x** |
| `platform_ai_security/ai_models_list` | `gcloud ai models list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 590.84 | 4.53 | **130.4x** |
| `platform_ai_security/ai_endpoints_list` | `gcloud ai endpoints list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 590.45 | 6.62 | **89.1x** |
| `platform_ai_security/org_policies_list` | `gcloud org-policies list --project=demo-proj --format=json` | EXACT (1 req) | EXACT | 477.59 | 5.15 | **92.8x** |
| `platform_ai_security/privateca_pools_list` | `gcloud privateca pools list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 473.87 | 5.85 | **81.0x** |
| `platform_ai_security/api_gateway_apis_list` | `gcloud api-gateway apis list --format=json` | EXACT (1 req) | EXACT | 514.35 | 4.64 | **110.9x** |
| `storage_and_tracks/beta_projects_list` | `gcloud beta projects list` | EXACT (1 req) | EXACT | 511.41 | 4.28 | **119.5x** |
| `storage_and_tracks/alpha_projects_describe` | `gcloud alpha projects describe demo-proj` | EXACT (1 req) | EXACT | 477.97 | 6.70 | **71.3x** |
| `storage_and_tracks/beta_compute_zones_list` | `gcloud beta compute zones list` | EXACT (1 req) | EXACT | 774.39 | 5.25 | **147.6x** |
| `storage_and_tracks/container_clusters_get_credentials` | `gcloud container clusters get-credentials prod-cluster --region=us-central1` | EXACT (1 req) | EXACT | 717.39 | 6.37 | **112.6x** |
| `real_world_fidelity/iam_sa_list_proto3_json` | `gcloud iam service-accounts list --format=json` | EXACT (1 req) | EXACT | 491.67 | 5.04 | **97.6x** |
| `real_world_fidelity/iam_sa_list_proto3_table` | `gcloud iam service-accounts list` | EXACT (1 req) | EXACT | 506.13 | 4.27 | **118.4x** |
| `real_world_fidelity/logging_logs_list_json` | `gcloud logging logs list --format=json` | EXACT (1 req) | EXACT | 491.34 | 4.92 | **99.9x** |
| `real_world_fidelity/org_policies_list_missing_scope` | `gcloud org-policies list --format=json` | local | EXACT | 372.11 | 2.06 | **180.3x** |
| `real_world_fidelity/projects_describe_retry_429` | `gcloud projects describe flaky-429-proj --format=json` | EXACT (2 req) | EXACT | 1504.11 | 1005.50 | **1.5x** |
| `real_world_fidelity/projects_describe_retry_503` | `gcloud projects describe flaky-503-proj --format=json` | EXACT (2 req) | EXACT | 2088.46 | 1005.20 | **2.1x** |
| `real_world_fidelity/billing_project_describe_disabled` | `gcloud billing projects describe billing-disabled-proj --format=json` | EXACT (1 req) | EXACT | 500.97 | 6.06 | **82.6x** |
| `real_world_fidelity/kms_keyrings_billing_disabled_400` | `gcloud kms keyrings list --project=billing-disabled-proj --location=global --format=json` | EXACT (1 req) | EXACT | 495.32 | 5.58 | **88.7x** |
| `real_world_fidelity/alloydb_clusters_billing_disabled_403` | `gcloud alloydb clusters list --project=billing-disabled-proj --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 480.42 | 4.85 | **99.1x** |
| `pagination_auth_formats/services_list_paginated_2req_keepalive` | `gcloud services list --page-size=1 --format=json` | EXACT (2 req) | EXACT | 489.90 | 4.61 | **106.2x** |
| `pagination_auth_formats/services_list_paginated_early_limit` | `gcloud services list --page-size=1 --limit=1 --format=json` | EXACT (1 req) | EXACT | 493.24 | 4.66 | **105.8x** |
| `pagination_auth_formats/projects_list_paginated_all` | `gcloud projects list --page-size=2 --format=json` | EXACT (1 req) | EXACT | 496.56 | 4.73 | **105.0x** |
| `pagination_auth_formats/projects_list_paginated_early_limit` | `gcloud projects list --page-size=2 --limit=2 --format=json` | EXACT (1 req) | EXACT | 494.49 | 5.40 | **91.6x** |
| `pagination_auth_formats/pubsub_list_with_quota_project_header` | `gcloud pubsub topics list --format=json` | EXACT (1 req) | EXACT | 489.70 | 6.34 | **77.2x** |
| `pagination_auth_formats/format_value_multi_col` | `gcloud projects list --format=value(projectId,name)` | EXACT (1 req) | EXACT | 494.11 | 5.19 | **95.2x** |
| `pagination_auth_formats/format_csv_multi_col` | `gcloud projects list --format=csv(projectId,name)` | EXACT (1 req) | EXACT | 496.38 | 4.98 | **99.6x** |
| `pagination_auth_formats/format_list_bullet` | `gcloud projects list --format=list(projectId)` | EXACT (1 req) | EXACT | 498.29 | 5.56 | **89.6x** |
| `pagination_auth_formats/format_text_key_val` | `gcloud projects describe demo-proj --format=text(projectId,name)` | EXACT (1 req) | EXACT | 486.52 | 4.68 | **103.9x** |
| `pagination_auth_formats/format_flattened` | `gcloud projects describe demo-proj --format=flattened(projectId,name)` | EXACT (1 req) | EXACT | 494.69 | 4.84 | **102.1x** |
| `pagination_auth_formats/format_get_single` | `gcloud projects describe demo-proj --format=get(projectId)` | EXACT (1 req) | EXACT | 480.46 | 4.69 | **102.5x** |
| `pagination_auth_formats/sort_by_reverse_project_id` | `gcloud projects list --sort-by=~projectId --format=value(projectId)` | EXACT (1 req) | EXACT | 506.50 | 4.70 | **107.8x** |
| `pagination_auth_formats/filter_compound_or` | `gcloud projects list --filter=projectId=alpha-proj OR projectId=beta-proj --format=value(projectId)` | EXACT (1 req) | EXACT | 492.25 | 4.36 | **113.0x** |
| `pagination_auth_formats/compute_instances_flatten_nics` | `gcloud compute instances list --flatten=networkInterfaces[] --format=value(name,networkInterfaces.networkIP)` | EXACT (1 req) | EXACT | 748.35 | 4.93 | **151.6x** |
| `discrepancy_report_fixes/unrecognized_flag_rejected_exit_2` | `gcloud projects list --not-a-real-flag` | local | EXACT | 391.19 | 1.41 | **276.9x** |
| `discrepancy_report_fixes/compute_routers_list_aggregated` | `gcloud compute routers list --format=json` | EXACT (1 req) | EXACT | 685.51 | 4.87 | **140.7x** |
| `discrepancy_report_fixes/artifacts_repos_list_all_locations` | `gcloud artifacts repositories list --format=json` | EXACT (2 req) | EXACT | 626.20 | 9.37 | **66.9x** |
| `discrepancy_report_fixes/storage_ls_empty_project_exits_1` | `gcloud storage ls --project=empty-storage-proj` | EXACT (1 req) | EXACT | 658.15 | 7.01 | **93.9x** |
| `discrepancy_report_fixes/monitoring_channels_ga_rejected_exit_2` | `gcloud monitoring channels list --format=json` | local | EXACT | 348.19 | 2.24 | **155.6x** |
| `discrepancy_report_fixes/config_get_value_unknown_prop_exit_1` | `gcloud config get-value core/nonexistent_prop` | local | EXACT | 392.99 | 2.80 | **140.5x** |
| `discrepancy_report_fixes/projects_get_iam_policy_urlsafe_etag` | `gcloud projects get-iam-policy demo-proj --format=json` | EXACT (1 req) | EXACT | 541.41 | 4.45 | **121.6x** |
| `discrepancy_report_fixes/artifacts_locations_list_projected_json` | `gcloud artifacts locations list --format=json` | EXACT (1 req) | EXACT | 578.39 | 5.06 | **114.2x** |
| `discrepancy_report_fixes/compute_project_info_quota_floats` | `gcloud compute project-info describe --format=json` | EXACT (1 req) | EXACT | 684.01 | 4.67 | **146.4x** |
| `discrepancy_report_fixes/format_table_unicode_box` | `gcloud compute zones list --format=table[box](name,status)` | EXACT (1 req) | EXACT | 726.52 | 5.77 | **125.9x** |
| `discrepancy_report_fixes/format_flattened_bare_sorted_aligned` | `gcloud projects describe demo-proj --format=flattened` | EXACT (1 req) | EXACT | 493.29 | 4.71 | **104.7x** |
| `version_help_errors/version_flag_exact` | `gcloud --version` | local | EXACT | 424.68 | 1.39 | **304.9x** |
| `version_help_errors/version_cmd_exact` | `gcloud version` | local | EXACT | 417.33 | 1.90 | **219.5x** |
| `version_help_errors/version_json_exact` | `gcloud version --format=json` | local | EXACT | 427.26 | 2.03 | **210.3x** |
| `version_help_errors/projects_list_help_exact` | `gcloud projects list --help` | local | EXACT | 461.27 | 2.39 | **192.9x** |
| `version_help_errors/projects_describe_help_exact` | `gcloud projects describe --help` | local | EXACT | 442.69 | 1.35 | **328.6x** |
| `version_help_errors/projects_group_help_exact` | `gcloud projects --help` | local | EXACT | 508.94 | 1.92 | **264.7x** |
| `version_help_errors/help_subcommand_projects_list_exact` | `gcloud help projects list` | local | EXACT | 446.21 | 1.73 | **258.5x** |
| `version_help_errors/storage_buckets_list_help_exact` | `gcloud storage buckets list --help` | local | EXACT | 652.56 | 2.20 | **296.6x** |
| `version_help_errors/bare_gcloud_exit_2` | `gcloud ` | local | EXACT | 827.21 | 1.39 | **593.8x** |
| `version_help_errors/invalid_top_level_command_exit_2` | `gcloud not-a-real-command` | local | EXACT | 858.69 | 1.64 | **523.6x** |
| `version_help_errors/projects_describe_missing_arg_exit_2_exact` | `gcloud projects describe` | local | EXACT | 377.63 | 2.43 | **155.3x** |
| `version_help_errors/projects_missing_subcmd_exit_2_exact` | `gcloud projects` | local | EXACT | 501.50 | 1.92 | **260.7x** |
| `version_help_errors/config_missing_subcmd_exit_2_exact` | `gcloud config` | local | EXACT | 486.96 | 2.24 | **217.2x** |
| `version_help_errors/projects_invalid_subcmd_exit_2_exact` | `gcloud projects not-a-real-subcmd` | local | EXACT | 555.06 | 2.00 | **277.7x** |
| `version_help_errors/empty_list_stderr_storage_buckets` | `gcloud storage buckets list --project=empty-storage-proj` | EXACT (1 req) | EXACT | 648.40 | 6.77 | **95.8x** |
| `version_help_errors/empty_list_stderr_config_configurations_filtered` | `gcloud config configurations list --filter=name=nonexistent-xyz` | local | EXACT | 440.00 | 1.55 | **283.7x** |
| `deep_parity_extensions/compute_regions_list_quota_table` | `gcloud compute regions list` | EXACT (1 req) | EXACT | 756.18 | 4.95 | **152.8x** |
| `deep_parity_extensions/iam_roles_describe_long_yaml_wrap` | `gcloud iam roles describe roles/editor` | EXACT (1 req) | EXACT | 487.24 | 6.80 | **71.7x** |
| `deep_parity_extensions/config_list_all_core_section` | `gcloud config list --all core/` | local | EXACT | 454.74 | 2.35 | **193.2x** |
| `deep_parity_extensions/config_list_all_core_json` | `gcloud config list --all core/ --format=json` | local | EXACT | 455.39 | 2.60 | **174.9x** |
| `deep_parity_extensions/config_list_all_compute_section` | `gcloud config list --all compute/` | local | EXACT | 478.12 | 1.50 | **318.1x** |
| `deep_parity_extensions/config_list_all_missing_slash_exit_1` | `gcloud config list --all core` | local | EXACT | 417.42 | 1.22 | **341.3x** |
| `deep_parity_extensions/config_set_unknown_prop_exit_1` | `gcloud config set core/nonexistent_prop foo` | local | EXACT | 465.78 | 1.50 | **310.5x** |
| `deep_parity_extensions/config_unset_unknown_prop_exit_1` | `gcloud config unset core/nonexistent_prop` | local | EXACT | 392.58 | 1.61 | **243.7x** |
| `deep_parity_extensions/config_set_missing_args_exit_2` | `gcloud config set` | local | EXACT | 439.55 | 2.40 | **183.4x** |
| `deep_parity_extensions/config_unset_missing_args_exit_2` | `gcloud config unset` | local | EXACT | 385.70 | 1.31 | **293.8x** |
| `deep_parity_extensions/config_get_missing_args_exit_2` | `gcloud config get` | local | EXACT | 392.56 | 1.31 | **300.4x** |
| `deep_parity_extensions/config_configurations_describe_missing_exit_1` | `gcloud config configurations describe nonexistent_cfg` | local | EXACT | 387.00 | 1.33 | **291.9x** |
| `deep_parity_extensions/topic_formats_exact` | `gcloud topic formats` | local | EXACT | 540.50 | 3.03 | **178.4x** |
| `deep_parity_extensions/topic_filters_exact` | `gcloud topic filters` | local | EXACT | 577.01 | 2.02 | **285.8x** |
| `deep_parity_extensions/short_help_projects_list` | `gcloud projects list -h` | local | EXACT | 380.38 | 2.79 | **136.2x** |
| `deep_parity_extensions/short_help_projects_group` | `gcloud projects -h` | local | EXACT | 469.34 | 1.66 | **282.1x** |
| `deep_parity_extensions/short_help_projects_describe` | `gcloud projects describe -h` | local | EXACT | 374.07 | 2.72 | **137.4x** |
| `deep_parity_extensions/short_help_config_set` | `gcloud config set -h` | local | EXACT | 436.57 | 2.81 | **155.5x** |
| `deep_parity_extensions/projects_list_regex_filter` | `gcloud projects list --filter=projectId~^demo- --format=value(projectId)` | EXACT (1 req) | EXACT | 502.91 | 6.72 | **74.8x** |
| `deep_parity_extensions/projects_list_no_user_output_enabled` | `gcloud projects list --no-user-output-enabled` | EXACT (1 req) | EXACT | 498.93 | 4.79 | **104.1x** |
| `deep_parity_extensions/config_list_no_user_output_enabled` | `gcloud config list --no-user-output-enabled` | local | EXACT | 438.58 | 2.27 | **193.2x** |
| `deep_parity_extensions/projects_list_text_projected_exact` | `gcloud projects list --format=text(projectId,name)` | EXACT (1 req) | EXACT | 506.70 | 5.05 | **100.2x** |
| `deep_parity_extensions/projects_list_flattened_projected_exact` | `gcloud projects list --format=flattened(projectId,name)` | EXACT (1 req) | EXACT | 510.73 | 4.56 | **112.0x** |
| `deep_parity_extensions/info_basic_version_value` | `gcloud info --format=value(basic.version)` | local | EXACT | 452.00 | 1.42 | **317.9x** |
| `deep_parity_extensions/info_config_active_name_value` | `gcloud info --format=value(config.active_config_name)` | local | EXACT | 461.72 | 1.61 | **286.6x** |
| `deep_parity_extensions/info_config_universe_domain_value` | `gcloud info --format=value(config.universe_domain)` | local | EXACT | 467.18 | 1.56 | **299.1x** |
| `adversarial_and_emulator_parity/unknown_short_flag_exit_2` | `gcloud projects list -z` | local | EXACT | 382.57 | 1.30 | **293.6x** |
| `adversarial_and_emulator_parity/invalid_verbosity_exit_2` | `gcloud projects list --verbosity=bogus` | local | EXACT | 395.59 | 1.64 | **241.9x** |
| `adversarial_and_emulator_parity/limit_on_non_list_exit_2` | `gcloud projects describe demo-proj --limit=1` | local | EXACT | 394.20 | 1.27 | **310.9x** |
| `adversarial_and_emulator_parity/invalid_filter_unbalanced_paren_exit_1` | `gcloud projects list --filter=(projectId=demo-proj` | local | EXACT | 383.38 | 3.09 | **124.0x** |
| `adversarial_and_emulator_parity/invalid_format_unknown_exit_1` | `gcloud projects list --format=bogusformat()` | local | EXACT | 455.84 | 2.00 | **227.6x** |
| `adversarial_and_emulator_parity/filter_spaced_operator_exact` | `gcloud services list --filter=config.name = compute.googleapis.com --format=value(config.name)` | EXACT (1 req) | EXACT | 494.09 | 4.87 | **101.5x** |
| `adversarial_and_emulator_parity/filter_wildcard_colon_exact` | `gcloud services list --filter=config.name:comp* --format=value(config.name)` | EXACT (1 req) | EXACT | 512.23 | 5.17 | **99.1x** |
| `adversarial_and_emulator_parity/filter_regex_escape_digits_exact` | `gcloud projects list --filter=projectNumber ~ "^123\d+" --format=value(projectId)` | EXACT (1 req) | EXACT | 518.83 | 4.62 | **112.2x** |
| `adversarial_and_emulator_parity/filter_in_list_syntax_exact` | `gcloud services list --filter=config.name=(compute.googleapis.com, iam.googleapis.com) --format=value(config.name)` | EXACT (1 req) | EXACT | 490.82 | 5.17 | **94.9x** |
| `adversarial_and_emulator_parity/filter_negative_literal_after_op_exact` | `gcloud services list --filter=config.name = compute.googleapis.com AND config.name != -compute --format=value(config.name)` | EXACT (1 req) | EXACT | 500.23 | 5.93 | **84.4x** |
| `adversarial_and_emulator_parity/format_json_projection_exact` | `gcloud projects list --limit=2 --format=json(projectId,name)` | EXACT (1 req) | EXACT | 523.10 | 4.20 | **124.5x** |
| `adversarial_and_emulator_parity/format_yaml_projection_exact` | `gcloud projects list --limit=1 --format=yaml(projectId)` | EXACT (1 req) | EXACT | 518.27 | 6.22 | **83.3x** |
| `adversarial_and_emulator_parity/format_boxed_table_with_title_exact` | `gcloud projects list --limit=2 --format=table[box,title='Projects'](projectId,name)` | EXACT (1 req) | EXACT | 504.86 | 4.49 | **112.4x** |
| `adversarial_and_emulator_parity/format_quoted_bracket_in_title_exact` | `gcloud projects list --limit=1 --format=table[title='a]b'](projectId)` | EXACT (1 req) | EXACT | 492.53 | 4.70 | **104.9x** |
| `adversarial_and_emulator_parity/config_list_single_property_exact` | `gcloud config list core/project` | local | EXACT | 463.02 | 1.63 | **284.4x** |
| `adversarial_and_emulator_parity/config_list_unset_single_property_exact` | `gcloud config list core/project` | local | EXACT | 451.81 | 1.66 | **271.5x** |
| `adversarial_and_emulator_parity/config_list_unqualified_property_exact` | `gcloud config list project` | local | EXACT | 485.26 | 1.72 | **282.5x** |
| `adversarial_and_emulator_parity/config_list_no_all_exact` | `gcloud config list --no-all` | local | EXACT | 468.25 | 1.44 | **326.3x** |
| `adversarial_and_emulator_parity/config_list_no_quiet_exit_2` | `gcloud config list --no-quiet` | local | EXACT | 395.83 | 1.45 | **273.0x** |
| `adversarial_and_emulator_parity/config_set_invalid_bool_exit_1` | `gcloud config set core/disable_usage_reporting notabool` | local | EXACT | 474.28 | 2.43 | **195.2x** |
| `adversarial_and_emulator_parity/config_configurations_delete_missing_arg_exit_2` | `gcloud config configurations delete` | local | EXACT | 414.07 | 1.69 | **244.4x** |
| `adversarial_and_emulator_parity/spanner_instances_list_default_table_exact` | `gcloud spanner instances list` | EXACT (1 req) | EXACT | 496.00 | 6.14 | **80.8x** |
| `adversarial_and_emulator_parity/spanner_databases_list_default_table_exact` | `gcloud spanner databases list --instance=prod-spanner` | EXACT (1 req) | EXACT | 507.99 | 6.24 | **81.4x** |
| `adversarial_and_emulator_parity/beta_compute_zones_list_api_version_exact` | `gcloud beta compute zones list --limit=2 --format=json` | EXACT (1 req) | EXACT | 732.64 | 4.38 | **167.2x** |
| `adversarial_and_emulator_parity/iam_roles_list_project_flag_exact` | `gcloud iam roles list --project=demo-proj --format=json` | EXACT (1 req) | EXACT | 500.24 | 7.06 | **70.9x** |
| `adversarial_and_emulator_parity/storage_buckets_list_display_schema_json` | `gcloud storage buckets list --format=json` | EXACT (1 req) | EXACT | 676.09 | 5.70 | **118.6x** |
| `adversarial_and_emulator_parity/storage_buckets_describe_display_schema_json` | `gcloud storage buckets describe gs://demo-bucket-1 --format=json` | EXACT (1 req) | EXACT | 722.91 | 5.17 | **140.0x** |
