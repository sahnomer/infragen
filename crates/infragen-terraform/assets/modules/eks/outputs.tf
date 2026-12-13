output "cluster_name" {
  value = module.eks.cluster_name
}

output "cluster_endpoint" {
  value = module.eks.cluster_endpoint
}

output "node_security_group_id" {
  value = module.eks.node_security_group_id
}

output "workload_role_arns" {
  value = { for k, v in aws_iam_role.workload : k => v.arn }
}
