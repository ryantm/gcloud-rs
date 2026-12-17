# gcloud-rs Byte-for-Byte Parity & Benchmark Report

- **Upstream Google Cloud SDK**: `594.0.0` (`python/3.14.10`)
- **Parity Pass Rate**: **118/118** (100.0%)
- **Wire Byte-for-Byte Exact**: **106/106**
- **Speedup vs Python gcloud**: **median 93.1x** (mean 116.4x, max 355.3x; median Python `403.91ms` vs Rust `4.41ms`)

| Suite / Case | Command | Wire Parity | Output Parity | Python (ms) | Rust (ms) | Speedup |
|---|---|---|---|---:|---:|---:|
| `config/set_project` | `gcloud config set project demo-proj` | local | EXACT | 372.58 | 1.28 | **291.3x** |
| `config/get_value_project` | `gcloud config get-value project` | local | EXACT | 303.68 | 1.01 | **300.1x** |
| `config/get_project` | `gcloud config get core/project` | local | EXACT | 321.58 | 1.08 | **297.2x** |
| `config/get_value_unset` | `gcloud config get-value compute/zone` | local | EXACT | 317.07 | 1.04 | **304.3x** |
| `config/unset_project` | `gcloud config unset project` | local | EXACT | 321.97 | 1.46 | **220.8x** |
| `config/list_properties` | `gcloud config list` | local | EXACT | 376.99 | 1.06 | **355.3x** |
| `config/list_properties_json` | `gcloud config list --format=json` | local | EXACT | 355.03 | 1.09 | **326.3x** |
| `config/configurations_list` | `gcloud config configurations list` | local | EXACT | 337.77 | 1.17 | **289.4x** |
| `config/configurations_create` | `gcloud config configurations create staging` | local | EXACT | 371.32 | 1.43 | **259.3x** |
| `config/configurations_create_no_activate` | `gcloud config configurations create staging --no-activate` | local | EXACT | 348.28 | 1.38 | **252.6x** |
| `auth/print_access_token_from_file` | `gcloud auth print-access-token` | local | EXACT | 365.37 | 1.22 | **299.2x** |
| `auth/auth_list_empty` | `gcloud auth list` | local | EXACT | 335.35 | 1.03 | **324.0x** |
| `projects/list_default_table` | `gcloud projects list` | EXACT (1 req) | EXACT | 389.88 | 4.56 | **85.5x** |
| `projects/list_json` | `gcloud projects list --format=json` | EXACT (1 req) | EXACT | 412.70 | 4.32 | **95.6x** |
| `projects/list_value_projection` | `gcloud projects list --format=value(projectId,projectNumber)` | EXACT (1 req) | EXACT | 386.70 | 4.26 | **90.8x** |
| `projects/list_filter` | `gcloud projects list --filter=projectId=demo-proj` | EXACT (1 req) | EXACT | 395.57 | 4.24 | **93.3x** |
| `projects/list_sort_and_limit` | `gcloud projects list --sort-by=~projectId --limit=2` | EXACT (1 req) | EXACT | 397.13 | 4.89 | **81.3x** |
| `projects/list_paginated` | `gcloud projects list --page-size=2` | EXACT (1 req) | EXACT | 394.81 | 4.18 | **94.5x** |
| `projects/describe_project` | `gcloud projects describe demo-proj` | EXACT (1 req) | EXACT | 405.57 | 4.24 | **95.6x** |
| `projects/describe_project_json` | `gcloud projects describe demo-proj --format=json` | EXACT (1 req) | EXACT | 404.49 | 4.30 | **94.1x** |
| `projects/get_iam_policy` | `gcloud projects get-iam-policy demo-proj` | EXACT (1 req) | EXACT | 436.12 | 4.78 | **91.2x** |
| `projects/organizations_list` | `gcloud organizations list` | EXACT (1 req) | EXACT | 372.60 | 4.35 | **85.7x** |
| `projects/organizations_describe` | `gcloud organizations describe 111222333444` | EXACT (1 req) | EXACT | 387.73 | 4.77 | **81.3x** |
| `projects/folders_list` | `gcloud resource-manager folders list --organization=111222333444` | EXACT (1 req) | EXACT | 390.83 | 4.51 | **86.6x** |
| `projects/folders_describe` | `gcloud resource-manager folders describe 444555666` | EXACT (1 req) | EXACT | 400.46 | 5.02 | **79.8x** |
| `compute/instances_list` | `gcloud compute instances list` | EXACT (1 req) | EXACT | 608.32 | 4.53 | **134.2x** |
| `compute/instances_list_zonal` | `gcloud compute instances list --zones=us-central1-a` | EXACT (1 req) | EXACT | 562.03 | 3.99 | **140.9x** |
| `compute/instances_describe` | `gcloud compute instances describe web-1 --zone=us-central1-a` | EXACT (1 req) | EXACT | 540.17 | 5.11 | **105.7x** |
| `compute/zones_list` | `gcloud compute zones list` | EXACT (1 req) | EXACT | 586.41 | 4.17 | **140.7x** |
| `compute/zones_describe` | `gcloud compute zones describe us-central1-a` | EXACT (1 req) | EXACT | 540.61 | 4.74 | **114.1x** |
| `compute/regions_list` | `gcloud compute regions list` | EXACT (1 req) | EXACT | 568.42 | 3.60 | **157.7x** |
| `compute/networks_list` | `gcloud compute networks list` | EXACT (1 req) | EXACT | 621.06 | 4.28 | **145.2x** |
| `compute/networks_describe` | `gcloud compute networks describe default` | EXACT (1 req) | EXACT | 570.86 | 5.80 | **98.5x** |
| `compute/firewall_rules_describe` | `gcloud compute firewall-rules describe default-allow-ssh` | EXACT (1 req) | EXACT | 555.63 | 5.07 | **109.7x** |
| `compute/project_info_describe` | `gcloud compute project-info describe` | EXACT (1 req) | EXACT | 557.93 | 4.40 | **126.8x** |
| `iam_services_billing/iam_sa_list` | `gcloud iam service-accounts list` | EXACT (1 req) | EXACT | 386.63 | 4.16 | **92.9x** |
| `iam_services_billing/iam_sa_describe` | `gcloud iam service-accounts describe runner@demo-proj.iam.gserviceaccount.com` | EXACT (1 req) | EXACT | 390.69 | 4.85 | **80.5x** |
| `iam_services_billing/iam_sa_keys_list` | `gcloud iam service-accounts keys list --iam-account=runner@demo-proj.iam.gserviceaccount.com` | EXACT (1 req) | EXACT | 400.77 | 4.31 | **93.0x** |
| `iam_services_billing/iam_roles_describe` | `gcloud iam roles describe roles/viewer` | EXACT (1 req) | EXACT | 411.57 | 4.89 | **84.2x** |
| `iam_services_billing/services_list` | `gcloud services list` | EXACT (1 req) | EXACT | 393.35 | 4.67 | **84.1x** |
| `iam_services_billing/billing_accounts_list` | `gcloud billing accounts list` | EXACT (1 req) | EXACT | 375.54 | 4.29 | **87.6x** |
| `iam_services_billing/billing_accounts_describe` | `gcloud billing accounts describe 012345-6789AB-CDEF01` | EXACT (1 req) | EXACT | 392.75 | 4.96 | **79.2x** |
| `iam_services_billing/billing_projects_describe` | `gcloud billing projects describe demo-proj` | EXACT (1 req) | EXACT | 388.59 | 4.96 | **78.4x** |
| `cloud_services/pubsub_topics_list` | `gcloud pubsub topics list` | EXACT (1 req) | EXACT | 393.63 | 5.23 | **75.2x** |
| `cloud_services/pubsub_topics_describe` | `gcloud pubsub topics describe events` | EXACT (1 req) | EXACT | 413.86 | 4.81 | **86.0x** |
| `cloud_services/pubsub_subscriptions_list` | `gcloud pubsub subscriptions list` | EXACT (1 req) | EXACT | 403.17 | 4.71 | **85.6x** |
| `cloud_services/secrets_list` | `gcloud secrets list` | EXACT (1 req) | EXACT | 396.39 | 4.20 | **94.3x** |
| `cloud_services/secrets_describe` | `gcloud secrets describe db-password` | EXACT (1 req) | EXACT | 425.41 | 4.84 | **87.9x** |
| `cloud_services/secrets_versions_list` | `gcloud secrets versions list db-password` | EXACT (1 req) | EXACT | 404.35 | 4.33 | **93.3x** |
| `cloud_services/secrets_versions_access` | `gcloud secrets versions access 1 --secret=db-password` | EXACT (1 req) | EXACT | 416.60 | 4.15 | **100.3x** |
| `cloud_services/dns_zones_list` | `gcloud dns managed-zones list` | EXACT (1 req) | EXACT | 402.02 | 4.16 | **96.7x** |
| `cloud_services/dns_zones_describe` | `gcloud dns managed-zones describe example-zone` | EXACT (1 req) | EXACT | 388.55 | 4.81 | **80.8x** |
| `cloud_services/kms_keyrings_list` | `gcloud kms keyrings list --location=global` | EXACT (1 req) | EXACT | 397.48 | 4.89 | **81.2x** |
| `cloud_services/kms_keys_list` | `gcloud kms keys list --location=global --keyring=prod-ring` | EXACT (1 req) | EXACT | 387.31 | 4.09 | **94.6x** |
| `cloud_services/sql_instances_list` | `gcloud sql instances list` | EXACT (1 req) | EXACT | 407.32 | 4.51 | **90.3x** |
| `cloud_services/sql_instances_describe` | `gcloud sql instances describe prod-pg` | EXACT (1 req) | EXACT | 409.07 | 5.09 | **80.4x** |
| `cloud_services/sql_databases_list` | `gcloud sql databases list --instance=prod-pg` | EXACT (1 req) | EXACT | 410.08 | 4.33 | **94.8x** |
| `cloud_services/artifacts_repos_list` | `gcloud artifacts repositories list --location=us-central1` | EXACT (1 req) | EXACT | 475.11 | 4.82 | **98.5x** |
| `cloud_services/builds_list` | `gcloud builds list` | EXACT (1 req) | EXACT | 479.07 | 4.11 | **116.5x** |
| `cloud_services/builds_describe` | `gcloud builds describe b-1001` | EXACT (1 req) | EXACT | 478.40 | 4.57 | **104.8x** |
| `cloud_services/container_clusters_list` | `gcloud container clusters list` | EXACT (1 req) | EXACT | 575.89 | 4.44 | **129.7x** |
| `cloud_services/container_clusters_describe` | `gcloud container clusters describe prod-cluster --region=us-central1` | EXACT (1 req) | EXACT | 566.43 | 6.09 | **93.0x** |
| `cloud_services/logging_logs_list` | `gcloud logging logs list` | EXACT (1 req) | EXACT | 381.52 | 4.53 | **84.2x** |
| `cloud_services/logging_sinks_list` | `gcloud logging sinks list` | EXACT (1 req) | EXACT | 400.70 | 3.62 | **110.5x** |
| `mutations_formats_errors/format_csv` | `gcloud projects list --format=csv(projectId,name)` | EXACT (1 req) | EXACT | 399.74 | 4.11 | **97.3x** |
| `mutations_formats_errors/format_yaml` | `gcloud projects list --format=yaml` | EXACT (1 req) | EXACT | 412.30 | 4.91 | **84.0x** |
| `mutations_formats_errors/format_none` | `gcloud projects list --format=none` | EXACT (1 req) | EXACT | 399.81 | 4.57 | **87.5x** |
| `mutations_formats_errors/compute_zones_uri` | `gcloud compute zones list --uri` | EXACT (1 req) | EXACT | 583.71 | 4.41 | **132.4x** |
| `mutations_formats_errors/compute_instances_filter_running` | `gcloud compute instances list --filter=status=RUNNING` | EXACT (1 req) | EXACT | 546.63 | 4.25 | **128.6x** |
| `mutations_formats_errors/compute_networks_json` | `gcloud compute networks list --format=json` | EXACT (1 req) | EXACT | 602.09 | 4.27 | **141.1x** |
| `mutations_formats_errors/pubsub_topics_create` | `gcloud pubsub topics create new-topic` | EXACT (1 req) | EXACT | 475.59 | 4.71 | **101.1x** |
| `mutations_formats_errors/pubsub_topics_delete` | `gcloud pubsub topics delete events` | EXACT (1 req) | EXACT | 408.27 | 4.48 | **91.2x** |
| `mutations_formats_errors/pubsub_topics_publish` | `gcloud pubsub topics publish events --message=hello-rust` | EXACT (1 req) | EXACT | 458.88 | 4.81 | **95.4x** |
| `mutations_formats_errors/iam_sa_create` | `gcloud iam service-accounts create ci-bot --display-name=CI Bot` | EXACT (1 req) | EXACT | 433.77 | 4.46 | **97.2x** |
| `mutations_formats_errors/iam_sa_delete` | `gcloud iam service-accounts delete runner@demo-proj.iam.gserviceaccount.com --quiet` | EXACT (1 req) | EXACT | 377.70 | 4.28 | **88.3x** |
| `mutations_formats_errors/projects_delete_quiet` | `gcloud projects delete beta-proj --quiet` | EXACT (1 req) | EXACT | 413.62 | 3.93 | **105.2x** |
| `mutations_formats_errors/projects_undelete` | `gcloud projects undelete demo-proj` | EXACT (1 req) | EXACT | 383.08 | 4.48 | **85.5x** |
| `mutations_formats_errors/error_404_project_not_found` | `gcloud projects describe does-not-exist-proj` | EXACT (1 req) | EXACT | 366.48 | 4.27 | **85.8x** |
| `declarative_yaml/workflows_list_declarative` | `gcloud workflows list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 401.38 | 4.46 | **90.0x** |
| `declarative_yaml/workflows_describe_declarative` | `gcloud workflows describe my-wf --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 410.75 | 5.02 | **81.8x** |
| `declarative_yaml/active_directory_domains_list_declarative` | `gcloud active-directory domains list --format=json` | EXACT (1 req) | EXACT | 402.98 | 4.83 | **83.5x** |
| `data_services/spanner_instances_list` | `gcloud spanner instances list --format=json` | EXACT (1 req) | EXACT | 394.87 | 4.06 | **97.3x** |
| `data_services/spanner_instances_describe` | `gcloud spanner instances describe prod-spanner` | EXACT (1 req) | EXACT | 412.07 | 4.79 | **86.0x** |
| `data_services/spanner_databases_list` | `gcloud spanner databases list --instance=prod-spanner --format=json` | EXACT (1 req) | EXACT | 416.37 | 4.07 | **102.4x** |
| `data_services/spanner_databases_describe` | `gcloud spanner databases describe orders --instance=prod-spanner` | EXACT (1 req) | EXACT | 417.99 | 4.64 | **90.1x** |
| `data_services/bigtable_instances_list` | `gcloud bigtable instances list --format=json` | EXACT (1 req) | EXACT | 375.56 | 4.40 | **85.4x** |
| `data_services/bigtable_instances_describe` | `gcloud bigtable instances describe bt-prod` | EXACT (1 req) | EXACT | 397.83 | 5.06 | **78.6x** |
| `data_services/bigtable_clusters_list` | `gcloud bigtable clusters list --format=json` | EXACT (1 req) | EXACT | 422.21 | 4.33 | **97.4x** |
| `data_services/firestore_databases_list` | `gcloud firestore databases list --format=json` | EXACT (1 req) | EXACT | 387.65 | 3.95 | **98.1x** |
| `data_services/firestore_databases_describe` | `gcloud firestore databases describe --database=(default)` | EXACT (1 req) | EXACT | 389.95 | 5.30 | **73.6x** |
| `data_services/alloydb_clusters_list` | `gcloud alloydb clusters list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 390.19 | 4.00 | **97.5x** |
| `data_services/alloydb_clusters_describe` | `gcloud alloydb clusters describe alloy-1 --region=us-central1` | EXACT (1 req) | EXACT | 403.91 | 5.00 | **80.8x** |
| `data_services/dataproc_clusters_list` | `gcloud dataproc clusters list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 445.60 | 4.53 | **98.4x** |
| `data_services/dataproc_clusters_describe` | `gcloud dataproc clusters describe spark-1 --region=us-central1` | EXACT (1 req) | EXACT | 403.94 | 4.72 | **85.7x** |
| `data_services/composer_environments_list` | `gcloud composer environments list --locations=us-central1 --format=json` | EXACT (1 req) | EXACT | 425.29 | 4.86 | **87.6x** |
| `data_services/scheduler_jobs_list` | `gcloud scheduler jobs list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 416.54 | 4.51 | **92.3x** |
| `data_services/scheduler_jobs_describe` | `gcloud scheduler jobs describe daily-backup --location=us-central1` | EXACT (1 req) | EXACT | 436.23 | 4.99 | **87.4x** |
| `platform_ai_security/tasks_queues_list` | `gcloud tasks queues list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 414.54 | 4.51 | **91.9x** |
| `platform_ai_security/tasks_queues_describe` | `gcloud tasks queues describe email-queue --location=us-central1` | EXACT (1 req) | EXACT | 407.86 | 4.94 | **82.6x** |
| `platform_ai_security/monitoring_policies_list` | `gcloud monitoring policies list --format=json` | EXACT (1 req) | EXACT | 399.13 | 4.31 | **92.6x** |
| `platform_ai_security/monitoring_channels_list_beta` | `gcloud beta monitoring channels list --format=json` | EXACT (1 req) | EXACT | 398.49 | 4.29 | **93.0x** |
| `platform_ai_security/deploy_pipelines_list` | `gcloud deploy delivery-pipelines list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 426.61 | 4.24 | **100.6x** |
| `platform_ai_security/eventarc_triggers_list` | `gcloud eventarc triggers list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 372.13 | 4.26 | **87.3x** |
| `platform_ai_security/redis_instances_list` | `gcloud redis instances list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 400.59 | 5.41 | **74.1x** |
| `platform_ai_security/redis_instances_describe` | `gcloud redis instances describe cache-1 --region=us-central1` | EXACT (1 req) | EXACT | 398.67 | 4.73 | **84.3x** |
| `platform_ai_security/memcache_instances_list` | `gcloud memcache instances list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 396.51 | 3.95 | **100.3x** |
| `platform_ai_security/filestore_instances_describe` | `gcloud filestore instances describe nfs-1 --zone=us-central1-a` | EXACT (1 req) | EXACT | 405.36 | 4.78 | **84.8x** |
| `platform_ai_security/app_describe` | `gcloud app describe` | EXACT (1 req) | EXACT | 415.62 | 4.80 | **86.6x** |
| `platform_ai_security/ai_custom_jobs_list` | `gcloud ai custom-jobs list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 465.17 | 5.09 | **91.3x** |
| `platform_ai_security/ai_models_list` | `gcloud ai models list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 445.35 | 4.29 | **103.8x** |
| `platform_ai_security/ai_endpoints_list` | `gcloud ai endpoints list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 462.98 | 4.12 | **112.5x** |
| `platform_ai_security/org_policies_list` | `gcloud org-policies list --project=demo-proj --format=json` | EXACT (1 req) | EXACT | 388.21 | 4.17 | **93.1x** |
| `platform_ai_security/privateca_pools_list` | `gcloud privateca pools list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 390.15 | 4.29 | **91.0x** |
| `platform_ai_security/api_gateway_apis_list` | `gcloud api-gateway apis list --format=json` | EXACT (1 req) | EXACT | 413.56 | 4.89 | **84.6x** |
| `storage_and_tracks/beta_projects_list` | `gcloud beta projects list` | EXACT (1 req) | EXACT | 387.12 | 4.33 | **89.4x** |
| `storage_and_tracks/alpha_projects_describe` | `gcloud alpha projects describe demo-proj` | EXACT (1 req) | EXACT | 448.17 | 5.09 | **88.0x** |
| `storage_and_tracks/beta_compute_zones_list` | `gcloud beta compute zones list` | EXACT (1 req) | EXACT | 610.47 | 4.17 | **146.4x** |
| `storage_and_tracks/container_clusters_get_credentials` | `gcloud container clusters get-credentials prod-cluster --region=us-central1` | EXACT (1 req) | EXACT | 559.13 | 4.19 | **133.5x** |
