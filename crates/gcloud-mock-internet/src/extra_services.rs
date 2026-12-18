use crate::state::MockHttpResponse;
use serde_json::json;

/// Deterministic mock responders for the full GCP API ecosystem
/// (Spanner, Bigtable, Firestore, Datastore, AlloyDB, Dataproc, Dataflow, Composer,
/// Scheduler, Tasks, Monitoring, Deploy, Eventarc, Redis, Memcache, Filestore,
/// App Engine, Vertex AI, Asset, OrgPolicy, PrivateCA, Endpoints, API Gateway, BigQuery).
pub fn handle_extended_service(
    service: &str,
    method: &str,
    path: &str,
    _body: &[u8],
) -> Option<MockHttpResponse> {
    // Handle regional hostnames like `us-central1-aiplatform`
    let base_svc = if service.ends_with("-aiplatform") {
        "aiplatform"
    } else {
        service
    };

    match base_svc {
        "spanner" => Some(handle_spanner(method, path)),
        "bigtableadmin" => Some(handle_bigtable(method, path)),
        "firestore" => Some(handle_firestore(method, path)),
        "datastore" => Some(handle_datastore(method, path)),
        "alloydb" => Some(handle_alloydb(method, path)),
        "dataproc" => Some(handle_dataproc(method, path)),
        "dataflow" => Some(handle_dataflow(method, path)),
        "composer" => Some(handle_composer(method, path)),
        "cloudscheduler" => Some(handle_scheduler(method, path)),
        "cloudtasks" => Some(handle_tasks(method, path)),
        "monitoring" => Some(handle_monitoring(method, path)),
        "clouddeploy" => Some(handle_deploy(method, path)),
        "eventarc" => Some(handle_eventarc(method, path)),
        "redis" => Some(handle_redis(method, path)),
        "memcache" => Some(handle_memcache(method, path)),
        "file" => Some(handle_filestore(method, path)),
        "appengine" => Some(handle_appengine(method, path)),
        "aiplatform" => Some(handle_aiplatform(method, path)),
        "cloudasset" => Some(handle_asset(method, path)),
        "orgpolicy" => Some(handle_orgpolicy(method, path)),
        "privateca" => Some(handle_privateca(method, path)),
        "servicemanagement" => Some(handle_endpoints(method, path)),
        "apigateway" => Some(handle_apigateway(method, path)),
        "bigquery" => Some(handle_bigquery(method, path)),
        _ => None,
    }
}

fn handle_spanner(_method: &str, path: &str) -> MockHttpResponse {
    if path.ends_with("/instances") {
        MockHttpResponse::json(
            200,
            &json!({"instances": [{
                "name": "projects/demo-proj/instances/prod-spanner",
                "config": "projects/demo-proj/instanceConfigs/regional-us-central1",
                "displayName": "Prod Spanner",
                "nodeCount": 1,
                "processingUnits": 1000,
                "state": "READY"
            }]}),
        )
    } else if path.ends_with("/databases") {
        MockHttpResponse::json(
            200,
            &json!({"databases": [{
                "name": "projects/demo-proj/instances/prod-spanner/databases/orders",
                "state": "READY",
                "databaseDialect": "GOOGLE_STANDARD_SQL",
                "enableDropProtection": false
            }]}),
        )
    } else if path.ends_with("/instanceConfigs") {
        MockHttpResponse::json(
            200,
            &json!({"instanceConfigs": [{
                "name": "projects/demo-proj/instanceConfigs/regional-us-central1",
                "displayName": "us-central1"
            }]}),
        )
    } else if path.contains("/databases/") {
        MockHttpResponse::json(
            200,
            &json!({
                "name": path.trim_start_matches("/v1/"),
                "state": "READY",
                "databaseDialect": "GOOGLE_STANDARD_SQL"
            }),
        )
    } else {
        MockHttpResponse::json(
            200,
            &json!({
                "name": path.trim_start_matches("/v1/"),
                "config": "projects/demo-proj/instanceConfigs/regional-us-central1",
                "displayName": "Prod Spanner",
                "nodeCount": 1,
                "processingUnits": 1000,
                "state": "READY"
            }),
        )
    }
}

fn handle_bigtable(_method: &str, path: &str) -> MockHttpResponse {
    if path.ends_with("/instances") {
        MockHttpResponse::json(
            200,
            &json!({"instances": [{
                "name": "projects/demo-proj/instances/bt-prod",
                "displayName": "BT Prod",
                "state": "READY",
                "type": "PRODUCTION"
            }]}),
        )
    } else if path.ends_with("/clusters") {
        MockHttpResponse::json(
            200,
            &json!({"clusters": [{
                "name": "projects/demo-proj/instances/bt-prod/clusters/bt-c1",
                "location": "projects/demo-proj/locations/us-central1-b",
                "serveNodes": 3,
                "defaultStorageType": "SSD",
                "state": "READY"
            }]}),
        )
    } else if path.ends_with("/tables") {
        MockHttpResponse::json(
            200,
            &json!({"tables": [{"name": "projects/demo-proj/instances/bt-prod/tables/metrics"}]}),
        )
    } else {
        MockHttpResponse::json(
            200,
            &json!({
                "name": path.trim_start_matches("/v2/"),
                "displayName": "BT Prod",
                "state": "READY"
            }),
        )
    }
}

fn handle_firestore(_method: &str, path: &str) -> MockHttpResponse {
    if path.ends_with("/databases") {
        MockHttpResponse::json(
            200,
            &json!({"databases": [{
                "name": "projects/demo-proj/databases/(default)",
                "locationId": "nam5",
                "type": "FIRESTORE_NATIVE",
                "concurrencyMode": "OPTIMISTIC"
            }]}),
        )
    } else if path.ends_with("/operations") {
        MockHttpResponse::json(200, &json!({"operations": []}))
    } else {
        MockHttpResponse::json(
            200,
            &json!({
                "name": "projects/demo-proj/databases/(default)",
                "locationId": "nam5",
                "type": "FIRESTORE_NATIVE"
            }),
        )
    }
}

fn handle_datastore(_method: &str, path: &str) -> MockHttpResponse {
    if path.ends_with("/indexes") {
        MockHttpResponse::json(
            200,
            &json!({"indexes": [{
                "indexId": "idx-1",
                "kind": "Task",
                "state": "READY"
            }]}),
        )
    } else {
        MockHttpResponse::json(200, &json!({"operations": []}))
    }
}

fn handle_alloydb(_method: &str, path: &str) -> MockHttpResponse {
    if path.ends_with("/clusters") {
        MockHttpResponse::json(
            200,
            &json!({"clusters": [{
                "name": "projects/demo-proj/locations/us-central1/clusters/alloy-1",
                "state": "READY",
                "clusterType": "PRIMARY"
            }]}),
        )
    } else if path.ends_with("/instances") {
        MockHttpResponse::json(
            200,
            &json!({"instances": [{
                "name": "projects/demo-proj/locations/us-central1/clusters/alloy-1/instances/primary-1",
                "instanceType": "PRIMARY",
                "state": "READY"
            }]}),
        )
    } else {
        MockHttpResponse::json(
            200,
            &json!({
                "name": path.trim_start_matches("/v1/"),
                "state": "READY",
                "clusterType": "PRIMARY"
            }),
        )
    }
}

fn handle_dataproc(_method: &str, path: &str) -> MockHttpResponse {
    if path.ends_with("/clusters") {
        MockHttpResponse::json(
            200,
            &json!({"clusters": [{
                "clusterName": "spark-1",
                "projectId": "demo-proj",
                "status": {"state": "RUNNING"},
                "config": {"workerConfig": {"numInstances": 2}}
            }]}),
        )
    } else if path.ends_with("/jobs") {
        MockHttpResponse::json(
            200,
            &json!({"jobs": [{
                "reference": {"jobId": "job-1001", "projectId": "demo-proj"},
                "status": {"state": "DONE"}
            }]}),
        )
    } else {
        MockHttpResponse::json(
            200,
            &json!({
                "clusterName": "spark-1",
                "projectId": "demo-proj",
                "status": {"state": "RUNNING"}
            }),
        )
    }
}

fn handle_dataflow(_method: &str, path: &str) -> MockHttpResponse {
    if path.ends_with("/jobs") {
        MockHttpResponse::json(
            200,
            &json!({"jobs": [{
                "id": "2025-02-01_00_00_00-12345",
                "name": "streaming-etl",
                "type": "JOB_TYPE_STREAMING",
                "currentState": "JOB_STATE_RUNNING",
                "location": "us-central1",
                "createTime": "2025-02-01T00:00:00Z"
            }]}),
        )
    } else {
        MockHttpResponse::json(
            200,
            &json!({
                "id": "2025-02-01_00_00_00-12345",
                "name": "streaming-etl",
                "currentState": "JOB_STATE_RUNNING"
            }),
        )
    }
}

fn handle_composer(_method: &str, path: &str) -> MockHttpResponse {
    if path.ends_with("/environments") {
        MockHttpResponse::json(
            200,
            &json!({"environments": [{
                "name": "projects/demo-proj/locations/us-central1/environments/airflow-prod",
                "state": "RUNNING",
                "createTime": "2025-01-10T00:00:00Z"
            }]}),
        )
    } else {
        MockHttpResponse::json(
            200,
            &json!({
                "name": path.trim_start_matches("/v1/"),
                "state": "RUNNING"
            }),
        )
    }
}

fn handle_scheduler(_method: &str, path: &str) -> MockHttpResponse {
    if path.ends_with("/jobs") {
        MockHttpResponse::json(
            200,
            &json!({"jobs": [{
                "name": "projects/demo-proj/locations/us-central1/jobs/daily-backup",
                "schedule": "0 2 * * *",
                "state": "ENABLED"
            }]}),
        )
    } else {
        MockHttpResponse::json(
            200,
            &json!({
                "name": "projects/demo-proj/locations/us-central1/jobs/daily-backup",
                "schedule": "0 2 * * *",
                "state": if path.ends_with(":pause") { "PAUSED" } else { "ENABLED" }
            }),
        )
    }
}

fn handle_tasks(_method: &str, path: &str) -> MockHttpResponse {
    if path.ends_with("/queues") {
        MockHttpResponse::json(
            200,
            &json!({"queues": [{
                "name": "projects/demo-proj/locations/us-central1/queues/email-queue",
                "state": "RUNNING"
            }]}),
        )
    } else {
        MockHttpResponse::json(
            200,
            &json!({
                "name": path.trim_start_matches("/v2/"),
                "state": "RUNNING"
            }),
        )
    }
}

fn handle_monitoring(_method: &str, path: &str) -> MockHttpResponse {
    if path.ends_with("/alertPolicies") {
        MockHttpResponse::json(
            200,
            &json!({"alertPolicies": [{
                "name": "projects/demo-proj/alertPolicies/1001",
                "displayName": "High CPU",
                "enabled": true
            }]}),
        )
    } else if path.ends_with("/notificationChannels") {
        MockHttpResponse::json(
            200,
            &json!({"notificationChannels": [{
                "name": "projects/demo-proj/notificationChannels/2001",
                "displayName": "Ops Email",
                "type": "email"
            }]}),
        )
    } else if path.ends_with("/dashboards") {
        MockHttpResponse::json(
            200,
            &json!({"dashboards": [{
                "name": "projects/demo-proj/dashboards/3001",
                "displayName": "Prod Overview"
            }]}),
        )
    } else {
        MockHttpResponse::json(200, &json!({"uptimeCheckConfigs": []}))
    }
}

fn handle_deploy(_method: &str, path: &str) -> MockHttpResponse {
    if path.ends_with("/deliveryPipelines") {
        MockHttpResponse::json(
            200,
            &json!({"deliveryPipelines": [{
                "name": "projects/demo-proj/locations/us-central1/deliveryPipelines/app-pipe",
                "description": "Main pipeline"
            }]}),
        )
    } else {
        MockHttpResponse::json(
            200,
            &json!({"targets": [{
                "name": "projects/demo-proj/locations/us-central1/targets/prod-gke"
            }]}),
        )
    }
}

fn handle_eventarc(_method: &str, path: &str) -> MockHttpResponse {
    if path.ends_with("/triggers") {
        MockHttpResponse::json(
            200,
            &json!({"triggers": [{
                "name": "projects/demo-proj/locations/us-central1/triggers/audit-trigger"
            }]}),
        )
    } else {
        MockHttpResponse::json(
            200,
            &json!({"channels": [{
                "name": "projects/demo-proj/locations/us-central1/channels/partner-ch",
                "state": "ACTIVE"
            }]}),
        )
    }
}

fn handle_redis(_method: &str, path: &str) -> MockHttpResponse {
    if path.ends_with("/instances") {
        MockHttpResponse::json(
            200,
            &json!({"instances": [{
                "name": "projects/demo-proj/locations/us-central1/instances/cache-1",
                "redisVersion": "REDIS_7_0",
                "tier": "STANDARD_HA",
                "memorySizeGb": 5,
                "host": "10.0.0.5",
                "port": 6379,
                "state": "READY"
            }]}),
        )
    } else {
        MockHttpResponse::json(
            200,
            &json!({
                "name": path.trim_start_matches("/v1/"),
                "redisVersion": "REDIS_7_0",
                "tier": "STANDARD_HA",
                "memorySizeGb": 5,
                "state": "READY"
            }),
        )
    }
}

fn handle_memcache(_method: &str, _path: &str) -> MockHttpResponse {
    MockHttpResponse::json(
        200,
        &json!({"instances": [{
            "name": "projects/demo-proj/locations/us-central1/instances/mc-1",
            "state": "READY"
        }]}),
    )
}

fn handle_filestore(_method: &str, path: &str) -> MockHttpResponse {
    if path.ends_with("/instances") {
        MockHttpResponse::json(
            200,
            &json!({"instances": [{
                "name": "projects/demo-proj/locations/us-central1-a/instances/nfs-1",
                "tier": "BASIC_HDD",
                "state": "READY"
            }]}),
        )
    } else {
        MockHttpResponse::json(
            200,
            &json!({
                "name": path.trim_start_matches("/v1/"),
                "tier": "BASIC_HDD",
                "state": "READY"
            }),
        )
    }
}

fn handle_appengine(_method: &str, path: &str) -> MockHttpResponse {
    if path.ends_with("/services") {
        MockHttpResponse::json(
            200,
            &json!({"services": [{"id": "default", "name": "apps/demo-proj/services/default"}]}),
        )
    } else if path.ends_with("/versions") {
        MockHttpResponse::json(
            200,
            &json!({"versions": [{"id": "v1", "servingStatus": "SERVING"}]}),
        )
    } else {
        MockHttpResponse::json(
            200,
            &json!({
                "id": "demo-proj",
                "name": "apps/demo-proj",
                "locationId": "us-central",
                "servingStatus": "SERVING"
            }),
        )
    }
}

fn handle_aiplatform(_method: &str, path: &str) -> MockHttpResponse {
    if path.ends_with("/models") {
        MockHttpResponse::json(
            200,
            &json!({"models": [{
                "name": "projects/demo-proj/locations/us-central1/models/1001",
                "displayName": "fraud-detector"
            }]}),
        )
    } else if path.ends_with("/endpoints") {
        MockHttpResponse::json(
            200,
            &json!({"endpoints": [{
                "name": "projects/demo-proj/locations/us-central1/endpoints/2001",
                "displayName": "fraud-ep"
            }]}),
        )
    } else if path.ends_with("/datasets") {
        MockHttpResponse::json(
            200,
            &json!({"datasets": [{
                "name": "projects/demo-proj/locations/us-central1/datasets/3001",
                "displayName": "transactions"
            }]}),
        )
    } else if path.ends_with("/customJobs") {
        MockHttpResponse::json(
            200,
            &json!({"customJobs": [{
                "name": "projects/demo-proj/locations/us-central1/customJobs/4001",
                "displayName": "train-run-1",
                "state": "JOB_STATE_SUCCEEDED"
            }]}),
        )
    } else {
        MockHttpResponse::json(200, &json!({}))
    }
}

fn handle_asset(_method: &str, _path: &str) -> MockHttpResponse {
    MockHttpResponse::json(
        200,
        &json!({"results": [{
            "name": "//compute.googleapis.com/projects/demo-proj/zones/us-central1-a/instances/web-1",
            "assetType": "compute.googleapis.com/Instance",
            "project": "projects/123456789012"
        }]}),
    )
}

fn handle_orgpolicy(_method: &str, _path: &str) -> MockHttpResponse {
    MockHttpResponse::json(
        200,
        &json!({"policies": [{
            "name": "projects/demo-proj/policies/compute.disableSerialPortAccess"
        }]}),
    )
}

fn handle_privateca(_method: &str, _path: &str) -> MockHttpResponse {
    MockHttpResponse::json(
        200,
        &json!({"caPools": [{
            "name": "projects/demo-proj/locations/us-central1/caPools/internal-ca",
            "tier": "DEVOPS"
        }]}),
    )
}

fn handle_endpoints(_method: &str, _path: &str) -> MockHttpResponse {
    MockHttpResponse::json(
        200,
        &json!({"services": [{"serviceName": "api.endpoints.demo-proj.cloud.goog"}]}),
    )
}

fn handle_apigateway(_method: &str, _path: &str) -> MockHttpResponse {
    MockHttpResponse::json(
        200,
        &json!({"apis": [{
            "name": "projects/demo-proj/locations/global/apis/public-api",
            "displayName": "Public API",
            "state": "ACTIVE"
        }]}),
    )
}

fn handle_bigquery(method: &str, path: &str) -> MockHttpResponse {
    if method == "POST" && path.ends_with("/queries") {
        MockHttpResponse::json(
            200,
            &json!({
                "jobComplete": true,
                "schema": {"fields": [{"name": "answer", "type": "INTEGER"}]},
                "rows": [{"f": [{"v": "42"}]}]
            }),
        )
    } else if path.ends_with("/datasets") {
        MockHttpResponse::json(
            200,
            &json!({"datasets": [{
                "id": "demo-proj:analytics",
                "datasetReference": {"datasetId": "analytics", "projectId": "demo-proj"},
                "location": "US"
            }]}),
        )
    } else if path.ends_with("/tables") {
        MockHttpResponse::json(
            200,
            &json!({"tables": [{
                "id": "demo-proj:analytics.events",
                "tableReference": {"projectId": "demo-proj", "datasetId": "analytics", "tableId": "events"},
                "type": "TABLE"
            }]}),
        )
    } else {
        MockHttpResponse::json(
            200,
            &json!({
                "id": "demo-proj:analytics",
                "datasetReference": {"datasetId": "analytics", "projectId": "demo-proj"},
                "location": "US"
            }),
        )
    }
}
