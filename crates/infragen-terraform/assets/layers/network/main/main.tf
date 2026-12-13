data "aws_availability_zones" "available" {
  state = "available"

  filter {
    name   = "opt-in-status"
    values = ["opt-in-not-required"]
  }
}

module "network" {
  source = "../../../modules/network"

  name                    = var.name_prefix
  cidr                    = var.cidr
  azs                     = slice(data.aws_availability_zones.available.names, 0, var.az_count)
  nat_strategy            = var.nat_strategy
  gateway_endpoints       = var.gateway_endpoints
  interface_endpoints     = var.interface_endpoints
  flow_log_retention_days = var.flow_log_retention_days
  logs_kms_key_arn        = local.kms.logs
}

module "outputs" {
  source = "../../../modules/ssm-outputs"

  prefix = "${var.ssm_prefix}/network"
  values = {
    vpc_id                     = module.network.vpc_id
    vpc_cidr_block             = module.network.vpc_cidr_block
    public_subnet_ids          = join(",", module.network.public_subnet_ids)
    private_subnet_ids         = join(",", module.network.private_subnet_ids)
    database_subnet_ids        = join(",", module.network.database_subnet_ids)
    database_subnet_group_name = module.network.database_subnet_group_name
  }
}
