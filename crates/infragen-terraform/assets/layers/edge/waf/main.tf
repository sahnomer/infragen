module "waf" {
  source = "../../../modules/waf"

  name                     = "${var.name_prefix}-waf"
  resource_arns            = local.waf_targets
  rate_limit_per_5_minutes = var.waf_rate_limit_per_5_minutes
  logs_kms_key_arn         = local.kms.logs
}
