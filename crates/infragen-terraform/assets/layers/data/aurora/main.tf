module "aurora" {
  for_each = var.aurora_clusters
  source   = "../../../modules/aurora"

  name                  = "${var.name_prefix}-${each.key}"
  engine                = each.value.engine
  engine_version        = each.value.engine_version
  instance_class        = each.value.instance_class
  instances             = each.value.instances
  acu_min               = each.value.acu_min
  acu_max               = each.value.acu_max
  backup_retention_days = each.value.backup_retention_days
  deletion_protection   = each.value.deletion_protection
  vpc_id                = local.network.vpc_id
  db_subnet_group_name  = local.network.database_subnet_group_name
  kms_key_arn           = local.kms.data
}

module "aurora_proxy" {
  for_each = { for k, v in var.aurora_clusters : k => v if v.proxy }
  source   = "../../../modules/rds-proxy"

  name                 = "${var.name_prefix}-${each.key}"
  engine               = each.value.engine
  db_identifier        = "${var.name_prefix}-${each.key}"
  cluster              = true
  port                 = module.aurora[each.key].port
  secret_arn           = module.aurora[each.key].master_secret_arn
  kms_key_arn          = local.kms.data
  vpc_id               = local.network.vpc_id
  subnet_ids           = local.network.private_subnet_ids
  db_security_group_id = module.aurora[each.key].security_group_id

  depends_on = [module.aurora]
}

module "aurora_outputs" {
  source = "../../../modules/ssm-outputs"

  prefix = "${var.ssm_prefix}/data"
  values = merge([
    for k, db in module.aurora : {
      "db_${k}_identifier"               = "${var.name_prefix}-${k}"
      "db_${k}_secret_arn"               = db.master_secret_arn
      "db_${k}_reader_endpoint"          = db.reader_endpoint
      "db_${k}_client_endpoint"          = contains(keys(module.aurora_proxy), k) ? module.aurora_proxy[k].endpoint : db.endpoint
      "db_${k}_client_security_group_id" = contains(keys(module.aurora_proxy), k) ? module.aurora_proxy[k].security_group_id : db.security_group_id
    }
  ]...)
}
