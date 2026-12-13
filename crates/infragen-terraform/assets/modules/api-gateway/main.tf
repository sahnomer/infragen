# API Gateway front door owned by the edge layer.
#  - HTTP API: cheapest and fastest; the platform layer adds the Lambda integration and routes.
#  - REST API: chosen when a WAF is required (HTTP APIs cannot be associated with WAF). Its
#    OpenAPI body proxies to the Lambda function by its deterministic ARN, so the stage (and
#    the WAF association) can exist before the platform layer creates the function.

data "aws_caller_identity" "current" {}
data "aws_region" "current" {}
data "aws_partition" "current" {}

locals {
  http       = var.protocol == "HTTP"
  lambda_arn = "arn:${data.aws_partition.current.partition}:lambda:${data.aws_region.current.region}:${data.aws_caller_identity.current.account_id}:function:${var.lambda_function_name}"
  access_log_format = jsonencode({
    requestId = "$context.requestId"
    ip        = "$context.identity.sourceIp"
    method    = "$context.httpMethod"
    path      = "$context.path"
    status    = "$context.status"
    latency   = "$context.responseLatency"
  })
}

resource "aws_cloudwatch_log_group" "access" {
  name              = "/aws/apigateway/${var.name}"
  retention_in_days = var.log_retention_days
  kms_key_id        = var.logs_kms_key_arn
  tags              = var.tags
}

# --- HTTP API ----------------------------------------------------------------------------

resource "aws_apigatewayv2_api" "this" {
  count = local.http ? 1 : 0

  name          = var.name
  protocol_type = "HTTP"
  tags          = var.tags
}

resource "aws_apigatewayv2_stage" "default" {
  count = local.http ? 1 : 0

  api_id      = aws_apigatewayv2_api.this[0].id
  name        = "$default"
  auto_deploy = true

  default_route_settings {
    throttling_burst_limit = var.throttling_burst_limit
    throttling_rate_limit  = var.throttling_rate_limit
  }

  access_log_settings {
    destination_arn = aws_cloudwatch_log_group.access.arn
    format          = local.access_log_format
  }

  tags = var.tags
}

# --- REST API ----------------------------------------------------------------------------

resource "aws_api_gateway_rest_api" "this" {
  count = local.http ? 0 : 1

  name = var.name

  endpoint_configuration {
    types = ["REGIONAL"]
  }

  body = jsonencode({
    openapi = "3.0.1"
    info    = { title = var.name, version = "1" }
    paths = {
      "/{proxy+}" = {
        x-amazon-apigateway-any-method = {
          x-amazon-apigateway-integration = {
            type       = "aws_proxy"
            httpMethod = "POST"
            uri        = "arn:${data.aws_partition.current.partition}:apigateway:${data.aws_region.current.region}:lambda:path/2015-03-31/functions/${local.lambda_arn}/invocations"
          }
        }
      }
    }
  })

  tags = var.tags
}

resource "aws_api_gateway_deployment" "this" {
  count = local.http ? 0 : 1

  rest_api_id = aws_api_gateway_rest_api.this[0].id

  triggers = {
    redeployment = sha1(aws_api_gateway_rest_api.this[0].body)
  }

  lifecycle {
    create_before_destroy = true
  }
}

resource "aws_api_gateway_stage" "this" {
  count = local.http ? 0 : 1

  rest_api_id          = aws_api_gateway_rest_api.this[0].id
  deployment_id        = aws_api_gateway_deployment.this[0].id
  stage_name           = var.stage_name
  xray_tracing_enabled = var.tracing

  access_log_settings {
    destination_arn = aws_cloudwatch_log_group.access.arn
    format          = local.access_log_format
  }

  tags = var.tags
}

resource "aws_api_gateway_method_settings" "all" {
  count = local.http ? 0 : 1

  rest_api_id = aws_api_gateway_rest_api.this[0].id
  stage_name  = aws_api_gateway_stage.this[0].stage_name
  method_path = "*/*"

  settings {
    metrics_enabled        = true
    throttling_burst_limit = var.throttling_burst_limit
    throttling_rate_limit  = var.throttling_rate_limit
  }
}
