module "alb" {
  source = "../../../modules/alb"

  name                = var.alb.name
  account_id          = var.account_id
  internet_facing     = var.alb.internet_facing
  vpc_id              = local.network.vpc_id
  vpc_cidr            = local.network.vpc_cidr_block
  subnet_ids          = var.alb.internet_facing ? local.network.public_subnet_ids : local.network.private_subnet_ids
  certificate_arn     = var.alb.certificate_arn
  services            = var.alb.services
  deletion_protection = var.alb.deletion_protection
}

locals {
  waf_targets = [module.alb.arn]
}

module "alb_outputs" {
  source = "../../../modules/ssm-outputs"

  prefix = "${var.ssm_prefix}/edge"
  values = merge(
    {
      alb_arn_suffix        = module.alb.arn_suffix
      alb_security_group_id = module.alb.security_group_id
      alb_dns_name          = module.alb.dns_name
    },
    { for k, arn in module.alb.target_group_arns : "target_group_${k}_arn" => arn },
    { for k, s in module.alb.target_group_arn_suffixes : "target_group_${k}_arn_suffix" => s },
  )
}
