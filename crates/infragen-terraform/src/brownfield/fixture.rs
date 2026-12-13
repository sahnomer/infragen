//! Offline inventory backed by an `aws.json` fixture (format: `scenarios/SCHEMA.md`).
//!
//! The file is a JSON object keyed `"service:Operation"` whose values are API response
//! bodies. Per-resource operations hold a map keyed by the resource they were called for:
//! `s3:GetPublicAccessBlock` / `s3:GetBucketVersioning` / `s3:GetBucketTagging` by bucket
//! name, `dynamodb:DescribeTable` / `dynamodb:DescribeContinuousBackups` by table name,
//! `sqs:GetQueueAttributes` / `sqs:ListQueueTags` by queue URL, `elbv2:DescribeListeners`
//! by load balancer ARN, `ecs:DescribeServices` by cluster name, `eks:DescribeCluster` by
//! cluster name, `lambda:ListTags` by function name. `_meta` holds `account_id`/`region`.
//! A missing key means "the API returned nothing".

use std::collections::BTreeMap;
use std::path::Path;

use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use super::model::*;
use super::{Inventory, InventoryError};

#[derive(Debug, Clone)]
pub struct FixtureInventory {
    label: String,
    data: Map<String, Value>,
}

impl FixtureInventory {
    pub fn from_path(path: &Path) -> Result<Self, InventoryError> {
        let label = path.display().to_string();
        let text = std::fs::read_to_string(path).map_err(|source| InventoryError::Io {
            path: label.clone(),
            source,
        })?;
        Self::from_json(&label, &text)
    }

    pub fn from_json(label: &str, json: &str) -> Result<Self, InventoryError> {
        let data: Map<String, Value> =
            serde_json::from_str(json).map_err(|e| InventoryError::Format {
                path: label.to_owned(),
                message: format!("not a JSON object: {e}"),
            })?;
        Ok(Self {
            label: label.to_owned(),
            data,
        })
    }

    fn err(&self, key: &str, e: impl std::fmt::Display) -> InventoryError {
        InventoryError::Format {
            path: self.label.clone(),
            message: format!("{key}: {e}"),
        }
    }

    /// `data[key][field]` deserialised as a list (empty when absent).
    fn list<T: DeserializeOwned>(&self, key: &str, field: &str) -> Result<Vec<T>, InventoryError> {
        match self.data.get(key).and_then(|v| v.get(field)) {
            None | Some(Value::Null) => Ok(Vec::new()),
            Some(v) => serde_json::from_value(v.clone()).map_err(|e| self.err(key, e)),
        }
    }

    /// `data[key][resource]`.
    fn per<'a>(&'a self, key: &str, resource: &str) -> Option<&'a Value> {
        self.data.get(key).and_then(|v| v.get(resource))
    }

    fn per_as<T: DeserializeOwned>(
        &self,
        key: &str,
        resource: &str,
        field: &str,
    ) -> Result<Option<T>, InventoryError> {
        match self.per(key, resource).and_then(|v| v.get(field)) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => serde_json::from_value(v.clone())
                .map(Some)
                .map_err(|e| self.err(key, e)),
        }
    }

    fn meta(&self, field: &str, default: &str) -> String {
        self.data
            .get("_meta")
            .and_then(|m| m.get(field))
            .and_then(Value::as_str)
            .unwrap_or(default)
            .to_owned()
    }
}

impl Inventory for FixtureInventory {
    fn source(&self) -> String {
        format!("fixture {}", self.label)
    }

    fn snapshot(&self) -> Result<Snapshot, InventoryError> {
        let mut s = Snapshot {
            account_id: self.meta("account_id", "123456789012"),
            region: self.meta("region", "us-east-1"),
            vpcs: self.list("ec2:DescribeVpcs", "Vpcs")?,
            subnets: self.list("ec2:DescribeSubnets", "Subnets")?,
            nat_gateways: self.list("ec2:DescribeNatGateways", "NatGateways")?,
            security_groups: self.list("ec2:DescribeSecurityGroups", "SecurityGroups")?,
            security_group_rules: self
                .list("ec2:DescribeSecurityGroupRules", "SecurityGroupRules")?,
            db_instances: self.list("rds:DescribeDBInstances", "DBInstances")?,
            db_clusters: self.list("rds:DescribeDBClusters", "DBClusters")?,
            load_balancers: self.list("elbv2:DescribeLoadBalancers", "LoadBalancers")?,
            ecs_clusters: self.list("ecs:DescribeClusters", "Clusters")?,
            functions: self.list("lambda:ListFunctions", "Functions")?,
            trails: self.list("cloudtrail:DescribeTrails", "trailList")?,
            guardduty_detectors: self.list("guardduty:ListDetectors", "DetectorIds")?,
            log_groups: self.list("logs:DescribeLogGroups", "logGroups")?,
            ..Snapshot::default()
        };

        #[derive(serde::Deserialize, Default)]
        #[serde(rename_all = "PascalCase", default)]
        struct Reservation {
            instances: Vec<Instance>,
        }
        let reservations: Vec<Reservation> = self.list("ec2:DescribeInstances", "Reservations")?;
        s.instances = reservations.into_iter().flat_map(|r| r.instances).collect();

        #[derive(serde::Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Named {
            name: String,
        }
        let buckets: Vec<Named> = self.list("s3:ListBuckets", "Buckets")?;
        for b in buckets {
            s.buckets.push(Bucket {
                public_access_block: self.per_as(
                    "s3:GetPublicAccessBlock",
                    &b.name,
                    "PublicAccessBlockConfiguration",
                )?,
                versioning: self.per_as("s3:GetBucketVersioning", &b.name, "Status")?,
                tags: self
                    .per_as("s3:GetBucketTagging", &b.name, "TagSet")?
                    .unwrap_or_default(),
                name: b.name,
            });
        }

        let tables: Vec<String> = self.list("dynamodb:ListTables", "TableNames")?;
        for name in tables {
            let mut t: Table = self
                .per_as("dynamodb:DescribeTable", &name, "Table")?
                .unwrap_or_else(|| Table {
                    table_name: name.clone(),
                    ..Table::default()
                });
            t.pitr_enabled = self
                .per("dynamodb:DescribeContinuousBackups", &name)
                .and_then(|v| v.pointer("/ContinuousBackupsDescription/PointInTimeRecoveryDescription/PointInTimeRecoveryStatus"))
                .and_then(Value::as_str)
                == Some("ENABLED");
            t.tags = self
                .per_as("dynamodb:ListTagsOfResource", &name, "Tags")?
                .unwrap_or_default();
            s.tables.push(t);
        }

        let urls: Vec<String> = self.list("sqs:ListQueues", "QueueUrls")?;
        for url in urls {
            let attributes: BTreeMap<String, String> = self
                .per_as("sqs:GetQueueAttributes", &url, "Attributes")?
                .unwrap_or_default();
            let tags: BTreeMap<String, String> = self
                .per_as("sqs:ListQueueTags", &url, "Tags")?
                .unwrap_or_default();
            let name = url.rsplit('/').next().unwrap_or(&url).to_owned();
            s.queues.push(Queue {
                url,
                name,
                attributes,
                tags,
            });
        }

        for lb in &mut s.load_balancers {
            lb.listeners = self
                .per_as(
                    "elbv2:DescribeListeners",
                    &lb.load_balancer_arn,
                    "Listeners",
                )?
                .unwrap_or_default();
            lb.tags = self
                .per_as("elbv2:DescribeTags", &lb.load_balancer_arn, "Tags")?
                .unwrap_or_default();
        }

        for c in &s.ecs_clusters {
            let services: Vec<EcsService> = self
                .per_as("ecs:DescribeServices", &c.cluster_name, "Services")?
                .unwrap_or_default();
            s.ecs_services.extend(services.into_iter().map(|mut svc| {
                svc.cluster_name = c.cluster_name.clone();
                svc
            }));
        }

        for f in &mut s.functions {
            f.tags = self
                .per_as("lambda:ListTags", &f.function_name, "Tags")?
                .unwrap_or_default();
        }

        let clusters: Vec<String> = self.list("eks:ListClusters", "clusters")?;
        for name in clusters {
            if let Some(c) = self.per_as::<EksCluster>("eks:DescribeCluster", &name, "cluster")? {
                s.eks_clusters.push(c);
            }
        }
        Ok(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_core_shapes_and_per_resource_maps() {
        let json = r#"{
          "_meta": {"account_id": "111122223333", "region": "eu-west-1"},
          "rds:DescribeDBInstances": {"DBInstances": [{"DBInstanceIdentifier": "orders", "Engine": "postgres", "DBInstanceClass": "db.t3.medium", "MultiAZ": true, "PubliclyAccessible": true}]},
          "s3:ListBuckets": {"Buckets": [{"Name": "logs"}]},
          "s3:GetPublicAccessBlock": {"logs": {"PublicAccessBlockConfiguration": {"BlockPublicAcls": true, "IgnorePublicAcls": true, "BlockPublicPolicy": false, "RestrictPublicBuckets": true}}},
          "sqs:ListQueues": {"QueueUrls": ["https://sqs.eu-west-1.amazonaws.com/111122223333/jobs"]}
        }"#;
        let s = FixtureInventory::from_json("t", json)
            .unwrap()
            .snapshot()
            .unwrap();
        assert_eq!(s.account_id, "111122223333");
        assert!(s.db_instances[0].multi_az && s.db_instances[0].publicly_accessible);
        assert!(
            !s.buckets[0]
                .public_access_block
                .as_ref()
                .unwrap()
                .all_blocked()
        );
        assert_eq!(s.queues[0].name, "jobs");
    }

    #[test]
    fn rejects_non_objects() {
        assert!(FixtureInventory::from_json("t", "[]").is_err());
    }
}
