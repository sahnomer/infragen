module "cache" {
  source = "../../../modules/cache"

  name        = "${var.name_prefix}-cache"
  serverless  = var.cache.serverless
  node_type   = var.cache.node_type
  replicas    = var.cache.replicas
  multi_az    = var.cache.multi_az
  vpc_id      = local.network.vpc_id
  subnet_ids  = local.network.database_subnet_ids
  kms_key_arn = local.kms.data
}

module "cache_outputs" {
  source = "../../../modules/ssm-outputs"

  prefix = "${var.ssm_prefix}/data"
  values = {
    cache_endpoint          = module.cache.endpoint
    cache_security_group_id = module.cache.security_group_id
  }
}
