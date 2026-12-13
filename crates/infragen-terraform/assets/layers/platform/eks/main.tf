resource "aws_ecr_repository" "service" {
  for_each = var.services

  name                 = "${var.name_prefix}/${each.key}"
  image_tag_mutability = "IMMUTABLE"

  image_scanning_configuration {
    scan_on_push = true
  }

  encryption_configuration {
    encryption_type = local.kms.data == null ? "AES256" : "KMS"
    kms_key         = local.kms.data
  }
}

module "eks" {
  source = "../../../modules/eks"

  name                = var.name_prefix
  kubernetes_version  = var.eks.kubernetes_version
  vpc_id              = local.network.vpc_id
  subnet_ids          = local.network.private_subnet_ids
  public_access_cidrs = var.eks.public_access_cidrs
  access_entries      = var.eks.access_entries
  node_instance_types = var.eks.node_instance_types
  node_min            = var.eks.node_min
  node_max            = var.eks.node_max
  kms_key_arn         = local.kms.data
  logs_kms_key_arn    = local.kms.logs
  log_retention_days  = var.log_retention_days

  workloads = {
    for name, s in var.services : name => {
      namespace  = var.eks.namespace
      statements = local.service_statements[name]
    }
  }
}

locals {
  workload_sg_key          = { for name in keys(var.services) : name => "nodes" }
  workload_security_groups = { nodes = module.eks.node_security_group_id }
  public_ports             = toset([for s in values(var.services) : tostring(s.port) if s.public && s.port != null])
}

# The ALB (edge layer) sends traffic straight to pod IPs registered by the AWS Load Balancer
# Controller's TargetGroupBinding; allow it on the service ports only.
resource "aws_vpc_security_group_ingress_rule" "nodes_from_alb" {
  for_each = lookup(local.edge, "alb_security_group_id", null) == null ? toset([]) : local.public_ports

  security_group_id            = module.eks.node_security_group_id
  description                  = "ALB to pods on ${each.key}"
  referenced_security_group_id = local.edge["alb_security_group_id"]
  ip_protocol                  = "tcp"
  from_port                    = tonumber(each.key)
  to_port                      = tonumber(each.key)
}

module "platform_outputs" {
  source = "../../../modules/ssm-outputs"

  prefix = "${var.ssm_prefix}/platform"
  values = merge(
    { eks_cluster_name = module.eks.cluster_name },
    { for k, arn in module.eks.workload_role_arns : "pod_role_${k}_arn" => arn },
  )
}
