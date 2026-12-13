module "api" {
  source = "../../../modules/api-gateway"

  name                   = var.api.name
  protocol               = var.api.protocol
  lambda_function_name   = var.api.lambda_function_name
  throttling_rate_limit  = var.api.throttling_rate_limit
  throttling_burst_limit = var.api.throttling_burst_limit
  tracing                = var.api.tracing
  logs_kms_key_arn       = local.kms.logs
}

locals {
  waf_targets = compact([module.api.stage_arn])
}

module "api_outputs" {
  source = "../../../modules/ssm-outputs"

  prefix = "${var.ssm_prefix}/edge"
  values = {
    api_id            = module.api.api_id
    api_execution_arn = module.api.execution_arn
    api_name          = module.api.api_name
    api_stage         = module.api.stage_name
    api_protocol      = var.api.protocol
  }
}
