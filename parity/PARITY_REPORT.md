# gcloud-rs Byte-for-Byte Parity & Benchmark Report

- **Upstream Google Cloud SDK**: `594.0.0` (`python/3.14.10`)
- **Parity Pass Rate**: **81/81** (100.0%)
- **Wire Byte-for-Byte Exact**: **69/69**
- **Speedup vs Python gcloud**: **median 99.3x** (mean 131.5x, max 340.7x; median Python `409.90ms` vs Rust `4.23ms`)

| Suite / Case | Command | Wire Parity | Output Parity | Python (ms) | Rust (ms) | Speedup |
|---|---|---|---|---:|---:|---:|
| `config/set_project` | `gcloud config set project demo-proj` | local | EXACT | 396.09 | 1.33 | **297.1x** |
| `config/get_value_project` | `gcloud config get-value project` | local | EXACT | 342.81 | 1.08 | **318.3x** |
| `config/get_project` | `gcloud config get core/project` | local | EXACT | 341.50 | 1.19 | **286.0x** |
| `config/get_value_unset` | `gcloud config get-value compute/zone` | local | EXACT | 345.73 | 1.10 | **314.9x** |
| `config/unset_project` | `gcloud config unset project` | local | EXACT | 346.58 | 1.34 | **257.7x** |
| `config/list_properties` | `gcloud config list` | local | EXACT | 394.92 | 1.16 | **340.7x** |
| `config/list_properties_json` | `gcloud config list --format=json` | local | EXACT | 386.98 | 1.17 | **331.0x** |
| `config/configurations_list` | `gcloud config configurations list` | local | EXACT | 369.75 | 1.09 | **338.9x** |
| `config/configurations_create` | `gcloud config configurations create staging` | local | EXACT | 382.45 | 1.38 | **278.1x** |
| `config/configurations_create_no_activate` | `gcloud config configurations create staging --no-activate` | local | EXACT | 377.85 | 1.50 | **251.4x** |
| `auth/print_access_token_from_file` | `gcloud auth print-access-token` | local | EXACT | 385.39 | 1.21 | **319.8x** |
| `auth/auth_list_empty` | `gcloud auth list` | local | EXACT | 363.15 | 1.10 | **328.6x** |
| `projects/list_default_table` | `gcloud projects list` | EXACT (1 req) | EXACT | 412.73 | 4.20 | **98.4x** |
| `projects/list_json` | `gcloud projects list --format=json` | EXACT (1 req) | EXACT | 392.96 | 4.77 | **82.3x** |
| `projects/list_value_projection` | `gcloud projects list --format=value(projectId,projectNumber)` | EXACT (1 req) | EXACT | 412.06 | 4.04 | **102.0x** |
| `projects/list_filter` | `gcloud projects list --filter=projectId=demo-proj` | EXACT (1 req) | EXACT | 412.60 | 4.20 | **98.3x** |
| `projects/list_sort_and_limit` | `gcloud projects list --sort-by=~projectId --limit=2` | EXACT (1 req) | EXACT | 414.40 | 4.17 | **99.4x** |
| `projects/list_paginated` | `gcloud projects list --page-size=2` | EXACT (1 req) | EXACT | 411.71 | 4.27 | **96.4x** |
| `projects/describe_project` | `gcloud projects describe demo-proj` | EXACT (1 req) | EXACT | 415.44 | 5.00 | **83.2x** |
| `projects/describe_project_json` | `gcloud projects describe demo-proj --format=json` | EXACT (1 req) | EXACT | 398.98 | 3.78 | **105.6x** |
| `projects/get_iam_policy` | `gcloud projects get-iam-policy demo-proj` | EXACT (1 req) | EXACT | 436.03 | 4.73 | **92.2x** |
| `projects/organizations_list` | `gcloud organizations list` | EXACT (1 req) | EXACT | 449.16 | 4.23 | **106.2x** |
| `projects/organizations_describe` | `gcloud organizations describe 111222333444` | EXACT (1 req) | EXACT | 392.35 | 4.70 | **83.5x** |
| `projects/folders_list` | `gcloud resource-manager folders list --organization=111222333444` | EXACT (1 req) | EXACT | 418.66 | 4.10 | **102.1x** |
| `projects/folders_describe` | `gcloud resource-manager folders describe 444555666` | EXACT (1 req) | EXACT | 394.34 | 5.72 | **69.0x** |
| `compute/instances_list` | `gcloud compute instances list` | EXACT (1 req) | EXACT | 614.51 | 4.11 | **149.7x** |
| `compute/instances_list_zonal` | `gcloud compute instances list --zones=us-central1-a` | EXACT (1 req) | EXACT | 591.00 | 4.51 | **131.0x** |
| `compute/instances_describe` | `gcloud compute instances describe web-1 --zone=us-central1-a` | EXACT (1 req) | EXACT | 586.42 | 5.16 | **113.6x** |
| `compute/zones_list` | `gcloud compute zones list` | EXACT (1 req) | EXACT | 595.36 | 4.22 | **141.0x** |
| `compute/zones_describe` | `gcloud compute zones describe us-central1-a` | EXACT (1 req) | EXACT | 558.48 | 4.72 | **118.2x** |
| `compute/regions_list` | `gcloud compute regions list` | EXACT (1 req) | EXACT | 593.99 | 4.12 | **144.3x** |
| `compute/networks_list` | `gcloud compute networks list` | EXACT (1 req) | EXACT | 628.27 | 4.07 | **154.3x** |
| `compute/networks_describe` | `gcloud compute networks describe default` | EXACT (1 req) | EXACT | 593.52 | 4.61 | **128.7x** |
| `compute/firewall_rules_describe` | `gcloud compute firewall-rules describe default-allow-ssh` | EXACT (1 req) | EXACT | 556.34 | 4.97 | **112.0x** |
| `compute/project_info_describe` | `gcloud compute project-info describe` | EXACT (1 req) | EXACT | 571.10 | 4.08 | **140.0x** |
| `iam_services_billing/iam_sa_list` | `gcloud iam service-accounts list` | EXACT (1 req) | EXACT | 406.10 | 4.15 | **97.8x** |
| `iam_services_billing/iam_sa_describe` | `gcloud iam service-accounts describe runner@demo-proj.iam.gserviceaccount.com` | EXACT (1 req) | EXACT | 394.79 | 5.34 | **74.0x** |
| `iam_services_billing/iam_sa_keys_list` | `gcloud iam service-accounts keys list --iam-account=runner@demo-proj.iam.gserviceaccount.com` | EXACT (1 req) | EXACT | 450.20 | 4.23 | **106.4x** |
| `iam_services_billing/iam_roles_describe` | `gcloud iam roles describe roles/viewer` | EXACT (1 req) | EXACT | 409.90 | 5.17 | **79.3x** |
| `iam_services_billing/services_list` | `gcloud services list` | EXACT (1 req) | EXACT | 403.24 | 4.09 | **98.7x** |
| `iam_services_billing/billing_accounts_list` | `gcloud billing accounts list` | EXACT (1 req) | EXACT | 398.95 | 4.28 | **93.3x** |
| `iam_services_billing/billing_accounts_describe` | `gcloud billing accounts describe 012345-6789AB-CDEF01` | EXACT (1 req) | EXACT | 365.87 | 4.80 | **76.2x** |
| `iam_services_billing/billing_projects_describe` | `gcloud billing projects describe demo-proj` | EXACT (1 req) | EXACT | 399.24 | 5.06 | **78.9x** |
| `cloud_services/pubsub_topics_list` | `gcloud pubsub topics list` | EXACT (1 req) | EXACT | 416.09 | 4.75 | **87.5x** |
| `cloud_services/pubsub_topics_describe` | `gcloud pubsub topics describe events` | EXACT (1 req) | EXACT | 422.50 | 4.66 | **90.7x** |
| `cloud_services/pubsub_subscriptions_list` | `gcloud pubsub subscriptions list` | EXACT (1 req) | EXACT | 408.48 | 5.17 | **79.1x** |
| `cloud_services/secrets_list` | `gcloud secrets list` | EXACT (1 req) | EXACT | 405.97 | 4.25 | **95.5x** |
| `cloud_services/secrets_describe` | `gcloud secrets describe db-password` | EXACT (1 req) | EXACT | 411.08 | 4.78 | **85.9x** |
| `cloud_services/secrets_versions_list` | `gcloud secrets versions list db-password` | EXACT (1 req) | EXACT | 393.83 | 4.08 | **96.4x** |
| `cloud_services/secrets_versions_access` | `gcloud secrets versions access 1 --secret=db-password` | EXACT (1 req) | EXACT | 403.75 | 4.14 | **97.6x** |
| `cloud_services/dns_zones_list` | `gcloud dns managed-zones list` | EXACT (1 req) | EXACT | 399.18 | 4.02 | **99.3x** |
| `cloud_services/dns_zones_describe` | `gcloud dns managed-zones describe example-zone` | EXACT (1 req) | EXACT | 396.13 | 4.66 | **85.0x** |
| `cloud_services/kms_keyrings_list` | `gcloud kms keyrings list --location=global` | EXACT (1 req) | EXACT | 390.93 | 4.11 | **95.2x** |
| `cloud_services/kms_keys_list` | `gcloud kms keys list --location=global --keyring=prod-ring` | EXACT (1 req) | EXACT | 411.99 | 4.25 | **96.8x** |
| `cloud_services/sql_instances_list` | `gcloud sql instances list` | EXACT (1 req) | EXACT | 419.31 | 3.82 | **109.9x** |
| `cloud_services/sql_instances_describe` | `gcloud sql instances describe prod-pg` | EXACT (1 req) | EXACT | 400.32 | 4.96 | **80.8x** |
| `cloud_services/sql_databases_list` | `gcloud sql databases list --instance=prod-pg` | EXACT (1 req) | EXACT | 410.05 | 4.16 | **98.7x** |
| `cloud_services/artifacts_repos_list` | `gcloud artifacts repositories list --location=us-central1` | EXACT (1 req) | EXACT | 482.43 | 4.24 | **113.8x** |
| `cloud_services/builds_list` | `gcloud builds list` | EXACT (1 req) | EXACT | 483.55 | 4.27 | **113.2x** |
| `cloud_services/builds_describe` | `gcloud builds describe b-1001` | EXACT (1 req) | EXACT | 478.60 | 5.00 | **95.7x** |
| `cloud_services/container_clusters_list` | `gcloud container clusters list` | EXACT (1 req) | EXACT | 573.71 | 4.34 | **132.1x** |
| `cloud_services/container_clusters_describe` | `gcloud container clusters describe prod-cluster --region=us-central1` | EXACT (1 req) | EXACT | 561.96 | 4.59 | **122.3x** |
| `cloud_services/logging_logs_list` | `gcloud logging logs list` | EXACT (1 req) | EXACT | 384.40 | 4.32 | **88.9x** |
| `cloud_services/logging_sinks_list` | `gcloud logging sinks list` | EXACT (1 req) | EXACT | 419.20 | 4.20 | **99.9x** |
| `mutations_formats_errors/format_csv` | `gcloud projects list --format=csv(projectId,name)` | EXACT (1 req) | EXACT | 404.72 | 3.75 | **107.8x** |
| `mutations_formats_errors/format_yaml` | `gcloud projects list --format=yaml` | EXACT (1 req) | EXACT | 399.60 | 5.83 | **68.6x** |
| `mutations_formats_errors/format_none` | `gcloud projects list --format=none` | EXACT (1 req) | EXACT | 395.71 | 4.12 | **96.0x** |
| `mutations_formats_errors/compute_zones_uri` | `gcloud compute zones list --uri` | EXACT (1 req) | EXACT | 582.83 | 4.78 | **121.9x** |
| `mutations_formats_errors/compute_instances_filter_running` | `gcloud compute instances list --filter=status=RUNNING` | EXACT (1 req) | EXACT | 564.27 | 4.39 | **128.5x** |
| `mutations_formats_errors/compute_networks_json` | `gcloud compute networks list --format=json` | EXACT (1 req) | EXACT | 592.78 | 4.61 | **128.5x** |
| `mutations_formats_errors/pubsub_topics_create` | `gcloud pubsub topics create new-topic` | EXACT (1 req) | EXACT | 466.59 | 4.67 | **99.9x** |
| `mutations_formats_errors/pubsub_topics_delete` | `gcloud pubsub topics delete events` | EXACT (1 req) | EXACT | 399.94 | 4.19 | **95.5x** |
| `mutations_formats_errors/pubsub_topics_publish` | `gcloud pubsub topics publish events --message=hello-rust` | EXACT (1 req) | EXACT | 463.76 | 4.80 | **96.7x** |
| `mutations_formats_errors/iam_sa_create` | `gcloud iam service-accounts create ci-bot --display-name=CI Bot` | EXACT (1 req) | EXACT | 430.94 | 4.13 | **104.4x** |
| `mutations_formats_errors/iam_sa_delete` | `gcloud iam service-accounts delete runner@demo-proj.iam.gserviceaccount.com --quiet` | EXACT (1 req) | EXACT | 385.80 | 4.09 | **94.3x** |
| `mutations_formats_errors/projects_delete_quiet` | `gcloud projects delete beta-proj --quiet` | EXACT (1 req) | EXACT | 415.07 | 4.41 | **94.1x** |
| `mutations_formats_errors/projects_undelete` | `gcloud projects undelete demo-proj` | EXACT (1 req) | EXACT | 412.49 | 4.23 | **97.4x** |
| `mutations_formats_errors/error_404_project_not_found` | `gcloud projects describe does-not-exist-proj` | EXACT (1 req) | EXACT | 356.51 | 4.21 | **84.7x** |
| `declarative_yaml/workflows_list_declarative` | `gcloud workflows list --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 384.60 | 4.61 | **83.4x** |
| `declarative_yaml/workflows_describe_declarative` | `gcloud workflows describe my-wf --location=us-central1 --format=json` | EXACT (1 req) | EXACT | 404.16 | 4.64 | **87.0x** |
| `declarative_yaml/active_directory_domains_list_declarative` | `gcloud active-directory domains list --format=json` | EXACT (1 req) | EXACT | 394.62 | 4.84 | **81.5x** |
