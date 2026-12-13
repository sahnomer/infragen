module "kms" {
  count  = length(var.cmk_purposes) > 0 ? 1 : 0
  source = "../../../modules/kms-keys"

  name     = var.name_prefix
  purposes = var.cmk_purposes
}

module "baseline" {
  source = "../../../modules/security-baseline"

  name                       = var.name_prefix
  manage_account_controls    = var.manage_account_controls
  guardduty_enabled          = var.guardduty_enabled
  config_enabled             = var.config_enabled
  security_hub_enabled       = var.security_hub_enabled
  security_hub_standard_arns = [for s in var.security_hub_standards : "arn:aws:securityhub:${var.region}::standards/${s}"]
  trail_retention_days       = var.trail_retention_days
  logs_kms_key_arn           = try(module.kms[0].key_arns["logs"], null)
}

module "outputs" {
  source = "../../../modules/ssm-outputs"

  prefix = "${var.ssm_prefix}/security-baseline"
  values = merge(
    { manages_account_controls = tostring(var.manage_account_controls) },
    { for purpose, arn in try(module.kms[0].key_arns, {}) : "kms_${purpose}_key_arn" => arn },
  )
}
