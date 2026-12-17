# gcloud-rs Byte-for-Byte Parity & Benchmark Report

- **Upstream Google Cloud SDK**: `594.0.0` (`python/3.14.10`)
- **Parity Pass Rate**: **127/127** (100.0%)
- **Wire Byte-for-Byte Exact**: **114/114**
- **Speedup vs Python gcloud**: **median 94.1x** (mean 112.8x, max 333.1x; median Python `400.28ms` vs Rust `4.39ms`)

| Suite / Case | Command | Wire Parity | Output Parity | Python (ms) | Rust (ms) | Speedup |
|---|---|---|---|---:|---:|---:|
| `config/set_project` | `gcloud config set project demo-proj` | local | EXACT | 375.78 | 1.43 | **263.5x** |
| `config/get_value_project` | `gcloud config get-value project` | local | EXACT | 314.27 | 1.22 | **257.6x** |
| `config/get_project` | `gcloud config get core/project` | local | EXACT | 322.00 | 1.03 | **312.6x** |
| `config/get_value_unset` | `gcloud config get-value compute/zone` | local | EXACT | 323.96 | 1.10 | **293.4x** |
| `config/unset_project` | `gcloud config unset project` | local | EXACT | 327.31 | 1.41 | **232.3x** |
| `config/list_properties` | `gcloud config list` | local | EXACT | 362.40 | 1.09 | **333.1x** |
| `config/list_properties_json` | `gcloud config list --format=json` | local | EXACT | 352.60 | 1.38 | **255.7x** |
| `config/configurations_list` | `gcloud config configurations list` | local | EXACT | 337.50 | 1.22 | **276.4x** |
| `config/configurations_create` | `gcloud config configurations create staging` | local | EXACT | 385.21 | 1.56 | **247.6x** |
| `config/configurations_create_no_activate` | `gcloud config configurations create staging --no-activate` | local | EXACT | 373.05 | 1.26 | **296.1x** |
| `auth/print_access_token_from_file` | `gcloud auth print-access-token` | local | EXACT | 361.48 | 1.34 | **268.8x** |
| `auth/auth_list_empty` | `gcloud auth list` | local | EXACT | 350.13 | 1.30 | **269.7x** |
| `projects/list_default_table` | `gcloud projects list` | EXACT (1 req) | EXACT | 393.78 | 4.01 | **98.3x** |
| `projects/list_json` | `gcloud projects list --format=json` | EXACT (1 req) | EXACT | 407.55 | 4.68 | **87.2x** |
| `projects/list_value_projection` | `gcloud projects list --format=value(projectId,projectNumber)` | EXACT (1 req) | EXACT | 398.86 | 4.34 | **92.0x** |
| `projects/list_filter` | `gcloud projects list --filter=projectId=demo-proj` | EXACT (1 req) | EXACT | 395.51 | 4.32 | **91.5x** |
| `projects/list_sort_and_limit` | `gcloud projects list --sort-by=~projectId --limit=2` | EXACT (1 req) | EXACT | 398.80 | 4.24 | **94.1x** |
| `projects/list_paginated` | `gcloud projects list --page-size=2` | EXACT (1 req) | EXACT | 386.75 | 4.76 | **81.2x** |
| `projects/describe_project` | `gcloud projects describe demo-proj` | EXACT (1 req) | EXACT | 388.84 | 5.36 | **72.5x** |
| `projects/describe_project_json` | `gcloud projects describe demo-proj --format=json` | EXACT (1 req) | EXACT | 381.37 | 4.32 | **88.4x** |
| `projects/get_iam_policy` | `gcloud projects get-iam-policy demo-proj` | EXACT (1 req) | EXACT | 438.80 | 5.17 | **84.9x** |
| `projects/organizations_list` | `gcloud organizations list` | EXACT (1 req) | EXACT | 423.59 | 4.47 | **94.7x** |
| `projects/organizations_describe` | `gcloud organizations describe 111222333444` | EXACT (1 req) | EXACT | 386.71 | 4.84 | **79.9x** |
| `projects/folders_list` | `gcloud resource-manager folders list --organization=111222333444` | EXACT (1 req) | EXACT | 380.54 | 4.36 | **87.2x** |
| `projects/folders_describe` | `gcloud resource-manager folders describe 444555666` | EXACT (1 req) | EXACT | 380.34 | 4.81 | **79.0x** |
| `compute/instances_list` | `gcloud compute instances list` | EXACT (1 req) | EXACT | 602.39 | 4.21 | **143.1x** |
| `compute/instances_list_zonal` | `gcloud compute instances list --zones=us-central1-a` | EXACT (1 req) | EXACT | 555.21 | 4.37 | **127.0x** |
| `compute/instances_describe` | `gcloud compute instances describe web-1 --zone=us-central1-a` | EXACT (1 req) | EXACT | 552.37 | 5.02 | **110.0x** |
| `compute/zones_list` | `gcloud compute zones list` | EXACT (1 req) | EXACT | 563.29 | 4.39 | **128.4x** |
| `compute/zones_describe` | `gcloud compute zones describe us-central1-a` | EXACT (1 req) | EXACT | 548.66 | 5.08 | **108.1x** |
| `compute/regions_list` | `gcloud compute regions list` | EXACT (1 req) | EXACT | 575.45 | 4.24 | **135.6x** |
| `compute/networks_list` | `gcloud compute networks list` | EXACT (1 req) | EXACT | 620.31 | 4.30 | **144.2x** |
| `compute/networks_describe` | `gcloud compute networks describe default` | EXACT (1 req) | EXACT | 564.67 | 5.18 | **109.1x** |
| `compute/firewall_rules_describe` | `gcloud compute firewall-rules describe default-allow-ssh` | EXACT (1 req) | EXACT | 564.82 | 4.83 | **117.0x** |
| `compute/project_info_describe` | `gcloud compute project-info describe` | EXACT (1 req) | EXACT | 554.70 | 4.93 | **112.4x** |
| `iam_services_billing/iam_sa_list` | `gcloud iam service-accounts list` | EXACT (1 req) | EXACT | 397.27 | 3.60 | **110.3x** |
| `iam_services_billing/iam_sa_describe` | `gcloud iam service-accounts describe runner@demo-proj.iam.gserviceaccount.com` | EXACT (1 req) | EXACT | 389.19 | 5.14 | **75.7x** |
| `iam_services_billing/iam_sa_keys_list` | `gcloud iam service-accounts keys list --iam-account=runner@demo-proj.iam.gserviceaccount.com` | EXACT (1 req) | EXACT | 405.29 | 3.96 | **102.3x** |
| `iam_services_billing/iam_roles_describe` | `gcloud iam roles describe roles/viewer` | EXACT (1 req) | EXACT | 404.63 | 4.19 | **96.6x** |
| `iam_services_billing/services_list` | `gcloud services list` | EXACT (1 req) | EXACT | 385.64 | 4.25 | **90.8x** |
| `iam_services_billing/billing_accounts_list` | `gcloud billing accounts list` | EXACT (1 req) | EXACT | 370.28 | 4.08 | **90.8x** |
| `iam_services_billing/billing_accounts_describe` | `gcloud billing accounts describe 012345-6789AB-CDEF01` | EXACT (1 req) | EXACT | 382.00 | 4.84 | **78.9x** |
| `iam_services_billing/billing_projects_describe` | `gcloud billing projects describe demo-proj` | EXACT (1 req) | EXACT | 383.32 | 4.85 | **79.1x** |
| `cloud_services/pubsub_topics_list` | `gcloud pubsub topics list` | EXACT (1 req) | EXACT | 404.97 | 4.84 | **83.6x** |
| `cloud_services/pubsub_topics_describe` | `gcloud pubsub topics describe events` | EXACT (1 req) | EXACT | 399.75 | 4.70 | **85.1x** |
| `cloud_services/pubsub_subscriptions_list` | `gcloud pubsub subscriptions list` | EXACT (1 req) | EXACT | 408.57 | 4.51 | **90.5x** |
| `cloud_services/secrets_list` | `gcloud secrets list` | EXACT (1 req) | EXACT | 399.02 | 4.39 | **90.9x** |
| `cloud_services/secrets_describe` | `gcloud secrets describe db-password` | EXACT (1 req) | EXACT | 392.04 | 4.80 | **81.6x** |
| `cloud_services/secrets_versions_list` | `gcloud secrets versions list db-password` | EXACT (1 req) | EXACT | 444.22 | 4.49 | **99.0x** |
| `cloud_services/secrets_versions_access` | `gcloud secrets versions access 1 --secret=db-password` | EXACT (1 req) | EXACT | 383.11 | 4.33 | **88.6x** |
| `cloud_services/dns_zones_list` | `gcloud dns managed-zones list` | EXACT (1 req) | EXACT | 401.23 | 4.48 | **89.6x** |
| `cloud_services/dns_zones_describe` | `gcloud dns managed-zones describe example-zone` | EXACT (1 req) | EXACT | 393.41 | 4.98 | **79.0x** |
| `cloud_services/kms_keyrings_list` | `gcloud kms keyrings list --location=global` | EXACT (1 req) | EXACT | 399.01 | 4.28 | **93.1x** |
| `cloud_services/kms_keys_list` | `gcloud kms keys list --location=global --keyring=prod-ring` | EXACT (1 req) | EXACT | 381.30 | 4.30 | **88.6x** |
| `cloud_services/sql_instances_list` | `gcloud sql instances list` | EXACT (1 req) | EXACT | 416.17 | 4.44 | **93.8x** |
| `cloud_services/sql_instances_describe` | `gcloud sql instances describe prod-pg` | EXACT (1 req) | EXACT | 409.78 | 5.01 | **81.8x** |
| `cloud_services/sql_databases_list` | `gcloud sql databases list --instance=prod-pg` | EXACT (1 req) | EXACT | 407.89 | 3.41 | **119.5x** |
| `cloud_services/artifacts_repos_list` | `gcloud artifacts repositories list --location=us-central1` | EXACT (1 req) | EXACT | 468.17 | 4.36 | **107.3x** |
| `cloud_services/builds_list` | `gcloud builds list` | EXACT (1 req) | EXACT | 467.37 | 4.53 | **103.1x** |
| `cloud_services/builds_describe` | `gcloud builds describe b-1001` | EXACT (1 req) | EXACT | 468.58 | 5.50 | **85.3x** |
| `cloud_services/container_clusters_list` | `gcloud container clusters list` | EXACT (1 req) | EXACT | 555.24 | 4.72 | **117.7x** |
| `cloud_services/container_clusters_describe` | `gcloud container clusters describe prod-cluster --region=us-central1` | EXACT (1 req) | EXACT | 564.10 | 4.91 | **115.0x** |
| `cloud_services/logging_logs_list` | `gcloud logging logs list` | EXACT (1 req) | EXACT | 386.67 | 3.41 | **113.3x** |
| `cloud_services/logging_sinks_list` | `gcloud logging sinks list` | EXACT (1 req) | EXACT | 423.68 | 4.33 | **97.7x** |
| `mutations_formats_errors/format_csv` | `gcloud projects list --format=csv(projectId,name)` | EXACT (1 req) | EXACT | 386.79 | 4.18 | **92.6x** |
| `mutations_formats_errors/format_yaml` | `gcloud projects list --format=yaml` | EXACT (1 req) | EXACT | 400.26 | 5.72 | **70.0x** |
| `mutations_formats_errors/format_none` | `gcloud projects list --format=none` | EXACT (1 req) | EXACT | 395.32 | 3.73 | **105.8x** |
| `mutations_formats_errors/compute_zones_uri` | `gcloud compute zones list --uri` | EXACT (1 req) | EXACT | 581.78 | 4.30 | **135.2x** |
| `mutations_formats_errors/compute_instances_filter_running` | `gcloud compute instances list --filter=status=RUNNING` | EXACT (1 req) | EXACT | 571.52 | 4.39 | **130.2x** |
| `mutations_formats_errors/compute_networks_json` | `gcloud compute networks list --format=json` | EXACT (1 req) | EXACT | 604.88 | 4.24 | **142.7x** |
| `mutations_formats_errors/pubsub_topics_create` | `gcloud pubsub topics create new-topic` | EXACT (1 req) | EXACT | 457.74 | 4.85 | **94.4x** |
| `mutations_formats_errors/pubsub_topics_delete` | `gcloud pubsub topics delete events` | EXACT (1 req) | EXACT | 399.55 | 4.52 | **88.4x** |
| `mutations_formats_errors/pubsub_topics_publish` | `gcloud pubsub topics publish events --message=hello-rust` | EXACT (1 req) | EXACT | 440.18 | 4.99 | **88.2x** |
| `mutations_formats_errors/iam_sa_create` | `gcloud iam service-accounts create ci-bot --display-name=CI Bot` | EXACT (1 req) | EXACT | 428.28 | 3.96 | **108.2x** |
| `mutations_formats_errors/iam_sa_delete` | `gcloud iam service-accounts delete runner@demo-proj.iam.gserviceaccount.com --quiet` | EXACT (1 req) | EXACT | 380.64 | 4.20 | **90.7x** |
| `mutations_formats_errors/projects_delete_quiet` | `gcloud projects delete beta-proj --quiet` | EXACT (1 req) | EXACT | 402.08 | 4.26 | **94.4x** |
| `mutations_formats_errors/projects_undelete` | `gcloud projects undelete demo-proj` | EXACT (1 req) | EXACT | 430.39 | 4.87 | **88.4x** |
| `mutations_formats_errors/error_404_project_not_found` | `gcloud projects describe does-not-exist-proj` | EXACT (1 req) | EXACT | 365.18 | 4.51 | **80.9x** |
| `declarative_yaml/workflows_list_declarative` | `gcloud workflows list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 396.71 | 4.64 | **85.4x** |
| `declarative_yaml/workflows_describe_declarative` | `gcloud workflows describe my-wf --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 399.49 | 4.81 | **83.0x** |
| `declarative_yaml/active_directory_domains_list_declarative` | `gcloud active-directory domains list --format=json` | EXACT (1 req) | EXACT | 383.66 | 6.52 | **58.8x** |
| `data_services/spanner_instances_list` | `gcloud spanner instances list --format=json` | EXACT (1 req) | EXACT | 408.07 | 4.00 | **101.9x** |
| `data_services/spanner_instances_describe` | `gcloud spanner instances describe prod-spanner` | EXACT (1 req) | EXACT | 394.83 | 4.91 | **80.5x** |
| `data_services/spanner_databases_list` | `gcloud spanner databases list --instance=prod-spanner --format=json` | EXACT (1 req) | EXACT | 400.64 | 4.12 | **97.2x** |
| `data_services/spanner_databases_describe` | `gcloud spanner databases describe orders --instance=prod-spanner` | EXACT (1 req) | EXACT | 416.34 | 4.36 | **95.5x** |
| `data_services/bigtable_instances_list` | `gcloud bigtable instances list --format=json` | EXACT (1 req) | EXACT | 396.07 | 4.39 | **90.2x** |
| `data_services/bigtable_instances_describe` | `gcloud bigtable instances describe bt-prod` | EXACT (1 req) | EXACT | 409.41 | 4.95 | **82.6x** |
| `data_services/bigtable_clusters_list` | `gcloud bigtable clusters list --format=json` | EXACT (1 req) | EXACT | 413.75 | 3.48 | **119.0x** |
| `data_services/firestore_databases_list` | `gcloud firestore databases list --format=json` | EXACT (1 req) | EXACT | 390.60 | 4.51 | **86.6x** |
| `data_services/firestore_databases_describe` | `gcloud firestore databases describe --database=(default)` | EXACT (1 req) | EXACT | 394.19 | 4.08 | **96.7x** |
| `data_services/alloydb_clusters_list` | `gcloud alloydb clusters list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 397.24 | 4.27 | **93.0x** |
| `data_services/alloydb_clusters_describe` | `gcloud alloydb clusters describe alloy-1 --region=us-central1` | EXACT (1 req) | EXACT | 398.55 | 5.01 | **79.5x** |
| `data_services/dataproc_clusters_list` | `gcloud dataproc clusters list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 439.94 | 4.41 | **99.7x** |
| `data_services/dataproc_clusters_describe` | `gcloud dataproc clusters describe spark-1 --region=us-central1` | EXACT (1 req) | EXACT | 387.38 | 4.65 | **83.3x** |
| `data_services/composer_environments_list` | `gcloud composer environments list --locations=us-central1 --format=json` | EXACT (1 req) | EXACT | 406.62 | 4.19 | **97.0x** |
| `data_services/scheduler_jobs_list` | `gcloud scheduler jobs list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 422.75 | 4.36 | **97.0x** |
| `data_services/scheduler_jobs_describe` | `gcloud scheduler jobs describe daily-backup --location=us-central1` | EXACT (1 req) | EXACT | 428.76 | 4.79 | **89.6x** |
| `platform_ai_security/tasks_queues_list` | `gcloud tasks queues list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 419.57 | 4.49 | **93.5x** |
| `platform_ai_security/tasks_queues_describe` | `gcloud tasks queues describe email-queue --location=us-central1` | EXACT (1 req) | EXACT | 417.87 | 4.84 | **86.4x** |
| `platform_ai_security/monitoring_policies_list` | `gcloud monitoring policies list --format=json` | EXACT (1 req) | EXACT | 408.23 | 4.30 | **95.0x** |
| `platform_ai_security/monitoring_channels_list_beta` | `gcloud beta monitoring channels list --format=json` | EXACT (1 req) | EXACT | 414.36 | 4.21 | **98.3x** |
| `platform_ai_security/deploy_pipelines_list` | `gcloud deploy delivery-pipelines list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 414.22 | 4.39 | **94.3x** |
| `platform_ai_security/eventarc_triggers_list` | `gcloud eventarc triggers list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 399.40 | 4.58 | **87.2x** |
| `platform_ai_security/redis_instances_list` | `gcloud redis instances list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 422.14 | 4.06 | **104.1x** |
| `platform_ai_security/redis_instances_describe` | `gcloud redis instances describe cache-1 --region=us-central1` | EXACT (1 req) | EXACT | 410.27 | 5.18 | **79.2x** |
| `platform_ai_security/memcache_instances_list` | `gcloud memcache instances list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 398.70 | 4.24 | **94.1x** |
| `platform_ai_security/filestore_instances_describe` | `gcloud filestore instances describe nfs-1 --zone=us-central1-a` | EXACT (1 req) | EXACT | 403.81 | 4.76 | **84.8x** |
| `platform_ai_security/app_describe` | `gcloud app describe` | EXACT (1 req) | EXACT | 403.37 | 4.84 | **83.3x** |
| `platform_ai_security/ai_custom_jobs_list` | `gcloud ai custom-jobs list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 457.59 | 4.02 | **113.7x** |
| `platform_ai_security/ai_models_list` | `gcloud ai models list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 464.96 | 4.60 | **101.1x** |
| `platform_ai_security/ai_endpoints_list` | `gcloud ai endpoints list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 465.95 | 4.40 | **106.0x** |
| `platform_ai_security/org_policies_list` | `gcloud org-policies list --project=demo-proj --format=json` | EXACT (1 req) | EXACT | 392.77 | 4.51 | **87.1x** |
| `platform_ai_security/privateca_pools_list` | `gcloud privateca pools list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 378.23 | 4.22 | **89.6x** |
| `platform_ai_security/api_gateway_apis_list` | `gcloud api-gateway apis list --format=json` | EXACT (1 req) | EXACT | 410.28 | 4.49 | **91.4x** |
| `storage_and_tracks/beta_projects_list` | `gcloud beta projects list` | EXACT (1 req) | EXACT | 393.00 | 5.50 | **71.5x** |
| `storage_and_tracks/alpha_projects_describe` | `gcloud alpha projects describe demo-proj` | EXACT (1 req) | EXACT | 401.87 | 4.87 | **82.5x** |
| `storage_and_tracks/beta_compute_zones_list` | `gcloud beta compute zones list` | EXACT (1 req) | EXACT | 676.33 | 4.73 | **142.9x** |
| `storage_and_tracks/container_clusters_get_credentials` | `gcloud container clusters get-credentials prod-cluster --region=us-central1` | EXACT (1 req) | EXACT | 550.62 | 5.32 | **103.4x** |
| `real_world_fidelity/iam_sa_list_proto3_json` | `gcloud iam service-accounts list --format=json` | EXACT (1 req) | EXACT | 392.68 | 4.30 | **91.2x** |
| `real_world_fidelity/iam_sa_list_proto3_table` | `gcloud iam service-accounts list` | EXACT (1 req) | EXACT | 379.42 | 3.55 | **106.9x** |
| `real_world_fidelity/logging_logs_list_json` | `gcloud logging logs list --format=json` | EXACT (1 req) | EXACT | 391.90 | 4.15 | **94.4x** |
| `real_world_fidelity/org_policies_list_missing_scope` | `gcloud org-policies list --format=json` | local | EXACT | 273.28 | 1.08 | **253.7x** |
| `real_world_fidelity/projects_describe_retry_429` | `gcloud projects describe flaky-429-proj --format=json` | EXACT (2 req) | EXACT | 1395.88 | 1004.92 | **1.4x** |
| `real_world_fidelity/projects_describe_retry_503` | `gcloud projects describe flaky-503-proj --format=json` | EXACT (2 req) | EXACT | 2193.74 | 1005.18 | **2.2x** |
| `real_world_fidelity/billing_project_describe_disabled` | `gcloud billing projects describe billing-disabled-proj --format=json` | EXACT (1 req) | EXACT | 385.38 | 4.60 | **83.8x** |
| `real_world_fidelity/kms_keyrings_billing_disabled_400` | `gcloud kms keyrings list --project=billing-disabled-proj --location=global --format=json` | EXACT (1 req) | EXACT | 400.28 | 4.30 | **93.1x** |
| `real_world_fidelity/alloydb_clusters_billing_disabled_403` | `gcloud alloydb clusters list --project=billing-disabled-proj --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 395.86 | 4.74 | **83.5x** |
