module "function" {
  for_each = var.services
  source   = "../../../modules/lambda-function"

  name                 = each.key
  function_name        = "${var.name_prefix}-${each.key}"
  memory_mb            = each.value.memory_mb
  timeout_seconds      = each.value.timeout_seconds
  reserved_concurrency = each.value.max
  queue_arn            = each.value.consumes == null ? null : local.data["queue_${each.value.consumes}_arn"]
  vpc_id               = local.network.vpc_id
  subnet_ids           = local.network.private_subnet_ids
  environment          = local.service_env[each.key]
  policy_statements    = local.service_statements[each.key]
  tracing              = var.tracing
  kms_key_arn          = local.kms.data
  log_retention_days   = var.log_retention_days
  logs_kms_key_arn     = local.kms.logs
}

locals {
  workload_sg_key          = { for name in keys(var.services) : name => name }
  workload_security_groups = { for name, f in module.function : name => f.security_group_id }
  public_functions         = { for k, s in var.services : k => s if s.public }
  scheduled                = { for k, s in var.services : k => s if s.schedule != null }
  http_api                 = lookup(local.edge, "api_protocol", "") == "HTTP"
}

# --- Front door: the edge layer owns the API; this layer attaches the functions -----------

resource "aws_apigatewayv2_integration" "function" {
  for_each = local.http_api ? local.public_functions : {}

  api_id                 = local.edge["api_id"]
  integration_type       = "AWS_PROXY"
  integration_uri        = module.function[each.key].arn
  payload_format_version = "2.0"
}

resource "aws_apigatewayv2_route" "function" {
  for_each = local.http_api ? local.public_functions : {}

  api_id    = local.edge["api_id"]
  route_key = coalesce(each.value.route, "ANY /${each.key}/{proxy+}")
  target    = "integrations/${aws_apigatewayv2_integration.function[each.key].id}"
}

resource "aws_lambda_permission" "api" {
  for_each = local.public_functions

  statement_id  = "AllowApiGateway"
  action        = "lambda:InvokeFunction"
  function_name = module.function[each.key].function_name
  principal     = "apigateway.amazonaws.com"
  source_arn    = "${local.edge["api_execution_arn"]}/*/*"
}

# --- Scheduled jobs ----------------------------------------------------------------------

data "aws_iam_policy_document" "scheduler_assume" {
  count = length(local.scheduled) > 0 ? 1 : 0

  statement {
    actions = ["sts:AssumeRole"]

    principals {
      type        = "Service"
      identifiers = ["scheduler.amazonaws.com"]
    }
  }
}

resource "aws_iam_role" "scheduler" {
  count = length(local.scheduled) > 0 ? 1 : 0

  name               = "${var.name_prefix}-scheduler"
  assume_role_policy = data.aws_iam_policy_document.scheduler_assume[0].json
}

data "aws_iam_policy_document" "scheduler" {
  count = length(local.scheduled) > 0 ? 1 : 0

  statement {
    actions   = ["lambda:InvokeFunction"]
    resources = [for k in keys(local.scheduled) : module.function[k].arn]
  }
}

resource "aws_iam_role_policy" "scheduler" {
  count = length(local.scheduled) > 0 ? 1 : 0

  name   = "invoke-scheduled-functions"
  role   = aws_iam_role.scheduler[0].id
  policy = data.aws_iam_policy_document.scheduler[0].json
}

resource "aws_scheduler_schedule" "job" {
  for_each = local.scheduled

  name                = "${var.name_prefix}-${each.key}"
  schedule_expression = each.value.schedule

  flexible_time_window {
    mode = "OFF"
  }

  target {
    arn      = module.function[each.key].arn
    role_arn = aws_iam_role.scheduler[0].arn

    retry_policy {
      maximum_retry_attempts = 2
    }
  }
}

module "platform_outputs" {
  source = "../../../modules/ssm-outputs"

  prefix = "${var.ssm_prefix}/platform"
  values = { for k, f in module.function : "function_${k}_name" => f.function_name }
}
