use base64::Engine;
use indexmap::IndexMap;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Mutex;

#[derive(Debug, Clone)]
pub struct MockHttpResponse {
    pub status: u16,
    pub content_type: String,
    pub body: Vec<u8>,
    pub extra_headers: Vec<(String, String)>,
}

impl MockHttpResponse {
    pub fn json(status: u16, val: &Value) -> Self {
        Self {
            status,
            content_type: "application/json; charset=UTF-8".to_string(),
            body: serde_json::to_vec(val).unwrap_or_default(),
            extra_headers: Vec::new(),
        }
    }

    pub fn raw(status: u16, content_type: &str, body: Vec<u8>) -> Self {
        Self {
            status,
            content_type: content_type.to_string(),
            body,
            extra_headers: Vec::new(),
        }
    }

    pub fn with_header(mut self, name: &str, value: &str) -> Self {
        self.extra_headers
            .push((name.to_string(), value.to_string()));
        self
    }

    pub fn not_found(msg: &str) -> Self {
        Self::json(
            404,
            &json!({
                "error": {
                    "code": 404,
                    "message": msg,
                    "status": "NOT_FOUND"
                }
            }),
        )
    }

    /// Real-world Google Cloud HTTP 429 quota exceeded response with Retry-After header.
    pub fn quota_429(service: &str) -> Self {
        Self::json(
            429,
            &json!({
                "error": {
                    "code": 429,
                    "message": format!("Quota exceeded for quota metric 'Read requests' and limit 'Read requests per minute' of service '{service}' for consumer 'project_number:32555940559'."),
                    "status": "RESOURCE_EXHAUSTED",
                    "details": [{
                        "@type": "type.googleapis.com/google.rpc.ErrorInfo",
                        "reason": "RATE_LIMIT_EXCEEDED",
                        "domain": "googleapis.com",
                        "metadata": {
                            "service": service,
                            "consumer": "projects/32555940559"
                        }
                    }]
                }
            }),
        )
        .with_header("Retry-After", "1")
    }

    /// Real-world Google Cloud transient HTTP 503 Service Unavailable response.
    pub fn unavailable_503(service: &str) -> Self {
        Self::json(
            503,
            &json!({
                "error": {
                    "code": 503,
                    "message": format!("The service '{service}' is currently unavailable. Please try again."),
                    "status": "UNAVAILABLE"
                }
            }),
        )
    }

    /// Real-world Google Cloud HTTP 400 FAILED_PRECONDITION billing disabled error (e.g. Cloud KMS).
    pub fn billing_disabled_400(project_number: &str) -> Self {
        Self::json(
            400,
            &json!({
                "error": {
                    "code": 400,
                    "message": format!("Billing is disabled for project {project_number}. Enable it by visiting https://console.cloud.google.com/billing/projects and associating your project with a billing account."),
                    "status": "FAILED_PRECONDITION",
                    "details": [{
                        "@type": "type.googleapis.com/google.rpc.PreconditionFailure",
                        "violations": [{
                            "type": "BILLING_DISABLED",
                            "subject": project_number
                        }]
                    }]
                }
            }),
        )
    }

    /// Real-world Google Cloud HTTP 403 PERMISSION_DENIED billing disabled error (e.g. AlloyDB, Vertex AI, Storage).
    pub fn billing_disabled_403(project: &str, service: &str) -> Self {
        Self::json(
            403,
            &json!({
                "error": {
                    "code": 403,
                    "message": format!("This API method requires billing to be enabled. Please enable billing on project #{project} by visiting https://console.developers.google.com/billing/enable?project={project} then retry."),
                    "status": "PERMISSION_DENIED",
                    "details": [{
                        "@type": "type.googleapis.com/google.rpc.ErrorInfo",
                        "reason": "BILLING_DISABLED",
                        "domain": "googleapis.com",
                        "metadata": {
                            "consumer": format!("projects/{project}"),
                            "service": service
                        }
                    }]
                }
            }),
        )
    }
}

#[derive(Debug, Clone)]
pub struct MockGcpState {
    pub projects: BTreeMap<String, Value>,
    pub organizations: BTreeMap<String, Value>,
    pub folders: BTreeMap<String, Value>,
    pub liens: Vec<Value>,
    pub instances: BTreeMap<(String, String, String), Value>, // (project, zone, name)
    pub zones: Vec<Value>,
    pub regions: Vec<Value>,
    pub disks: Vec<Value>,
    pub networks: Vec<Value>,
    pub subnetworks: Vec<Value>,
    pub firewalls: Vec<Value>,
    pub addresses: Vec<Value>,
    pub machine_types: Vec<Value>,
    pub compute_ops: Vec<Value>,
    pub buckets: BTreeMap<String, Value>,
    pub objects: BTreeMap<(String, String), (Value, Vec<u8>)>,
    pub service_accounts: BTreeMap<String, Value>,
    pub sa_keys: BTreeMap<String, Vec<Value>>,
    pub roles: BTreeMap<String, Value>,
    pub services: BTreeMap<String, Value>,
    pub billing_accounts: BTreeMap<String, Value>,
    pub run_services: BTreeMap<String, Value>,
    pub run_jobs: Vec<Value>,
    pub gke_clusters: BTreeMap<String, Value>,
    pub pubsub_topics: BTreeMap<String, Value>,
    pub pubsub_subscriptions: BTreeMap<String, Value>,
    pub secrets: BTreeMap<String, Value>,
    pub secret_versions: BTreeMap<(String, String), (Value, Vec<u8>)>,
    pub logs: Vec<String>,
    pub log_entries: Vec<Value>,
    pub log_sinks: Vec<Value>,
    pub dns_zones: BTreeMap<String, Value>,
    pub dns_rrsets: BTreeMap<String, Vec<Value>>,
    pub kms_keyrings: Vec<Value>,
    pub kms_keys: Vec<Value>,
    pub sql_instances: BTreeMap<String, Value>,
    pub sql_databases: BTreeMap<String, Vec<Value>>,
    pub ar_repos: BTreeMap<String, Value>,
    pub builds: BTreeMap<String, Value>,
    pub functions: BTreeMap<String, Value>,
    /// Deterministic per-run fault injection counters (reset before every client run)
    pub fault_counters: BTreeMap<String, usize>,
}

impl Default for MockGcpState {
    fn default() -> Self {
        Self::seeded()
    }
}

impl MockGcpState {
    /// Deterministic seeded GCP world state for reproducible parity testing.
    pub fn seeded() -> Self {
        let mut projects = BTreeMap::new();
        projects.insert(
            "demo-proj".into(),
            json!({
                "projectNumber": "123456789012",
                "projectId": "demo-proj",
                "lifecycleState": "ACTIVE",
                "name": "Demo Project",
                "createTime": "2025-01-15T10:00:00.000Z"
            }),
        );
        projects.insert(
            "alpha-proj".into(),
            json!({
                "projectNumber": "987654321098",
                "projectId": "alpha-proj",
                "lifecycleState": "ACTIVE",
                "name": "Alpha Project",
                "createTime": "2025-02-01T12:00:00.000Z"
            }),
        );
        projects.insert(
            "beta-proj".into(),
            json!({
                "projectNumber": "555666777888",
                "projectId": "beta-proj",
                "lifecycleState": "ACTIVE",
                "name": "Beta Project",
                "createTime": "2025-03-10T08:30:00.000Z"
            }),
        );

        let mut organizations = BTreeMap::new();
        organizations.insert(
            "111222333444".into(),
            json!({
                "name": "organizations/111222333444",
                "displayName": "example.com",
                "owner": {"directoryCustomerId": "C01234567"},
                "lifecycleState": "ACTIVE"
            }),
        );

        let mut folders = BTreeMap::new();
        folders.insert(
            "444555666".into(),
            json!({
                "name": "folders/444555666",
                "parent": "organizations/111222333444",
                "displayName": "engineering",
                "lifecycleState": "ACTIVE"
            }),
        );

        let liens = vec![json!({
            "name": "liens/p123456789012-l1",
            "parent": "projects/demo-proj",
            "origin": "prod-lock",
            "reason": "Protect production project",
            "restrictions": ["resourcemanager.projects.delete"]
        })];

        let mut instances = BTreeMap::new();
        instances.insert(
            ("demo-proj".into(), "us-central1-a".into(), "web-1".into()),
            json!({
                "id": "1000001",
                "name": "web-1",
                "zone": "https://www.googleapis.com/compute/v1/projects/demo-proj/zones/us-central1-a",
                "machineType": "https://www.googleapis.com/compute/v1/projects/demo-proj/zones/us-central1-a/machineTypes/e2-medium",
                "status": "RUNNING",
                "scheduling": {"preemptible": false},
                "networkInterfaces": [{
                    "network": "https://www.googleapis.com/compute/v1/projects/demo-proj/global/networks/default",
                    "networkIP": "10.128.0.2",
                    "accessConfigs": [{"natIP": "34.120.1.10", "type": "ONE_TO_ONE_NAT"}]
                }],
                "selfLink": "https://www.googleapis.com/compute/v1/projects/demo-proj/zones/us-central1-a/instances/web-1"
            }),
        );
        instances.insert(
            ("demo-proj".into(), "us-east1-b".into(), "worker-1".into()),
            json!({
                "id": "1000002",
                "name": "worker-1",
                "zone": "https://www.googleapis.com/compute/v1/projects/demo-proj/zones/us-east1-b",
                "machineType": "https://www.googleapis.com/compute/v1/projects/demo-proj/zones/us-east1-b/machineTypes/n2-standard-4",
                "status": "TERMINATED",
                "scheduling": {"preemptible": true},
                "networkInterfaces": [{
                    "network": "https://www.googleapis.com/compute/v1/projects/demo-proj/global/networks/default",
                    "networkIP": "10.142.0.5"
                }],
                "selfLink": "https://www.googleapis.com/compute/v1/projects/demo-proj/zones/us-east1-b/instances/worker-1"
            }),
        );

        let zones = vec![
            json!({
                "name": "us-central1-a",
                "region": "https://www.googleapis.com/compute/v1/projects/demo-proj/regions/us-central1",
                "status": "UP",
                "selfLink": "https://www.googleapis.com/compute/v1/projects/demo-proj/zones/us-central1-a"
            }),
            json!({
                "name": "us-east1-b",
                "region": "https://www.googleapis.com/compute/v1/projects/demo-proj/regions/us-east1",
                "status": "UP",
                "selfLink": "https://www.googleapis.com/compute/v1/projects/demo-proj/zones/us-east1-b"
            }),
        ];

        let regions = vec![
            json!({
                "name": "us-central1",
                "status": "UP",
                "selfLink": "https://www.googleapis.com/compute/v1/projects/demo-proj/regions/us-central1",
                "quotas": [
                    {"metric": "CPUS", "limit": 24.0, "usage": 2.0},
                    {"metric": "DISKS_TOTAL_GB", "limit": 4096.0, "usage": 50.0},
                    {"metric": "IN_USE_ADDRESSES", "limit": 8.0, "usage": 1.0},
                    {"metric": "STATIC_ADDRESSES", "limit": 8.0, "usage": 0.0}
                ]
            }),
            json!({
                "name": "us-east1",
                "status": "UP",
                "selfLink": "https://www.googleapis.com/compute/v1/projects/demo-proj/regions/us-east1",
                "quotas": [
                    {"metric": "CPUS", "limit": 24.0, "usage": 0.0},
                    {"metric": "DISKS_TOTAL_GB", "limit": 4096.0, "usage": 0.0},
                    {"metric": "IN_USE_ADDRESSES", "limit": 8.0, "usage": 0.0},
                    {"metric": "STATIC_ADDRESSES", "limit": 8.0, "usage": 0.0}
                ]
            }),
        ];

        let disks = vec![json!({
            "name": "web-1-boot",
            "zone": "https://www.googleapis.com/compute/v1/projects/demo-proj/zones/us-central1-a",
            "sizeGb": "50",
            "type": "https://www.googleapis.com/compute/v1/projects/demo-proj/zones/us-central1-a/diskTypes/pd-balanced",
            "status": "READY"
        })];

        let networks = vec![json!({
            "name": "default",
            "autoCreateSubnetworks": true,
            "routingConfig": {"routingMode": "REGIONAL"},
            "selfLink": "https://www.googleapis.com/compute/v1/projects/demo-proj/global/networks/default"
        })];

        let subnetworks = vec![json!({
            "name": "default",
            "region": "https://www.googleapis.com/compute/v1/projects/demo-proj/regions/us-central1",
            "network": "https://www.googleapis.com/compute/v1/projects/demo-proj/global/networks/default",
            "ipCidrRange": "10.128.0.0/20",
            "stackType": "IPV4_ONLY"
        })];

        let firewalls = vec![json!({
            "name": "default-allow-ssh",
            "network": "https://www.googleapis.com/compute/v1/projects/demo-proj/global/networks/default",
            "direction": "INGRESS",
            "priority": 65534,
            "sourceRanges": ["0.0.0.0/0"],
            "disabled": false
        })];

        let addresses = vec![json!({
            "name": "web-ip",
            "address": "34.120.1.10",
            "region": "https://www.googleapis.com/compute/v1/projects/demo-proj/regions/us-central1",
            "status": "IN_USE"
        })];

        let machine_types = vec![json!({
            "name": "e2-medium",
            "zone": "us-central1-a",
            "guestCpus": 2,
            "memoryMb": 4096
        })];

        let compute_ops = vec![json!({
            "name": "operation-1700000000-001",
            "operationType": "insert",
            "targetLink": "https://www.googleapis.com/compute/v1/projects/demo-proj/zones/us-central1-a/instances/web-1",
            "status": "DONE",
            "insertTime": "2025-01-15T10:05:00.000-08:00"
        })];

        let mut buckets = BTreeMap::new();
        buckets.insert(
            "demo-bucket-1".into(),
            json!({
                "kind": "storage#bucket",
                "id": "demo-bucket-1",
                "name": "demo-bucket-1",
                "location": "US",
                "storageClass": "STANDARD",
                "timeCreated": "2025-01-20T00:00:00.000Z"
            }),
        );
        buckets.insert(
            "demo-bucket-2".into(),
            json!({
                "kind": "storage#bucket",
                "id": "demo-bucket-2",
                "name": "demo-bucket-2",
                "location": "US-CENTRAL1",
                "storageClass": "NEARLINE",
                "timeCreated": "2025-01-21T00:00:00.000Z"
            }),
        );

        let mut objects = BTreeMap::new();
        objects.insert(
            ("demo-bucket-1".into(), "hello.txt".into()),
            (
                json!({
                    "kind": "storage#object",
                    "bucket": "demo-bucket-1",
                    "name": "hello.txt",
                    "size": "13",
                    "contentType": "text/plain",
                    "generation": "1700000000001"
                }),
                b"hello gcloud\n".to_vec(),
            ),
        );

        let mut service_accounts = BTreeMap::new();
        // Real Google IAM proto3 JSON omits `"disabled": false` when an account is enabled;
        // omit it here so offline parity catches clients that forget to hydrate `disabled: false`.
        service_accounts.insert(
            "runner@demo-proj.iam.gserviceaccount.com".into(),
            json!({
                "name": "projects/demo-proj/serviceAccounts/runner@demo-proj.iam.gserviceaccount.com",
                "projectId": "demo-proj",
                "uniqueId": "109876543210987654321",
                "email": "runner@demo-proj.iam.gserviceaccount.com",
                "displayName": "Runner SA"
            }),
        );
        service_accounts.insert(
            "disabled-bot@demo-proj.iam.gserviceaccount.com".into(),
            json!({
                "name": "projects/demo-proj/serviceAccounts/disabled-bot@demo-proj.iam.gserviceaccount.com",
                "projectId": "demo-proj",
                "uniqueId": "109876543210987654322",
                "email": "disabled-bot@demo-proj.iam.gserviceaccount.com",
                "displayName": "Disabled Bot SA",
                "disabled": true
            }),
        );

        let mut sa_keys = BTreeMap::new();
        sa_keys.insert(
            "runner@demo-proj.iam.gserviceaccount.com".into(),
            vec![
                json!({
                    "name": "projects/demo-proj/serviceAccounts/runner@demo-proj.iam.gserviceaccount.com/keys/abcdef1234567890",
                    "validAfterTime": "2025-01-01T00:00:00Z",
                    "validBeforeTime": "2035-01-01T00:00:00Z",
                    "keyType": "USER_MANAGED"
                }),
                json!({
                    "name": "projects/demo-proj/serviceAccounts/runner@demo-proj.iam.gserviceaccount.com/keys/syskey9999999999",
                    "validAfterTime": "2025-01-01T00:00:00Z",
                    "validBeforeTime": "2027-01-01T00:00:00Z",
                    "keyType": "SYSTEM_MANAGED"
                }),
            ],
        );

        let mut roles = BTreeMap::new();
        roles.insert(
            "roles/viewer".into(),
            json!({
                "name": "roles/viewer",
                "title": "Viewer",
                "description": "Read-only access to all resources.",
                "stage": "GA"
            }),
        );
        roles.insert(
            "roles/editor".into(),
            json!({
                "name": "roles/editor",
                "title": "Editor (Legacy)",
                "description": "Edit access to most Google Cloud resources. Legacy role: consider using more granular IAM roles instead of basic roles.",
                "stage": "GA"
            }),
        );

        let mut services = BTreeMap::new();
        services.insert(
            "compute.googleapis.com".into(),
            json!({
                "name": "projects/123456789012/services/compute.googleapis.com",
                "state": "ENABLED",
                "config": {"name": "compute.googleapis.com", "title": "Compute Engine API"}
            }),
        );
        services.insert(
            "storage.googleapis.com".into(),
            json!({
                "name": "projects/123456789012/services/storage.googleapis.com",
                "state": "ENABLED",
                "config": {"name": "storage.googleapis.com", "title": "Cloud Storage API"}
            }),
        );

        let mut billing_accounts = BTreeMap::new();
        billing_accounts.insert(
            "012345-6789AB-CDEF01".into(),
            json!({
                "name": "billingAccounts/012345-6789AB-CDEF01",
                "open": true,
                "displayName": "Primary Billing",
                "masterBillingAccount": ""
            }),
        );

        let mut run_services = BTreeMap::new();
        run_services.insert(
            "api-svc".into(),
            json!({
                "metadata": {
                    "name": "api-svc",
                    "namespace": "demo-proj",
                    "labels": {"cloud.googleapis.com/location": "us-central1"}
                },
                "status": {"url": "https://api-svc-xyz-uc.a.run.app"}
            }),
        );

        let run_jobs = vec![json!({
            "name": "projects/demo-proj/locations/us-central1/jobs/nightly-etl",
            "updateTime": "2025-02-01T00:00:00Z"
        })];

        let mut gke_clusters = BTreeMap::new();
        gke_clusters.insert(
            "prod-cluster".into(),
            json!({
                "name": "prod-cluster",
                "location": "us-central1",
                "currentMasterVersion": "1.31.1-gke.1000",
                "endpoint": "35.192.10.20",
                "currentNodeCount": 3,
                "status": "RUNNING"
            }),
        );

        let mut pubsub_topics = BTreeMap::new();
        pubsub_topics.insert(
            "projects/demo-proj/topics/events".into(),
            json!({"name": "projects/demo-proj/topics/events"}),
        );

        let mut pubsub_subscriptions = BTreeMap::new();
        pubsub_subscriptions.insert(
            "projects/demo-proj/subscriptions/events-sub".into(),
            json!({
                "name": "projects/demo-proj/subscriptions/events-sub",
                "topic": "projects/demo-proj/topics/events",
                "ackDeadlineSeconds": 10
            }),
        );

        let mut secrets = BTreeMap::new();
        secrets.insert(
            "db-password".into(),
            json!({
                "name": "projects/123456789012/secrets/db-password",
                "createTime": "2025-01-10T00:00:00Z",
                "replication": {"automatic": {}}
            }),
        );

        let mut secret_versions = BTreeMap::new();
        secret_versions.insert(
            ("db-password".into(), "1".into()),
            (
                json!({
                    "name": "projects/123456789012/secrets/db-password/versions/1",
                    "state": "ENABLED",
                    "createTime": "2025-01-10T00:01:00Z"
                }),
                b"super-secret-value".to_vec(),
            ),
        );

        let logs = vec![
            "projects/demo-proj/logs/cloudaudit.googleapis.com%2Factivity".into(),
            "projects/demo-proj/logs/stdout".into(),
        ];
        let log_entries = vec![json!({
            "logName": "projects/demo-proj/logs/stdout",
            "timestamp": "2025-02-01T12:00:00Z",
            "severity": "INFO",
            "textPayload": "Service started cleanly"
        })];
        let log_sinks = vec![json!({
            "name": "_Default",
            "destination": "logging.googleapis.com/projects/demo-proj/locations/global/buckets/_Default",
            "filter": "NOT LOG_ID(\"cloudaudit.googleapis.com/activity\")"
        })];

        let mut dns_zones = BTreeMap::new();
        dns_zones.insert(
            "example-zone".into(),
            json!({
                "name": "example-zone",
                "dnsName": "example.com.",
                "description": "Primary zone",
                "visibility": "public"
            }),
        );

        let mut dns_rrsets = BTreeMap::new();
        dns_rrsets.insert(
            "example-zone".into(),
            vec![json!({
                "name": "example.com.",
                "type": "A",
                "ttl": 300,
                "rrdatas": ["34.120.1.10"]
            })],
        );

        let kms_keyrings = vec![json!({
            "name": "projects/demo-proj/locations/global/keyRings/prod-ring",
            "createTime": "2025-01-05T00:00:00Z"
        })];
        let kms_keys = vec![json!({
            "name": "projects/demo-proj/locations/global/keyRings/prod-ring/cryptoKeys/app-key",
            "purpose": "ENCRYPT_DECRYPT",
            "primary": {"state": "ENABLED"}
        })];

        let mut sql_instances = BTreeMap::new();
        sql_instances.insert(
            "prod-pg".into(),
            json!({
                "name": "prod-pg",
                "databaseVersion": "POSTGRES_16",
                "region": "us-central1",
                "settings": {"tier": "db-custom-2-7680"},
                "ipAddresses": [{"ipAddress": "35.200.1.2", "type": "PRIMARY"}],
                "state": "RUNNABLE"
            }),
        );
        let mut sql_databases = BTreeMap::new();
        sql_databases.insert(
            "prod-pg".into(),
            vec![json!({
                "name": "appdb",
                "charset": "UTF8",
                "collation": "en_US.UTF8"
            })],
        );

        let mut ar_repos = BTreeMap::new();
        ar_repos.insert(
            "docker-repo".into(),
            json!({
                "name": "projects/demo-proj/locations/us-central1/repositories/docker-repo",
                "format": "DOCKER",
                "mode": "STANDARD_REPOSITORY",
                "description": "Container images",
                "createTime": "2025-01-02T00:00:00Z"
            }),
        );

        let mut builds = BTreeMap::new();
        builds.insert(
            "b-1001".into(),
            json!({
                "id": "b-1001",
                "projectId": "demo-proj",
                "status": "SUCCESS",
                "createTime": "2025-02-01T09:00:00Z"
            }),
        );

        let mut functions = BTreeMap::new();
        functions.insert(
            "hello-fn".into(),
            json!({
                "name": "projects/demo-proj/locations/us-central1/functions/hello-fn",
                "state": "ACTIVE",
                "environment": "GEN_2"
            }),
        );

        Self {
            projects,
            organizations,
            folders,
            liens,
            instances,
            zones,
            regions,
            disks,
            networks,
            subnetworks,
            firewalls,
            addresses,
            machine_types,
            compute_ops,
            buckets,
            objects,
            service_accounts,
            sa_keys,
            roles,
            services,
            billing_accounts,
            run_services,
            run_jobs,
            gke_clusters,
            pubsub_topics,
            pubsub_subscriptions,
            secrets,
            secret_versions,
            logs,
            log_entries,
            log_sinks,
            dns_zones,
            dns_rrsets,
            kms_keyrings,
            kms_keys,
            sql_instances,
            sql_databases,
            ar_repos,
            builds,
            functions,
            fault_counters: BTreeMap::new(),
        }
    }
}

pub struct MockGcpBackend {
    state: Mutex<MockGcpState>,
    fixtures: crate::fixtures::FixtureStore,
}

impl Default for MockGcpBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl MockGcpBackend {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(MockGcpState::seeded()),
            fixtures: crate::fixtures::FixtureStore::empty(),
        }
    }

    pub fn with_fixture_store(fixtures: crate::fixtures::FixtureStore) -> Self {
        Self {
            state: Mutex::new(MockGcpState::seeded()),
            fixtures,
        }
    }

    pub fn load_fixtures(&self, path: &std::path::Path) -> anyhow::Result<usize> {
        self.fixtures.load_into(path)
    }

    pub fn reset(&self) {
        *self.state.lock().unwrap() = MockGcpState::seeded();
    }

    pub fn handle(
        &self,
        host: &str,
        method: &str,
        target: &str,
        headers: &IndexMap<String, String>,
        body: &[u8],
    ) -> MockHttpResponse {
        // 1. Live MITM pass-through recording mode (--record <FILE>)
        if self.fixtures.is_recording() {
            return match self
                .fixtures
                .forward_and_record(host, method, target, headers, body)
            {
                Ok(resp) => resp,
                Err(e) => MockHttpResponse::json(
                    502,
                    &json!({"error": {"code": 502, "message": format!("MITM upstream forward failed: {e}"), "status": "UNAVAILABLE"}}),
                ),
            };
        }

        let (path, query_str) = target.split_once('?').unwrap_or((target, ""));
        // 2. Recorded golden fixture replay (--fixtures <FILE>)
        if let Some(replayed) = self.fixtures.lookup(host, method, path) {
            return replayed;
        }
        let query: BTreeMap<String, String> = url::form_urlencoded::parse(query_str.as_bytes())
            .into_owned()
            .collect();

        let service = host.split('.').next().unwrap_or(host);
        let mut st = self.state.lock().unwrap();

        // Real-world Google Cloud billing-disabled enforcement for `billing-disabled-proj`
        if path.contains("/projects/billing-disabled-proj/")
            || query.get("project").map(|s| s.as_str()) == Some("billing-disabled-proj")
        {
            match service {
                "cloudkms" => return MockHttpResponse::billing_disabled_400("635931585658"),
                "storage" if method == "POST" => {
                    return MockHttpResponse::billing_disabled_403(
                        "billing-disabled-proj",
                        "storage.googleapis.com",
                    );
                }
                s if s == "alloydb" || s.ends_with("aiplatform") => {
                    return MockHttpResponse::billing_disabled_403(
                        "billing-disabled-proj",
                        &format!("{s}.googleapis.com"),
                    );
                }
                _ => {}
            }
        }

        match service {
            "oauth2" => handle_oauth2(method, path, body),
            "cloudresourcemanager" => handle_crm(&mut st, method, path, &query, body),
            "compute" => handle_compute(&mut st, method, path, &query, body),
            "storage" => handle_storage(&mut st, method, path, &query, body),
            "iam" => handle_iam(&mut st, method, path, &query, body),
            "serviceusage" => handle_serviceusage(&mut st, method, path, &query),
            "cloudbilling" => handle_billing(&st, method, path),
            "run" => handle_run(&st, method, path),
            "container" => handle_container(&st, method, path),
            "pubsub" => handle_pubsub(&mut st, method, path, body),
            "secretmanager" => handle_secrets(&st, method, path),
            "logging" => handle_logging(&st, method, path),
            "dns" => handle_dns(&st, method, path),
            "cloudkms" => handle_kms(&st, method, path),
            "sqladmin" => handle_sql(&st, method, path),
            "artifactregistry" => handle_ar(&st, method, path),
            "cloudbuild" => handle_builds(&st, method, path),
            "cloudfunctions" => handle_functions(&st, method, path),
            other => {
                if let Some(resp) =
                    crate::extra_services::handle_extended_service(other, method, path, body)
                {
                    resp
                } else {
                    // Generic deterministic fallback for ALL other 210+ Google Cloud APIs
                    handle_generic_api(service, method, path, body)
                }
            }
        }
    }
}

fn handle_oauth2(method: &str, path: &str, _body: &[u8]) -> MockHttpResponse {
    if method == "POST" && path == "/token" {
        return MockHttpResponse::json(
            200,
            &json!({
                "access_token": "ya29.mock-deterministic-access-token-0001",
                "expires_in": 3600,
                "token_type": "Bearer"
            }),
        );
    }
    MockHttpResponse::not_found("Unknown OAuth2 endpoint")
}

fn handle_crm(
    st: &mut MockGcpState,
    method: &str,
    path: &str,
    query: &BTreeMap<String, String>,
    body: &[u8],
) -> MockHttpResponse {
    if method == "GET" && path == "/v1/projects" {
        let mut list: Vec<Value> = st.projects.values().cloned().collect();
        // Support deterministic pagination when pageSize=2 is tested
        if let Some(ps) = query.get("pageSize").and_then(|s| s.parse::<usize>().ok())
            && ps < list.len()
        {
            let start = query
                .get("pageToken")
                .and_then(|s| s.strip_prefix("page-"))
                .and_then(|n| n.parse::<usize>().ok())
                .unwrap_or(0);
            let end = (start + ps).min(list.len());
            let slice = list[start..end].to_vec();
            let mut resp = serde_json::Map::new();
            resp.insert("projects".into(), Value::Array(slice));
            if end < list.len() {
                resp.insert("nextPageToken".into(), json!(format!("page-{end}")));
            }
            return MockHttpResponse::json(200, &Value::Object(resp));
        }
        // Sort deterministically by projectId
        list.sort_by(|a, b| {
            a.get("projectId")
                .and_then(|v| v.as_str())
                .cmp(&b.get("projectId").and_then(|v| v.as_str()))
        });
        return MockHttpResponse::json(200, &json!({"projects": list}));
    }
    if method == "POST"
        && path == "/v1/projects"
        && let Ok(mut v) = serde_json::from_slice::<Value>(body)
    {
        let pid = v
            .get("projectId")
            .and_then(|x| x.as_str())
            .unwrap_or("new-proj")
            .to_string();
        v["lifecycleState"] = json!("ACTIVE");
        v["projectNumber"] = json!("999888777666");
        st.projects.insert(pid.clone(), v);
        return MockHttpResponse::json(
            200,
            &json!({"name": format!("operations/cp.{pid}"), "done": true}),
        );
    }
    if let Some(rest) = path.strip_prefix("/v1/projects/") {
        if let Some(pid) = rest.strip_suffix(":getIamPolicy")
            && st.projects.contains_key(pid)
        {
            return MockHttpResponse::json(
                200,
                &json!({
                    "version": 1,
                    "etag": "BwX+/123454=",
                    "bindings": [{"role": "roles/owner", "members": ["user:admin@example.com"]}]
                }),
            );
        }
        if let Some(pid) = rest.strip_suffix(":setIamPolicy")
            && st.projects.contains_key(pid)
        {
            let req: Value = serde_json::from_slice(body).unwrap_or_default();
            let mut pol = req.get("policy").cloned().unwrap_or_else(|| json!({}));
            if let Some(obj) = pol.as_object_mut() {
                obj.entry("etag".to_string())
                    .or_insert_with(|| json!("BwX+/123454="));
            }
            return MockHttpResponse::json(200, &pol);
        }
        if let Some(pid) = rest.strip_suffix(":undelete")
            && let Some(p) = st.projects.get_mut(pid)
        {
            p["lifecycleState"] = json!("ACTIVE");
            return MockHttpResponse::json(200, &json!({}));
        }
        if method == "GET" {
            // Deterministic transient HTTP 429 & 503 fault injection to verify automatic retries
            if rest == "flaky-429-proj" {
                let count = st
                    .fault_counters
                    .entry("crm:flaky-429-proj".to_string())
                    .or_insert(0);
                *count += 1;
                if *count == 1 {
                    return MockHttpResponse::quota_429("cloudresourcemanager.googleapis.com");
                }
                return MockHttpResponse::json(
                    200,
                    &json!({
                        "projectNumber": "429000000001",
                        "projectId": "flaky-429-proj",
                        "lifecycleState": "ACTIVE",
                        "name": "Flaky 429 Project",
                        "createTime": "2025-04-01T00:00:00.000Z"
                    }),
                );
            }
            if rest == "flaky-503-proj" {
                let count = st
                    .fault_counters
                    .entry("crm:flaky-503-proj".to_string())
                    .or_insert(0);
                *count += 1;
                if *count == 1 {
                    return MockHttpResponse::unavailable_503(
                        "cloudresourcemanager.googleapis.com",
                    );
                }
                return MockHttpResponse::json(
                    200,
                    &json!({
                        "projectNumber": "503000000001",
                        "projectId": "flaky-503-proj",
                        "lifecycleState": "ACTIVE",
                        "name": "Flaky 503 Project",
                        "createTime": "2025-04-02T00:00:00.000Z"
                    }),
                );
            }
            return match st.projects.get(rest) {
                Some(p) => MockHttpResponse::json(200, p),
                None => MockHttpResponse::not_found(&format!("Project '{rest}' not found.")),
            };
        }
        if method == "DELETE" {
            if st.projects.remove(rest).is_some() {
                return MockHttpResponse::json(200, &json!({}));
            }
            return MockHttpResponse::not_found(&format!("Project '{rest}' not found."));
        }
    }
    if method == "POST" && path == "/v1/organizations:search" {
        let orgs: Vec<Value> = st.organizations.values().cloned().collect();
        return MockHttpResponse::json(200, &json!({"organizations": orgs}));
    }
    if let Some(oid) = path.strip_prefix("/v1/organizations/") {
        return match st.organizations.get(oid) {
            Some(o) => MockHttpResponse::json(200, o),
            None => MockHttpResponse::not_found("Organization not found"),
        };
    }
    if method == "GET" && path == "/v2/folders" {
        let folders: Vec<Value> = st.folders.values().cloned().collect();
        return MockHttpResponse::json(200, &json!({"folders": folders}));
    }
    if let Some(fid) = path.strip_prefix("/v2/folders/") {
        return match st.folders.get(fid) {
            Some(f) => MockHttpResponse::json(200, f),
            None => MockHttpResponse::not_found("Folder not found"),
        };
    }
    if method == "GET" && path == "/v1/liens" {
        return MockHttpResponse::json(200, &json!({"liens": st.liens}));
    }
    MockHttpResponse::not_found(&format!("Unknown CRM path: {method} {path}"))
}

fn handle_compute(
    st: &mut MockGcpState,
    method: &str,
    path: &str,
    query: &BTreeMap<String, String>,
    _body: &[u8],
) -> MockHttpResponse {
    let segs: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    // compute/v1/projects/{proj}/...
    if segs.len() < 4 || segs[0] != "compute" || segs[2] != "projects" {
        return MockHttpResponse::not_found(&format!("Unknown compute path: {path}"));
    }
    let proj = segs[3];
    let rest = &segs[4..];
    match (method, rest) {
        ("GET", []) => MockHttpResponse::json(
            200,
            &json!({
                "name": proj,
                "defaultServiceAccount": "123456789012-compute@developer.gserviceaccount.com".to_string(),
                "creationTimestamp": "2025-01-15T10:00:00.000-08:00",
                "quotas": [{"metric": "CPUS", "limit": 5000, "usage": 0}]
            }),
        ),
        ("GET", ["aggregated", "instances"]) => {
            let mut items = serde_json::Map::new();
            for ((p, z, _), inst) in &st.instances {
                if p == proj {
                    let entry = items
                        .entry(format!("zones/{z}"))
                        .or_insert_with(|| json!({"instances": []}));
                    entry["instances"]
                        .as_array_mut()
                        .unwrap()
                        .push(inst.clone());
                }
            }
            MockHttpResponse::json(200, &json!({"items": items}))
        }
        ("GET", ["zones", zone, "instances"]) => {
            let list: Vec<Value> = st
                .instances
                .iter()
                .filter(|((p, z, _), _)| p == proj && z == zone)
                .map(|(_, v)| v.clone())
                .collect();
            MockHttpResponse::json(200, &json!({"items": list}))
        }
        ("GET", ["zones", zone, "instances", name]) => {
            match st
                .instances
                .get(&(proj.into(), (*zone).into(), (*name).into()))
            {
                Some(v) => MockHttpResponse::json(200, v),
                None => MockHttpResponse::not_found(&format!(
                    "The resource 'projects/{proj}/zones/{zone}/instances/{name}' was not found"
                )),
            }
        }
        ("POST", ["zones", zone, "instances", name, action]) => {
            if let Some(inst) = st
                .instances
                .get_mut(&(proj.into(), (*zone).into(), (*name).into()))
            {
                if *action == "start" {
                    inst["status"] = json!("RUNNING");
                } else if *action == "stop" {
                    inst["status"] = json!("TERMINATED");
                }
                return MockHttpResponse::json(
                    200,
                    &json!({"name": format!("op-{action}-{name}"), "status": "DONE"}),
                );
            }
            MockHttpResponse::not_found("Instance not found")
        }
        ("DELETE", ["zones", zone, "instances", name]) => {
            if st
                .instances
                .remove(&(proj.into(), (*zone).into(), (*name).into()))
                .is_some()
            {
                return MockHttpResponse::json(
                    200,
                    &json!({"name": format!("op-delete-{name}"), "status": "DONE"}),
                );
            }
            MockHttpResponse::not_found("Instance not found")
        }
        ("GET", ["zones"]) => {
            let items: Vec<Value> = if let Some(flt) = query.get("filter") {
                if let Some(rest) = flt.strip_prefix("name eq ") {
                    let pat = rest.trim().trim_matches('"');
                    let inner = pat
                        .strip_prefix(".*(")
                        .and_then(|s| s.strip_suffix(").*"))
                        .unwrap_or(pat);
                    let clean = inner.trim_start_matches('^').trim_end_matches('$');
                    st.zones
                        .iter()
                        .filter(|z| {
                            z.get("name").and_then(|v| v.as_str()).is_some_and(|n| {
                                if let Some(pref) = clean.strip_suffix(".*") {
                                    n.starts_with(pref)
                                } else {
                                    n == clean
                                }
                            })
                        })
                        .cloned()
                        .collect()
                } else {
                    st.zones.clone()
                }
            } else {
                st.zones.clone()
            };
            MockHttpResponse::json(200, &json!({"items": items}))
        }
        ("GET", ["zones", name]) => match st.zones.iter().find(|z| z["name"] == *name) {
            Some(v) => MockHttpResponse::json(200, v),
            None => MockHttpResponse::not_found("Zone not found"),
        },
        ("GET", ["regions"]) => MockHttpResponse::json(200, &json!({"items": st.regions})),
        ("GET", ["regions", name]) => match st.regions.iter().find(|r| r["name"] == *name) {
            Some(v) => MockHttpResponse::json(200, v),
            None => MockHttpResponse::not_found("Region not found"),
        },
        ("GET", ["aggregated", "disks"]) => MockHttpResponse::json(
            200,
            &json!({"items": {"zones/us-central1-a": {"disks": st.disks}}}),
        ),
        ("GET", ["global", "networks"]) => {
            MockHttpResponse::json(200, &json!({"items": st.networks}))
        }
        ("GET", ["global", "networks", name]) => {
            match st.networks.iter().find(|n| n["name"] == *name) {
                Some(v) => MockHttpResponse::json(200, v),
                None => MockHttpResponse::not_found("Network not found"),
            }
        }
        ("GET", ["aggregated", "subnetworks"]) => MockHttpResponse::json(
            200,
            &json!({"items": {"regions/us-central1": {"subnetworks": st.subnetworks}}}),
        ),
        ("GET", ["global", "firewalls"]) => {
            MockHttpResponse::json(200, &json!({"items": st.firewalls}))
        }
        ("GET", ["global", "firewalls", name]) => {
            match st.firewalls.iter().find(|f| f["name"] == *name) {
                Some(v) => MockHttpResponse::json(200, v),
                None => MockHttpResponse::not_found("Firewall not found"),
            }
        }
        ("GET", ["aggregated", "addresses"]) => MockHttpResponse::json(
            200,
            &json!({"items": {"regions/us-central1": {"addresses": st.addresses}}}),
        ),
        ("GET", ["aggregated", "routers"]) => MockHttpResponse::json(
            200,
            &json!({"items": {"regions/us-central1": {"routers": [{
                "name": "nat-router",
                "region": "https://www.googleapis.com/compute/v1/projects/demo-proj/regions/us-central1",
                "network": "https://www.googleapis.com/compute/v1/projects/demo-proj/global/networks/default"
            }]}}}),
        ),
        ("GET", ["aggregated", "machineTypes"]) => MockHttpResponse::json(
            200,
            &json!({"items": {"zones/us-central1-a": {"machineTypes": st.machine_types}}}),
        ),
        ("GET", ["zones", _zone, "machineTypes"]) => {
            MockHttpResponse::json(200, &json!({"items": st.machine_types}))
        }
        ("GET", ["global", "operations"]) => {
            MockHttpResponse::json(200, &json!({"items": st.compute_ops}))
        }
        ("GET", ["aggregated", "operations"]) => MockHttpResponse::json(
            200,
            &json!({"items": {"global": {"operations": st.compute_ops}}}),
        ),
        _ => MockHttpResponse::not_found(&format!("Unknown compute route: {method} {path}")),
    }
}

fn handle_storage(
    st: &mut MockGcpState,
    method: &str,
    path: &str,
    query: &BTreeMap<String, String>,
    body: &[u8],
) -> MockHttpResponse {
    if method == "GET" && path == "/storage/v1/b" {
        if query.get("project").map(|s| s.as_str()) == Some("empty-storage-proj") {
            return MockHttpResponse::json(200, &json!({"kind": "storage#buckets"}));
        }
        let items: Vec<Value> = st.buckets.values().cloned().collect();
        return MockHttpResponse::json(200, &json!({"kind": "storage#buckets", "items": items}));
    }
    if method == "POST"
        && path == "/storage/v1/b"
        && let Ok(v) = serde_json::from_slice::<Value>(body)
    {
        let name = v["name"].as_str().unwrap_or("new-bucket").to_string();
        let obj = json!({
            "kind": "storage#bucket",
            "id": name,
            "name": name,
            "location": v.get("location").and_then(|x| x.as_str()).unwrap_or("US"),
            "storageClass": v.get("storageClass").and_then(|x| x.as_str()).unwrap_or("STANDARD")
        });
        st.buckets.insert(name, obj.clone());
        return MockHttpResponse::json(200, &obj);
    }
    if let Some(rest) = path.strip_prefix("/storage/v1/b/") {
        let parts: Vec<&str> = rest.split('/').collect();
        match (method, parts.as_slice()) {
            ("GET", [bucket]) => match st.buckets.get(*bucket) {
                Some(b) => return MockHttpResponse::json(200, b),
                None => return MockHttpResponse::not_found("Bucket not found"),
            },
            ("DELETE", [bucket]) => {
                if st.buckets.remove(*bucket).is_some() {
                    return MockHttpResponse::raw(204, "application/json", vec![]);
                }
                return MockHttpResponse::not_found("Bucket not found");
            }
            ("GET", [bucket, "o"]) => {
                let prefix = query.get("prefix").map(|s| s.as_str()).unwrap_or("");
                let items: Vec<Value> = st
                    .objects
                    .iter()
                    .filter(|((b, o), _)| b == bucket && o.starts_with(prefix))
                    .map(|(_, (meta, _))| meta.clone())
                    .collect();
                return MockHttpResponse::json(
                    200,
                    &json!({"kind": "storage#objects", "items": items}),
                );
            }
            ("GET", [bucket, "o", enc_obj]) => {
                let obj = percent_encoding::percent_decode_str(enc_obj)
                    .decode_utf8_lossy()
                    .to_string();
                if let Some((meta, data)) = st.objects.get(&((*bucket).into(), obj)) {
                    if query.get("alt").map(|s| s.as_str()) == Some("media") {
                        return MockHttpResponse::raw(
                            200,
                            "application/octet-stream",
                            data.clone(),
                        );
                    }
                    return MockHttpResponse::json(200, meta);
                }
                return MockHttpResponse::not_found("Object not found");
            }
            ("DELETE", [bucket, "o", enc_obj]) => {
                let obj = percent_encoding::percent_decode_str(enc_obj)
                    .decode_utf8_lossy()
                    .to_string();
                if st.objects.remove(&((*bucket).into(), obj)).is_some() {
                    return MockHttpResponse::raw(204, "application/json", vec![]);
                }
                return MockHttpResponse::not_found("Object not found");
            }
            _ => {}
        }
    }
    MockHttpResponse::not_found(&format!("Unknown storage path: {method} {path}"))
}

fn handle_iam(
    st: &mut MockGcpState,
    method: &str,
    path: &str,
    query: &BTreeMap<String, String>,
    body: &[u8],
) -> MockHttpResponse {
    let segs: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    match (method, segs.as_slice()) {
        ("GET", ["v1", "projects", _, "serviceAccounts"]) => {
            let accounts: Vec<Value> = st.service_accounts.values().cloned().collect();
            if let Some(ps) = query.get("pageSize").and_then(|s| s.parse::<usize>().ok())
                && ps > 0
                && ps < accounts.len()
            {
                let start = query
                    .get("pageToken")
                    .and_then(|s| s.strip_prefix("sa-page-"))
                    .and_then(|n| n.parse::<usize>().ok())
                    .unwrap_or(0);
                let end = (start + ps).min(accounts.len());
                let slice = accounts[start..end].to_vec();
                let mut resp = serde_json::Map::new();
                resp.insert("accounts".into(), Value::Array(slice));
                if end < accounts.len() {
                    resp.insert("nextPageToken".into(), json!(format!("sa-page-{end}")));
                }
                return MockHttpResponse::json(200, &Value::Object(resp));
            }
            MockHttpResponse::json(200, &json!({"accounts": accounts}))
        }
        ("POST", ["v1", "projects", proj, "serviceAccounts"]) => {
            if let Ok(v) = serde_json::from_slice::<Value>(body) {
                let aid = v["accountId"].as_str().unwrap_or("sa");
                let email = format!("{aid}@{proj}.iam.gserviceaccount.com");
                let dn = v
                    .get("serviceAccount")
                    .and_then(|s| s.get("displayName"))
                    .and_then(|d| d.as_str())
                    .unwrap_or("");
                let sa = json!({
                    "name": format!("projects/{proj}/serviceAccounts/{email}"),
                    "projectId": proj,
                    "email": email,
                    "displayName": dn
                });
                st.service_accounts.insert(email, sa.clone());
                return MockHttpResponse::json(200, &sa);
            }
            MockHttpResponse::not_found("Invalid body")
        }
        ("GET", ["v1", "projects", _, "serviceAccounts", email]) => {
            match st.service_accounts.get(*email) {
                Some(sa) => MockHttpResponse::json(200, sa),
                None => MockHttpResponse::not_found("Service account not found"),
            }
        }
        ("DELETE", ["v1", "projects", _, "serviceAccounts", email]) => {
            if st.service_accounts.remove(*email).is_some() {
                MockHttpResponse::json(200, &json!({}))
            } else {
                MockHttpResponse::not_found("Service account not found")
            }
        }
        ("GET", ["v1", "projects", _, "serviceAccounts", email, "keys"]) => {
            let mut keys = st.sa_keys.get(*email).cloned().unwrap_or_default();
            if let Some(kt) = query.get("keyTypes") {
                keys.retain(|k| k.get("keyType").and_then(|v| v.as_str()) == Some(kt.as_str()));
            }
            MockHttpResponse::json(200, &json!({"keys": keys}))
        }
        ("POST", ["v1", "projects", _, "serviceAccounts", email, "keys"]) => {
            let req: Value = serde_json::from_slice(body).unwrap_or_default();
            let pkt = req
                .get("privateKeyType")
                .and_then(|v| v.as_str())
                .unwrap_or("TYPE_GOOGLE_CREDENTIALS_FILE");
            let new_key = json!({
                "name": format!("projects/demo-proj/serviceAccounts/{email}/keys/newkey1122334455"),
                "privateKeyType": pkt,
                "keyAlgorithm": "KEY_ALG_RSA_2048",
                "privateKeyData": "eyJ0eXBlIjoic2VydmljZV9hY2NvdW50In0=",
                "validAfterTime": "2026-01-01T00:00:00Z",
                "validBeforeTime": "2036-01-01T00:00:00Z",
                "keyType": "USER_MANAGED"
            });
            MockHttpResponse::json(200, &new_key)
        }
        ("DELETE", ["v1", "projects", _, "serviceAccounts", _, "keys", _]) => {
            MockHttpResponse::json(200, &json!({}))
        }
        ("GET", ["v1", "roles"]) | ("GET", ["v1", "projects", _, "roles"]) => {
            let roles: Vec<Value> = st.roles.values().cloned().collect();
            MockHttpResponse::json(200, &json!({"roles": roles}))
        }
        ("GET", ["v1", "roles", name]) => {
            let key = format!("roles/{name}");
            match st.roles.get(&key) {
                Some(r) => MockHttpResponse::json(200, r),
                None => MockHttpResponse::not_found("Role not found"),
            }
        }
        _ => MockHttpResponse::not_found(&format!("Unknown IAM path: {method} {path}")),
    }
}

fn handle_serviceusage(
    st: &mut MockGcpState,
    method: &str,
    path: &str,
    query: &BTreeMap<String, String>,
) -> MockHttpResponse {
    if method == "GET" && path.ends_with("/services") {
        let svcs: Vec<Value> = st.services.values().cloned().collect();
        if let Some(ps) = query.get("pageSize").and_then(|s| s.parse::<usize>().ok())
            && ps > 0
            && ps < svcs.len()
        {
            let start = query
                .get("pageToken")
                .and_then(|s| s.strip_prefix("svc-page-"))
                .and_then(|n| n.parse::<usize>().ok())
                .unwrap_or(0);
            let end = (start + ps).min(svcs.len());
            let slice = svcs[start..end].to_vec();
            let mut resp = serde_json::Map::new();
            resp.insert("services".into(), Value::Array(slice));
            if end < svcs.len() {
                resp.insert("nextPageToken".into(), json!(format!("svc-page-{end}")));
            }
            return MockHttpResponse::json(200, &Value::Object(resp));
        }
        return MockHttpResponse::json(200, &json!({"services": svcs}));
    }
    if method == "POST" && (path.ends_with(":enable") || path.ends_with(":disable")) {
        return MockHttpResponse::json(200, &json!({"name": "operations/su.1", "done": true}));
    }
    MockHttpResponse::not_found("Unknown serviceusage path")
}

fn handle_billing(st: &MockGcpState, method: &str, path: &str) -> MockHttpResponse {
    if method == "GET" && path == "/v1/billingAccounts" {
        let accs: Vec<Value> = st.billing_accounts.values().cloned().collect();
        return MockHttpResponse::json(200, &json!({"billingAccounts": accs}));
    }
    if let Some(rest) = path.strip_prefix("/v1/billingAccounts/") {
        if let Some(id) = rest.strip_suffix("/projects") {
            return MockHttpResponse::json(
                200,
                &json!({"projectBillingInfo": [{
                    "name": "projects/demo-proj/billingInfo",
                    "projectId": "demo-proj",
                    "billingAccountName": format!("billingAccounts/{id}"),
                    "billingEnabled": true
                }]}),
            );
        }
        if let Some(a) = st.billing_accounts.get(rest) {
            return MockHttpResponse::json(200, a);
        }
    }
    if path.ends_with("/billingInfo") {
        if path.contains("/projects/billing-disabled-proj/") {
            return MockHttpResponse::json(
                200,
                &json!({
                    "name": "projects/billing-disabled-proj/billingInfo",
                    "projectId": "billing-disabled-proj",
                    "billingAccountName": "",
                    "billingEnabled": false
                }),
            );
        }
        return MockHttpResponse::json(
            200,
            &json!({
                "name": "projects/demo-proj/billingInfo",
                "projectId": "demo-proj",
                "billingAccountName": "billingAccounts/012345-6789AB-CDEF01",
                "billingEnabled": true
            }),
        );
    }
    MockHttpResponse::not_found("Unknown billing path")
}

fn handle_run(st: &MockGcpState, _method: &str, path: &str) -> MockHttpResponse {
    if path.ends_with("/services") {
        let items: Vec<Value> = st.run_services.values().cloned().collect();
        return MockHttpResponse::json(200, &json!({"items": items}));
    }
    if let Some(name) = path.rsplit('/').next()
        && let Some(svc) = st.run_services.get(name)
    {
        return MockHttpResponse::json(200, svc);
    }
    if path.ends_with("/jobs") {
        return MockHttpResponse::json(200, &json!({"jobs": st.run_jobs}));
    }
    MockHttpResponse::not_found("Unknown run path")
}

fn handle_container(st: &MockGcpState, _method: &str, path: &str) -> MockHttpResponse {
    if path.ends_with("/clusters") {
        let list: Vec<Value> = st.gke_clusters.values().cloned().collect();
        return MockHttpResponse::json(200, &json!({"clusters": list}));
    }
    if let Some(name) = path.rsplit('/').next()
        && let Some(c) = st.gke_clusters.get(name)
    {
        return MockHttpResponse::json(200, c);
    }
    MockHttpResponse::not_found("Unknown container path")
}

fn handle_pubsub(
    st: &mut MockGcpState,
    method: &str,
    path: &str,
    _body: &[u8],
) -> MockHttpResponse {
    if method == "GET" && path.ends_with("/topics") {
        let list: Vec<Value> = st.pubsub_topics.values().cloned().collect();
        return MockHttpResponse::json(200, &json!({"topics": list}));
    }
    if method == "GET" && path.ends_with("/subscriptions") {
        let list: Vec<Value> = st.pubsub_subscriptions.values().cloned().collect();
        return MockHttpResponse::json(200, &json!({"subscriptions": list}));
    }
    if let Some(res) = path.strip_prefix("/v1/") {
        if let Some(_topic) = res.strip_suffix(":publish") {
            return MockHttpResponse::json(200, &json!({"messageIds": ["1000000001"]}));
        }
        match method {
            "GET" => {
                if let Some(t) = st.pubsub_topics.get(res) {
                    return MockHttpResponse::json(200, t);
                }
            }
            "PUT" => {
                let obj = json!({"name": res});
                st.pubsub_topics.insert(res.to_string(), obj.clone());
                return MockHttpResponse::json(200, &obj);
            }
            "DELETE" => {
                st.pubsub_topics.remove(res);
                return MockHttpResponse::json(200, &json!({}));
            }
            _ => {}
        }
    }
    MockHttpResponse::not_found("Unknown pubsub path")
}

fn handle_secrets(st: &MockGcpState, _method: &str, path: &str) -> MockHttpResponse {
    if path.ends_with("/secrets") {
        let list: Vec<Value> = st.secrets.values().cloned().collect();
        return MockHttpResponse::json(200, &json!({"secrets": list}));
    }
    if let Some(rest) = path.strip_suffix(":access") {
        let parts: Vec<&str> = rest.split('/').collect();
        if parts.len() >= 6 {
            let sec = parts[parts.len() - 3];
            let ver = parts[parts.len() - 1];
            if let Some((_, data)) = st.secret_versions.get(&(sec.into(), ver.into())) {
                let b64 = base64::engine::general_purpose::STANDARD.encode(data);
                return MockHttpResponse::json(
                    200,
                    &json!({"name": rest.trim_start_matches("/v1/"), "payload": {"data": b64}}),
                );
            }
        }
    }
    if path.ends_with("/versions") {
        let parts: Vec<&str> = path.split('/').collect();
        let sec = parts[parts.len() - 2];
        let list: Vec<Value> = st
            .secret_versions
            .iter()
            .filter(|((s, _), _)| s == sec)
            .map(|(_, (v, _))| v.clone())
            .collect();
        return MockHttpResponse::json(200, &json!({"versions": list}));
    }
    if let Some(name) = path.rsplit('/').next()
        && let Some(s) = st.secrets.get(name)
    {
        return MockHttpResponse::json(200, s);
    }
    MockHttpResponse::not_found("Unknown secretmanager path")
}

fn handle_logging(st: &MockGcpState, method: &str, path: &str) -> MockHttpResponse {
    if method == "GET" && path.ends_with("/logs") {
        return MockHttpResponse::json(200, &json!({"logNames": st.logs}));
    }
    if method == "POST" && path == "/v2/entries:list" {
        return MockHttpResponse::json(200, &json!({"entries": st.log_entries}));
    }
    if method == "GET" && path.ends_with("/sinks") {
        return MockHttpResponse::json(200, &json!({"sinks": st.log_sinks}));
    }
    MockHttpResponse::not_found("Unknown logging path")
}

fn handle_dns(st: &MockGcpState, _method: &str, path: &str) -> MockHttpResponse {
    if path.ends_with("/managedZones") {
        let list: Vec<Value> = st.dns_zones.values().cloned().collect();
        return MockHttpResponse::json(200, &json!({"managedZones": list}));
    }
    if path.ends_with("/rrsets") {
        let parts: Vec<&str> = path.split('/').collect();
        let zone = parts[parts.len() - 2];
        let list = st.dns_rrsets.get(zone).cloned().unwrap_or_default();
        return MockHttpResponse::json(200, &json!({"rrsets": list}));
    }
    if let Some(z) = path.rsplit('/').next()
        && let Some(val) = st.dns_zones.get(z)
    {
        return MockHttpResponse::json(200, val);
    }
    MockHttpResponse::not_found("Unknown dns path")
}

fn handle_kms(st: &MockGcpState, _method: &str, path: &str) -> MockHttpResponse {
    if path.ends_with("/keyRings") {
        return MockHttpResponse::json(200, &json!({"keyRings": st.kms_keyrings}));
    }
    if path.ends_with("/cryptoKeys") {
        return MockHttpResponse::json(200, &json!({"cryptoKeys": st.kms_keys}));
    }
    MockHttpResponse::not_found("Unknown kms path")
}

fn handle_sql(st: &MockGcpState, _method: &str, path: &str) -> MockHttpResponse {
    if path.ends_with("/instances") {
        let list: Vec<Value> = st.sql_instances.values().cloned().collect();
        return MockHttpResponse::json(200, &json!({"items": list}));
    }
    if path.ends_with("/databases") {
        let parts: Vec<&str> = path.split('/').collect();
        let inst = parts[parts.len() - 2];
        let list = st.sql_databases.get(inst).cloned().unwrap_or_default();
        return MockHttpResponse::json(200, &json!({"items": list}));
    }
    if let Some(inst) = path.rsplit('/').next()
        && let Some(val) = st.sql_instances.get(inst)
    {
        return MockHttpResponse::json(200, val);
    }
    MockHttpResponse::not_found("Unknown sql path")
}

fn handle_ar(st: &MockGcpState, _method: &str, path: &str) -> MockHttpResponse {
    if path.ends_with("/locations") {
        return MockHttpResponse::json(
            200,
            &json!({"locations": [{
                "name": "projects/demo-proj/locations/us-central1",
                "locationId": "us-central1",
                "labels": {"cloud.googleapis.com/region": "us-central1"}
            }]}),
        );
    }
    if path.ends_with("/repositories") {
        let list: Vec<Value> = st.ar_repos.values().cloned().collect();
        return MockHttpResponse::json(200, &json!({"repositories": list}));
    }
    if let Some(r) = path.rsplit('/').next()
        && let Some(val) = st.ar_repos.get(r)
    {
        return MockHttpResponse::json(200, val);
    }
    MockHttpResponse::not_found("Unknown artifactregistry path")
}

fn handle_builds(st: &MockGcpState, _method: &str, path: &str) -> MockHttpResponse {
    if path.ends_with("/builds") {
        let list: Vec<Value> = st.builds.values().cloned().collect();
        return MockHttpResponse::json(200, &json!({"builds": list}));
    }
    if let Some(b) = path.rsplit('/').next()
        && let Some(val) = st.builds.get(b)
    {
        return MockHttpResponse::json(200, val);
    }
    MockHttpResponse::not_found("Unknown cloudbuild path")
}

fn handle_functions(st: &MockGcpState, _method: &str, path: &str) -> MockHttpResponse {
    if path.ends_with("/functions") {
        let list: Vec<Value> = st.functions.values().cloned().collect();
        return MockHttpResponse::json(200, &json!({"functions": list}));
    }
    if let Some(f) = path.rsplit('/').next()
        && let Some(val) = st.functions.get(f)
    {
        return MockHttpResponse::json(200, val);
    }
    MockHttpResponse::not_found("Unknown cloudfunctions path")
}

fn handle_generic_api(service: &str, method: &str, path: &str, _body: &[u8]) -> MockHttpResponse {
    match method {
        "GET" => MockHttpResponse::json(
            200,
            &json!({
                "name": path.trim_start_matches('/'),
                "service": service,
                "items": []
            }),
        ),
        "POST" | "PUT" | "PATCH" => MockHttpResponse::json(
            200,
            &json!({
                "name": format!("operations/{service}.mock-op-1"),
                "done": true
            }),
        ),
        "DELETE" => MockHttpResponse::json(200, &json!({})),
        _ => MockHttpResponse::json(200, &json!({})),
    }
}
