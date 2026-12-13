variable "name" {
  description = "DB identifier."
  type        = string
}

variable "engine" {
  description = "postgres or mysql."
  type        = string

  validation {
    condition     = contains(["postgres", "mysql"], var.engine)
    error_message = "engine must be postgres or mysql."
  }
}

variable "engine_version" {
  description = "Major (or major.minor) engine version."
  type        = string
}

variable "instance_class" {
  description = "Instance class, e.g. db.t4g.medium (no default: size prod consciously)."
  type        = string

  validation {
    condition     = startswith(var.instance_class, "db.")
    error_message = "instance_class must start with db."
  }
}

variable "multi_az" {
  description = "Synchronous standby in a second AZ (automatic failover, RPO 0)."
  type        = bool
}

variable "storage_gb" {
  description = "Initial allocated storage; autoscaling up to 4x."
  type        = number

  validation {
    condition     = var.storage_gb >= 20 && var.storage_gb <= 16384
    error_message = "storage_gb must be between 20 and 16384."
  }
}

variable "database_name" {
  description = "Initial database name."
  type        = string
  default     = "app"
}

variable "master_username" {
  description = "Master user name (the password is managed by Secrets Manager)."
  type        = string
  default     = "app_admin"
}

variable "vpc_id" {
  description = "VPC ID."
  type        = string
}

variable "db_subnet_group_name" {
  description = "Subnet group of the isolated database subnets."
  type        = string
}

variable "kms_key_arn" {
  description = "CMK for storage, secret and Performance Insights; null uses AWS managed keys."
  type        = string
  default     = null
}

variable "backup_retention_days" {
  description = "Automated backup (PITR) retention."
  type        = number

  validation {
    condition     = var.backup_retention_days >= 1 && var.backup_retention_days <= 35
    error_message = "backup_retention_days must be between 1 and 35."
  }
}

variable "deletion_protection" {
  description = "Protect against accidental deletion (and keep a final snapshot)."
  type        = bool
}

variable "backup_tag" {
  description = "Value of the Backup tag that AWS Backup selections match."
  type        = string
  default     = "true"
}

variable "tags" {
  description = "Extra tags."
  type        = map(string)
  default     = {}
}
