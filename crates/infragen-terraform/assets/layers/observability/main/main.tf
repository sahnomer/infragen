# Names of compute and data resources are deterministic (name_prefix + workload), so only
# values AWS generates (ALB suffix, API id) are read from the edge layer.

data "aws_ssm_parameter" "edge" {
  for_each = toset(var.edge_parameters)

  name = "${var.ssm_prefix}/edge/${each.key}"
}

locals {
  edge = { for k, p in data.aws_ssm_parameter.edge : k => p.insecure_value }
}

module "observability" {
  source = "../../../modules/observability"

  name                     = var.name_prefix
  environment              = var.environment
  error_rate_threshold_pct = var.slo.error_rate_threshold_pct
  latency_p99_ms           = var.slo.latency_p99_ms

  alb_arn_suffix            = lookup(local.edge, "alb_arn_suffix", null)
  target_group_arn_suffixes = { for s in var.public_services : s => local.edge["target_group_${s}_arn_suffix"] if contains(keys(local.edge), "target_group_${s}_arn_suffix") }
  api_gateway = contains(keys(local.edge), "api_id") ? {
    http  = local.edge["api_protocol"] == "HTTP"
    id    = local.edge["api_id"]
    name  = local.edge["api_name"]
    stage = local.edge["api_stage"]
  } : null

  lambda_function_names = [for s in var.lambda_functions : "${var.name_prefix}-${s}"]
  ecs_cluster_name      = length(var.ecs_services) > 0 ? var.name_prefix : null
  ecs_service_names     = var.ecs_services
  databases = {
    for name, db in var.databases : name => {
      identifier = "${var.name_prefix}-${name}"
      cluster    = db.cluster
      storage_gb = db.storage_gb
    }
  }
  queue_names = [for q in var.queues : "${var.name_prefix}-${q}"]
  dlq_names   = [for q in var.queues : "${var.name_prefix}-${q}-dlq"]

  monthly_budget_usd = var.monthly_budget_usd
  alarm_emails       = var.alarm_emails
  managed_prometheus = var.managed_prometheus
  kms_key_arn        = local.kms.logs
}

module "outputs" {
  source = "../../../modules/ssm-outputs"

  prefix = "${var.ssm_prefix}/observability"
  values = { alarm_topic_arn = module.observability.alarm_topic_arn }
}
