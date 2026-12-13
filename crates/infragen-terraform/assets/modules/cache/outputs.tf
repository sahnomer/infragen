output "endpoint" {
  value = var.serverless ? aws_elasticache_serverless_cache.this[0].endpoint[0].address : aws_elasticache_replication_group.this[0].primary_endpoint_address
}

output "security_group_id" {
  value = aws_security_group.this.id
}
