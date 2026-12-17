# gcloud-rs Byte-for-Byte Parity & Benchmark Report

- **Upstream Google Cloud SDK**: `594.0.0` (`python/3.14.10`)
- **Parity Pass Rate**: **118/118** (100.0%)
- **Wire Byte-for-Byte Exact**: **106/106**
- **Speedup vs Python gcloud**: **median 96.9x** (mean 120.9x, max 382.2x; median Python `410.16ms` vs Rust `4.31ms`)

| Suite / Case | Command | Wire Parity | Output Parity | Python (ms) | Rust (ms) | Speedup |
|---|---|---|---|---:|---:|---:|
| `config/set_project` | `gcloud config set project demo-proj` | local | EXACT | 394.46 | 2.69 | **146.7x** |
| `config/get_value_project` | `gcloud config get-value project` | local | EXACT | 362.99 | 1.07 | **338.6x** |
| `config/get_project` | `gcloud config get core/project` | local | EXACT | 333.59 | 1.14 | **293.1x** |
| `config/get_value_unset` | `gcloud config get-value compute/zone` | local | EXACT | 326.83 | 0.97 | **335.6x** |
| `config/unset_project` | `gcloud config unset project` | local | EXACT | 334.79 | 1.23 | **272.9x** |
| `config/list_properties` | `gcloud config list` | local | EXACT | 387.18 | 1.16 | **334.6x** |
| `config/list_properties_json` | `gcloud config list --format=json` | local | EXACT | 373.76 | 1.16 | **322.8x** |
| `config/configurations_list` | `gcloud config configurations list` | local | EXACT | 361.96 | 1.10 | **329.7x** |
| `config/configurations_create` | `gcloud config configurations create staging` | local | EXACT | 384.91 | 1.01 | **382.2x** |
| `config/configurations_create_no_activate` | `gcloud config configurations create staging --no-activate` | local | EXACT | 369.65 | 1.62 | **227.8x** |
| `auth/print_access_token_from_file` | `gcloud auth print-access-token` | local | EXACT | 385.80 | 1.11 | **348.2x** |
| `auth/auth_list_empty` | `gcloud auth list` | local | EXACT | 362.37 | 1.19 | **305.3x** |
| `projects/list_default_table` | `gcloud projects list` | EXACT (1 req) | EXACT | 407.13 | 4.27 | **95.4x** |
| `projects/list_json` | `gcloud projects list --format=json` | EXACT (1 req) | EXACT | 412.16 | 4.25 | **96.9x** |
| `projects/list_value_projection` | `gcloud projects list --format=value(projectId,projectNumber)` | EXACT (1 req) | EXACT | 393.12 | 4.49 | **87.6x** |
| `projects/list_filter` | `gcloud projects list --filter=projectId=demo-proj` | EXACT (1 req) | EXACT | 423.12 | 4.49 | **94.2x** |
| `projects/list_sort_and_limit` | `gcloud projects list --sort-by=~projectId --limit=2` | EXACT (1 req) | EXACT | 416.51 | 4.06 | **102.7x** |
| `projects/list_paginated` | `gcloud projects list --page-size=2` | EXACT (1 req) | EXACT | 409.72 | 4.29 | **95.6x** |
| `projects/describe_project` | `gcloud projects describe demo-proj` | EXACT (1 req) | EXACT | 404.58 | 4.43 | **91.3x** |
| `projects/describe_project_json` | `gcloud projects describe demo-proj --format=json` | EXACT (1 req) | EXACT | 398.44 | 4.21 | **94.7x** |
| `projects/get_iam_policy` | `gcloud projects get-iam-policy demo-proj` | EXACT (1 req) | EXACT | 439.75 | 4.99 | **88.1x** |
| `projects/organizations_list` | `gcloud organizations list` | EXACT (1 req) | EXACT | 437.42 | 4.35 | **100.5x** |
| `projects/organizations_describe` | `gcloud organizations describe 111222333444` | EXACT (1 req) | EXACT | 411.38 | 4.65 | **88.4x** |
| `projects/folders_list` | `gcloud resource-manager folders list --organization=111222333444` | EXACT (1 req) | EXACT | 401.98 | 4.08 | **98.5x** |
| `projects/folders_describe` | `gcloud resource-manager folders describe 444555666` | EXACT (1 req) | EXACT | 401.43 | 4.90 | **81.9x** |
| `compute/instances_list` | `gcloud compute instances list` | EXACT (1 req) | EXACT | 603.07 | 4.26 | **141.6x** |
| `compute/instances_list_zonal` | `gcloud compute instances list --zones=us-central1-a` | EXACT (1 req) | EXACT | 581.52 | 3.60 | **161.8x** |
| `compute/instances_describe` | `gcloud compute instances describe web-1 --zone=us-central1-a` | EXACT (1 req) | EXACT | 613.86 | 5.03 | **122.2x** |
| `compute/zones_list` | `gcloud compute zones list` | EXACT (1 req) | EXACT | 604.56 | 4.11 | **147.1x** |
| `compute/zones_describe` | `gcloud compute zones describe us-central1-a` | EXACT (1 req) | EXACT | 549.41 | 4.85 | **113.2x** |
| `compute/regions_list` | `gcloud compute regions list` | EXACT (1 req) | EXACT | 594.84 | 4.17 | **142.8x** |
| `compute/networks_list` | `gcloud compute networks list` | EXACT (1 req) | EXACT | 625.71 | 4.27 | **146.4x** |
| `compute/networks_describe` | `gcloud compute networks describe default` | EXACT (1 req) | EXACT | 586.44 | 4.90 | **119.7x** |
| `compute/firewall_rules_describe` | `gcloud compute firewall-rules describe default-allow-ssh` | EXACT (1 req) | EXACT | 553.23 | 4.65 | **119.0x** |
| `compute/project_info_describe` | `gcloud compute project-info describe` | EXACT (1 req) | EXACT | 580.11 | 4.88 | **118.9x** |
| `iam_services_billing/iam_sa_list` | `gcloud iam service-accounts list` | EXACT (1 req) | EXACT | 391.49 | 4.38 | **89.4x** |
| `iam_services_billing/iam_sa_describe` | `gcloud iam service-accounts describe runner@demo-proj.iam.gserviceaccount.com` | EXACT (1 req) | EXACT | 428.74 | 4.98 | **86.0x** |
| `iam_services_billing/iam_sa_keys_list` | `gcloud iam service-accounts keys list --iam-account=runner@demo-proj.iam.gserviceaccount.com` | EXACT (1 req) | EXACT | 399.41 | 4.53 | **88.3x** |
| `iam_services_billing/iam_roles_describe` | `gcloud iam roles describe roles/viewer` | EXACT (1 req) | EXACT | 405.34 | 4.48 | **90.4x** |
| `iam_services_billing/services_list` | `gcloud services list` | EXACT (1 req) | EXACT | 393.78 | 4.46 | **88.3x** |
| `iam_services_billing/billing_accounts_list` | `gcloud billing accounts list` | EXACT (1 req) | EXACT | 384.13 | 4.07 | **94.4x** |
| `iam_services_billing/billing_accounts_describe` | `gcloud billing accounts describe 012345-6789AB-CDEF01` | EXACT (1 req) | EXACT | 379.50 | 4.73 | **80.2x** |
| `iam_services_billing/billing_projects_describe` | `gcloud billing projects describe demo-proj` | EXACT (1 req) | EXACT | 397.21 | 4.13 | **96.2x** |
| `cloud_services/pubsub_topics_list` | `gcloud pubsub topics list` | EXACT (1 req) | EXACT | 397.62 | 5.28 | **75.4x** |
| `cloud_services/pubsub_topics_describe` | `gcloud pubsub topics describe events` | EXACT (1 req) | EXACT | 414.78 | 4.78 | **86.7x** |
| `cloud_services/pubsub_subscriptions_list` | `gcloud pubsub subscriptions list` | EXACT (1 req) | EXACT | 408.69 | 4.03 | **101.4x** |
| `cloud_services/secrets_list` | `gcloud secrets list` | EXACT (1 req) | EXACT | 399.16 | 4.35 | **91.8x** |
| `cloud_services/secrets_describe` | `gcloud secrets describe db-password` | EXACT (1 req) | EXACT | 410.07 | 4.81 | **85.2x** |
| `cloud_services/secrets_versions_list` | `gcloud secrets versions list db-password` | EXACT (1 req) | EXACT | 412.25 | 4.22 | **97.7x** |
| `cloud_services/secrets_versions_access` | `gcloud secrets versions access 1 --secret=db-password` | EXACT (1 req) | EXACT | 399.88 | 4.30 | **93.0x** |
| `cloud_services/dns_zones_list` | `gcloud dns managed-zones list` | EXACT (1 req) | EXACT | 395.62 | 4.26 | **92.8x** |
| `cloud_services/dns_zones_describe` | `gcloud dns managed-zones describe example-zone` | EXACT (1 req) | EXACT | 381.97 | 4.59 | **83.1x** |
| `cloud_services/kms_keyrings_list` | `gcloud kms keyrings list --location=global` | EXACT (1 req) | EXACT | 401.36 | 4.09 | **98.1x** |
| `cloud_services/kms_keys_list` | `gcloud kms keys list --location=global --keyring=prod-ring` | EXACT (1 req) | EXACT | 409.29 | 4.12 | **99.3x** |
| `cloud_services/sql_instances_list` | `gcloud sql instances list` | EXACT (1 req) | EXACT | 406.26 | 4.06 | **100.1x** |
| `cloud_services/sql_instances_describe` | `gcloud sql instances describe prod-pg` | EXACT (1 req) | EXACT | 397.14 | 5.36 | **74.1x** |
| `cloud_services/sql_databases_list` | `gcloud sql databases list --instance=prod-pg` | EXACT (1 req) | EXACT | 419.18 | 4.37 | **95.9x** |
| `cloud_services/artifacts_repos_list` | `gcloud artifacts repositories list --location=us-central1` | EXACT (1 req) | EXACT | 481.69 | 4.32 | **111.6x** |
| `cloud_services/builds_list` | `gcloud builds list` | EXACT (1 req) | EXACT | 492.01 | 4.00 | **123.1x** |
| `cloud_services/builds_describe` | `gcloud builds describe b-1001` | EXACT (1 req) | EXACT | 490.74 | 5.40 | **90.9x** |
| `cloud_services/container_clusters_list` | `gcloud container clusters list` | EXACT (1 req) | EXACT | 576.07 | 4.20 | **137.3x** |
| `cloud_services/container_clusters_describe` | `gcloud container clusters describe prod-cluster --region=us-central1` | EXACT (1 req) | EXACT | 569.99 | 4.98 | **114.5x** |
| `cloud_services/logging_logs_list` | `gcloud logging logs list` | EXACT (1 req) | EXACT | 395.55 | 4.23 | **93.4x** |
| `cloud_services/logging_sinks_list` | `gcloud logging sinks list` | EXACT (1 req) | EXACT | 420.12 | 4.46 | **94.2x** |
| `mutations_formats_errors/format_csv` | `gcloud projects list --format=csv(projectId,name)` | EXACT (1 req) | EXACT | 400.48 | 4.14 | **96.8x** |
| `mutations_formats_errors/format_yaml` | `gcloud projects list --format=yaml` | EXACT (1 req) | EXACT | 397.83 | 5.72 | **69.6x** |
| `mutations_formats_errors/format_none` | `gcloud projects list --format=none` | EXACT (1 req) | EXACT | 439.04 | 4.48 | **98.1x** |
| `mutations_formats_errors/compute_zones_uri` | `gcloud compute zones list --uri` | EXACT (1 req) | EXACT | 588.41 | 4.32 | **136.1x** |
| `mutations_formats_errors/compute_instances_filter_running` | `gcloud compute instances list --filter=status=RUNNING` | EXACT (1 req) | EXACT | 560.73 | 4.30 | **130.3x** |
| `mutations_formats_errors/compute_networks_json` | `gcloud compute networks list --format=json` | EXACT (1 req) | EXACT | 625.04 | 4.27 | **146.3x** |
| `mutations_formats_errors/pubsub_topics_create` | `gcloud pubsub topics create new-topic` | EXACT (1 req) | EXACT | 464.76 | 4.85 | **95.8x** |
| `mutations_formats_errors/pubsub_topics_delete` | `gcloud pubsub topics delete events` | EXACT (1 req) | EXACT | 407.20 | 4.38 | **93.0x** |
| `mutations_formats_errors/pubsub_topics_publish` | `gcloud pubsub topics publish events --message=hello-rust` | EXACT (1 req) | EXACT | 458.10 | 4.81 | **95.3x** |
| `mutations_formats_errors/iam_sa_create` | `gcloud iam service-accounts create ci-bot --display-name=CI Bot` | EXACT (1 req) | EXACT | 382.60 | 4.06 | **94.2x** |
| `mutations_formats_errors/iam_sa_delete` | `gcloud iam service-accounts delete runner@demo-proj.iam.gserviceaccount.com --quiet` | EXACT (1 req) | EXACT | 387.49 | 3.96 | **97.8x** |
| `mutations_formats_errors/projects_delete_quiet` | `gcloud projects delete beta-proj --quiet` | EXACT (1 req) | EXACT | 411.09 | 4.08 | **100.8x** |
| `mutations_formats_errors/projects_undelete` | `gcloud projects undelete demo-proj` | EXACT (1 req) | EXACT | 441.55 | 4.00 | **110.3x** |
| `mutations_formats_errors/error_404_project_not_found` | `gcloud projects describe does-not-exist-proj` | EXACT (1 req) | EXACT | 364.91 | 4.40 | **83.0x** |
| `declarative_yaml/workflows_list_declarative` | `gcloud workflows list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 386.46 | 4.86 | **79.5x** |
| `declarative_yaml/workflows_describe_declarative` | `gcloud workflows describe my-wf --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 409.86 | 4.59 | **89.3x** |
| `declarative_yaml/active_directory_domains_list_declarative` | `gcloud active-directory domains list --format=json` | EXACT (1 req) | EXACT | 412.16 | 5.35 | **77.1x** |
| `data_services/spanner_instances_list` | `gcloud spanner instances list --format=json` | EXACT (1 req) | EXACT | 414.31 | 4.25 | **97.5x** |
| `data_services/spanner_instances_describe` | `gcloud spanner instances describe prod-spanner` | EXACT (1 req) | EXACT | 415.92 | 5.45 | **76.3x** |
| `data_services/spanner_databases_list` | `gcloud spanner databases list --instance=prod-spanner --format=json` | EXACT (1 req) | EXACT | 410.03 | 4.61 | **88.9x** |
| `data_services/spanner_databases_describe` | `gcloud spanner databases describe orders --instance=prod-spanner` | EXACT (1 req) | EXACT | 400.20 | 4.81 | **83.2x** |
| `data_services/bigtable_instances_list` | `gcloud bigtable instances list --format=json` | EXACT (1 req) | EXACT | 386.64 | 4.05 | **95.4x** |
| `data_services/bigtable_instances_describe` | `gcloud bigtable instances describe bt-prod` | EXACT (1 req) | EXACT | 381.38 | 4.69 | **81.3x** |
| `data_services/bigtable_clusters_list` | `gcloud bigtable clusters list --format=json` | EXACT (1 req) | EXACT | 422.14 | 4.06 | **104.1x** |
| `data_services/firestore_databases_list` | `gcloud firestore databases list --format=json` | EXACT (1 req) | EXACT | 379.44 | 4.27 | **88.9x** |
| `data_services/firestore_databases_describe` | `gcloud firestore databases describe --database=(default)` | EXACT (1 req) | EXACT | 388.73 | 4.46 | **87.2x** |
| `data_services/alloydb_clusters_list` | `gcloud alloydb clusters list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 391.07 | 4.53 | **86.3x** |
| `data_services/alloydb_clusters_describe` | `gcloud alloydb clusters describe alloy-1 --region=us-central1` | EXACT (1 req) | EXACT | 406.18 | 4.22 | **96.2x** |
| `data_services/dataproc_clusters_list` | `gcloud dataproc clusters list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 439.12 | 4.29 | **102.5x** |
| `data_services/dataproc_clusters_describe` | `gcloud dataproc clusters describe spark-1 --region=us-central1` | EXACT (1 req) | EXACT | 406.39 | 4.04 | **100.6x** |
| `data_services/composer_environments_list` | `gcloud composer environments list --locations=us-central1 --format=json` | EXACT (1 req) | EXACT | 417.41 | 4.17 | **100.1x** |
| `data_services/scheduler_jobs_list` | `gcloud scheduler jobs list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 440.01 | 3.64 | **120.8x** |
| `data_services/scheduler_jobs_describe` | `gcloud scheduler jobs describe daily-backup --location=us-central1` | EXACT (1 req) | EXACT | 441.50 | 4.53 | **97.5x** |
| `platform_ai_security/tasks_queues_list` | `gcloud tasks queues list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 422.40 | 4.44 | **95.1x** |
| `platform_ai_security/tasks_queues_describe` | `gcloud tasks queues describe email-queue --location=us-central1` | EXACT (1 req) | EXACT | 417.54 | 4.75 | **88.0x** |
| `platform_ai_security/monitoring_policies_list` | `gcloud monitoring policies list --format=json` | EXACT (1 req) | EXACT | 412.99 | 4.12 | **100.1x** |
| `platform_ai_security/monitoring_channels_list_beta` | `gcloud beta monitoring channels list --format=json` | EXACT (1 req) | EXACT | 416.20 | 4.31 | **96.6x** |
| `platform_ai_security/deploy_pipelines_list` | `gcloud deploy delivery-pipelines list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 425.30 | 4.37 | **97.3x** |
| `platform_ai_security/eventarc_triggers_list` | `gcloud eventarc triggers list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 389.28 | 3.94 | **98.9x** |
| `platform_ai_security/redis_instances_list` | `gcloud redis instances list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 427.63 | 4.45 | **96.2x** |
| `platform_ai_security/redis_instances_describe` | `gcloud redis instances describe cache-1 --region=us-central1` | EXACT (1 req) | EXACT | 413.06 | 4.61 | **89.6x** |
| `platform_ai_security/memcache_instances_list` | `gcloud memcache instances list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 410.16 | 4.55 | **90.1x** |
| `platform_ai_security/filestore_instances_describe` | `gcloud filestore instances describe nfs-1 --zone=us-central1-a` | EXACT (1 req) | EXACT | 419.32 | 4.82 | **87.1x** |
| `platform_ai_security/app_describe` | `gcloud app describe` | EXACT (1 req) | EXACT | 430.97 | 4.96 | **86.9x** |
| `platform_ai_security/ai_custom_jobs_list` | `gcloud ai custom-jobs list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 507.08 | 4.24 | **119.7x** |
| `platform_ai_security/ai_models_list` | `gcloud ai models list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 471.41 | 4.11 | **114.6x** |
| `platform_ai_security/ai_endpoints_list` | `gcloud ai endpoints list --region=us-central1 --format=json` | EXACT (1 req) | EXACT | 479.31 | 4.13 | **116.1x** |
| `platform_ai_security/org_policies_list` | `gcloud org-policies list --project=demo-proj --format=json` | EXACT (1 req) | EXACT | 386.35 | 4.09 | **94.6x** |
| `platform_ai_security/privateca_pools_list` | `gcloud privateca pools list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 388.33 | 3.74 | **103.9x** |
| `platform_ai_security/api_gateway_apis_list` | `gcloud api-gateway apis list --format=json` | EXACT (1 req) | EXACT | 426.83 | 4.17 | **102.3x** |
| `storage_and_tracks/beta_projects_list` | `gcloud beta projects list` | EXACT (1 req) | EXACT | 419.03 | 4.54 | **92.4x** |
| `storage_and_tracks/alpha_projects_describe` | `gcloud alpha projects describe demo-proj` | EXACT (1 req) | EXACT | 405.61 | 4.74 | **85.5x** |
| `storage_and_tracks/beta_compute_zones_list` | `gcloud beta compute zones list` | EXACT (1 req) | EXACT | 616.61 | 4.38 | **140.6x** |
| `storage_and_tracks/container_clusters_get_credentials` | `gcloud container clusters get-credentials prod-cluster --region=us-central1` | EXACT (1 req) | EXACT | 552.53 | 4.31 | **128.1x** |
