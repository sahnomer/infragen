# Inputs from the data and edge layers, and the per-workload wiring that does not depend on
# the compute platform: environment variables, least-privilege IAM statements, and security
# group rules that let each workload (and only that workload) reach its data stores.

data "aws_ssm_parameter" "data" {
  for_each = toset(var.data_parameters)

  name = "${var.ssm_prefix}/data/${each.key}"
}

data "aws_ssm_parameter" "edge" {
  for_each = toset(var.edge_parameters)

  name = "${var.ssm_prefix}/edge/${each.key}"
}

locals {
  data = { for k, p in data.aws_ssm_parameter.data : k => p.insecure_value }
  edge = { for k, p in data.aws_ssm_parameter.edge : k => p.insecure_value }

  env_key = { for name in distinct(flatten([for s in var.services : concat(s.databases, s.publishes, s.tables, s.buckets)])) : name => upper(replace(name, "-", "_")) }

  service_env = {
    for name, s in var.services : name => merge(
      { for db in s.databases : "DB_${local.env_key[db]}_HOST" => local.data["db_${db}_client_endpoint"] },
      { for db in s.databases : "DB_${local.env_key[db]}_SECRET_ARN" => local.data["db_${db}_secret_arn"] },
      { for q in s.publishes : "QUEUE_${local.env_key[q]}_URL" => local.data["queue_${q}_url"] },
      { for t in s.tables : "TABLE_${local.env_key[t]}" => local.data["table_${t}_name"] },
      { for b in s.buckets : "BUCKET_${local.env_key[b]}" => local.data["bucket_${b}_name"] },
      { for k in(s.cache ? ["CACHE_ENDPOINT"] : []) : k => local.data["cache_endpoint"] },
      { ENVIRONMENT = var.environment },
    )
  }

  service_statements = {
    for name, s in var.services : name => concat(
      s.consumes == null ? [] : [{
        sid       = "ConsumeQueue"
        actions   = ["sqs:ReceiveMessage", "sqs:DeleteMessage", "sqs:ChangeMessageVisibility", "sqs:GetQueueAttributes"]
        resources = [local.data["queue_${s.consumes}_arn"]]
      }],
      length(s.publishes) == 0 ? [] : [{
        sid       = "SendToQueues"
        actions   = ["sqs:SendMessage", "sqs:GetQueueAttributes"]
        resources = [for q in s.publishes : local.data["queue_${q}_arn"]]
      }],
      length(s.tables) == 0 ? [] : [{
        sid       = "ReadWriteTables"
        actions   = ["dynamodb:GetItem", "dynamodb:PutItem", "dynamodb:UpdateItem", "dynamodb:DeleteItem", "dynamodb:Query", "dynamodb:BatchGetItem", "dynamodb:BatchWriteItem"]
        resources = flatten([for t in s.tables : [local.data["table_${t}_arn"], "${local.data["table_${t}_arn"]}/index/*"]])
      }],
      length(s.buckets) == 0 ? [] : [{
        sid       = "ReadWriteObjects"
        actions   = ["s3:GetObject", "s3:PutObject", "s3:DeleteObject"]
        resources = [for b in s.buckets : "${local.data["bucket_${b}_arn"]}/*"]
      }],
      # ECS injects database credentials through the execution role; Lambda and pods read the
      # secret themselves at startup.
      var.platform == "ecs-fargate" || length(s.databases) == 0 ? [] : [{
        sid       = "ReadDatabaseSecret"
        actions   = ["secretsmanager:GetSecretValue"]
        resources = [for db in s.databases : local.data["db_${db}_secret_arn"]]
      }],
      length(var.cmk_purposes) == 0 ? [] : [{
        sid       = "UseDataKey"
        actions   = ["kms:Decrypt", "kms:GenerateDataKey"]
        resources = compact([local.kms.data])
      }],
    )
  }

  # One rule per (security group, data store): on EKS every workload shares the node group.
  db_access = {
    for pair in distinct(flatten([
      for name, s in var.services : [for db in s.databases : { sg = local.workload_sg_key[name], db = db }]
    ])) : "${pair.sg}-${pair.db}" => pair
  }
  cache_access = toset(distinct([for name, s in var.services : local.workload_sg_key[name] if s.cache]))
}

resource "aws_vpc_security_group_ingress_rule" "db" {
  for_each = local.db_access

  security_group_id            = local.data["db_${each.value.db}_client_security_group_id"]
  description                  = "From ${each.value.sg}"
  referenced_security_group_id = local.workload_security_groups[each.value.sg]
  ip_protocol                  = "tcp"
  from_port                    = var.database_ports[each.value.db]
  to_port                      = var.database_ports[each.value.db]
}

resource "aws_vpc_security_group_ingress_rule" "cache" {
  for_each = local.cache_access

  security_group_id            = local.data["cache_security_group_id"]
  description                  = "From ${each.key}"
  referenced_security_group_id = local.workload_security_groups[each.key]
  ip_protocol                  = "tcp"
  from_port                    = 6379
  to_port                      = 6380
}
