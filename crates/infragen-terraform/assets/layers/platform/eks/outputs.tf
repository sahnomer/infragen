output "eks_cluster_name" {
  value = module.eks.cluster_name
}

output "workload_role_arns" {
  description = "Pod Identity roles by service account."
  value       = module.eks.workload_role_arns
}
