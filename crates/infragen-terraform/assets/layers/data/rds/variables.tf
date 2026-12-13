variable "rds_databases" {
  description = "RDS instances (database decision: rds-single-az / rds-multi-az)."
  type = map(object({
    engine                = string
    engine_version        = string
    instance_class        = string
    multi_az              = bool
    storage_gb            = number
    backup_retention_days = number
    deletion_protection   = bool
    proxy                 = bool
  }))
}
