module "rds" {
  for_each = var.rds_databases
  source   = "../../../modules/rds"

  name                  = "${var.name_prefix}-${each.key}"
  engine                = each.value.engine
  engine_version        = each.value.engine_version
  instance_class        = each.value.instance_class
  multi_az              = each.value.multi_az
  storage_gb            = each.value.storage_gb
  backup_retention_days = each.value.backup_retention_days
  deletion_protection   = each.value.deletion_protection
  vpc_id                = local.network.vpc_id
  db_subnet_group_name  = local.network.database_subnet_group_name
  kms_key_arn           = local.kms.data
}

module "rds_proxy" {
  for_each = { for k, v in var.rds_databases : k => v if v.proxy }
  source   = "../../../modules/rds-proxy"

  name                 = "${var.name_prefix}-${each.key}"
  engine               = each.value.engine
  db_identifier        = "${var.name_prefix}-${each.key}"
  cluster              = false
  port                 = module.rds[each.key].port
  secret_arn           = module.rds[each.key].master_secret_arn
  kms_key_arn          = local.kms.data
  vpc_id               = local.network.vpc_id
  subnet_ids           = local.network.private_subnet_ids
  db_security_group_id = module.rds[each.key].security_group_id

  depends_on = [module.rds]
}

module "rds_outputs" {
  source = "../../../modules/ssm-outputs"

  prefix = "${var.ssm_prefix}/data"
  values = merge([
    for k, db in module.rds : {
      "db_${k}_identifier"               = "${var.name_prefix}-${k}"
      "db_${k}_secret_arn"               = db.master_secret_arn
      "db_${k}_client_endpoint"          = contains(keys(module.rds_proxy), k) ? module.rds_proxy[k].endpoint : db.endpoint
      "db_${k}_client_security_group_id" = contains(keys(module.rds_proxy), k) ? module.rds_proxy[k].security_group_id : db.security_group_id
    }
  ]...)
}
