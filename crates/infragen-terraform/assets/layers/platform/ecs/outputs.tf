output "ecs_cluster_name" {
  value = module.cluster.name
}

output "ecr_repositories" {
  description = "Push images here; services start once the tagged image exists."
  value       = { for k, r in aws_ecr_repository.service : k => r.repository_url }
}
