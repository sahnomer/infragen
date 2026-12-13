# ElastiCache for Valkey: serverless, or a node-based replication group with automatic
# failover across AZs. Encryption in transit and at rest always on.

resource "aws_security_group" "this" {
  name        = "${var.name}-cache"
  description = "Cache ${var.name}: ingress only from application security groups"
  vpc_id      = var.vpc_id
  tags        = var.tags
}

resource "aws_elasticache_serverless_cache" "this" {
  count = var.serverless ? 1 : 0

  name                 = var.name
  engine               = "valkey"
  major_engine_version = "8"
  subnet_ids           = var.subnet_ids
  security_group_ids   = [aws_security_group.this.id]
  kms_key_id           = var.kms_key_arn

  tags = var.tags
}

resource "aws_elasticache_subnet_group" "this" {
  count = var.serverless ? 0 : 1

  name       = var.name
  subnet_ids = var.subnet_ids
  tags       = var.tags
}

resource "aws_elasticache_replication_group" "this" {
  count = var.serverless ? 0 : 1

  replication_group_id = var.name
  description          = "Cache for ${var.name}"
  engine               = "valkey"
  engine_version       = "8.0"
  node_type            = var.node_type
  num_cache_clusters   = var.replicas + 1
  port                 = 6379

  automatic_failover_enabled = var.multi_az
  multi_az_enabled           = var.multi_az
  subnet_group_name          = aws_elasticache_subnet_group.this[0].name
  security_group_ids         = [aws_security_group.this.id]

  at_rest_encryption_enabled = true
  transit_encryption_enabled = true
  kms_key_id                 = var.kms_key_arn
  snapshot_retention_limit   = 1
  auto_minor_version_upgrade = true

  tags = var.tags
}
