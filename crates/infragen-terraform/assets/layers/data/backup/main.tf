# Copy target for cross-region backups (falls back to the home region when there is none,
# because a module with configuration_aliases always needs the provider passed in).
provider "aws" {
  alias  = "dr"
  region = coalesce(var.backup.dr_region, var.region)

  allowed_account_ids = [var.account_id]

  default_tags {
    tags = var.default_tags
  }
}

module "backup" {
  source = "../../../modules/backup"

  providers = {
    aws    = aws
    aws.dr = aws.dr
  }

  name                   = "${var.name_prefix}-backup"
  daily_retention_days   = var.backup.daily_retention_days
  monthly_retention_days = var.backup.monthly_retention_days
  dr_region              = var.backup.dr_region
  vault_lock             = var.backup.vault_lock
  kms_key_arn            = local.kms.backup
}
