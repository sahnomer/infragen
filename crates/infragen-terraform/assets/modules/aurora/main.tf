# Aurora PostgreSQL/MySQL: provisioned writer (+ readers in other AZs for fast failover)
# or Serverless v2. Encrypted, private, password managed by Secrets Manager.

locals {
  engine     = var.engine == "postgres" ? "aurora-postgresql" : "aurora-mysql"
  port       = var.engine == "postgres" ? 5432 : 3306
  serverless = var.instance_class == null
  family     = var.engine == "postgres" ? "aurora-postgresql${split(".", var.engine_version)[0]}" : "aurora-mysql8.0"
}

resource "aws_security_group" "this" {
  name        = "${var.name}-db"
  description = "Database ${var.name}: ingress only from application security groups"
  vpc_id      = var.vpc_id
  tags        = var.tags
}

resource "aws_rds_cluster_parameter_group" "this" {
  name_prefix = "${var.name}-"
  family      = local.family
  description = "Enforce TLS for ${var.name}"

  parameter {
    name  = var.engine == "postgres" ? "rds.force_ssl" : "require_secure_transport"
    value = var.engine == "postgres" ? "1" : "ON"
  }

  lifecycle {
    create_before_destroy = true
  }

  tags = var.tags
}

resource "aws_rds_cluster" "this" {
  cluster_identifier = var.name
  engine             = local.engine
  engine_version     = var.engine_version
  engine_mode        = "provisioned"

  database_name                 = var.database_name
  master_username               = var.master_username
  manage_master_user_password   = true
  master_user_secret_kms_key_id = var.kms_key_arn
  port                          = local.port

  db_subnet_group_name            = var.db_subnet_group_name
  vpc_security_group_ids          = [aws_security_group.this.id]
  db_cluster_parameter_group_name = aws_rds_cluster_parameter_group.this.name
  storage_encrypted               = true
  kms_key_id                      = var.kms_key_arn

  backup_retention_period      = var.backup_retention_days
  preferred_backup_window      = "03:00-04:00"
  preferred_maintenance_window = "sun:04:30-sun:05:30"
  copy_tags_to_snapshot        = true
  deletion_protection          = var.deletion_protection
  skip_final_snapshot          = !var.deletion_protection
  final_snapshot_identifier    = var.deletion_protection ? "${var.name}-final" : null

  iam_database_authentication_enabled = true
  enabled_cloudwatch_logs_exports     = var.engine == "postgres" ? ["postgresql"] : ["error", "slowquery"]

  dynamic "serverlessv2_scaling_configuration" {
    for_each = local.serverless ? [1] : []

    content {
      min_capacity             = var.acu_min
      max_capacity             = var.acu_max
      seconds_until_auto_pause = var.acu_min == 0 ? 600 : null
    }
  }

  tags = merge(var.tags, { Backup = var.backup_tag })
}

resource "aws_rds_cluster_instance" "this" {
  count = var.instances

  identifier                   = "${var.name}-${count.index + 1}"
  cluster_identifier           = aws_rds_cluster.this.id
  engine                       = aws_rds_cluster.this.engine
  engine_version               = aws_rds_cluster.this.engine_version
  instance_class               = local.serverless ? "db.serverless" : var.instance_class
  db_subnet_group_name         = var.db_subnet_group_name
  publicly_accessible          = false
  auto_minor_version_upgrade   = true
  performance_insights_enabled = true
  promotion_tier               = count.index

  tags = var.tags
}
