variable "name" {
  description = "Cluster identifier."
  type        = string
}

variable "engine" {
  description = "postgres or mysql (mapped to aurora-postgresql / aurora-mysql)."
  type        = string

  validation {
    condition     = contains(["postgres", "mysql"], var.engine)
    error_message = "engine must be postgres or mysql."
  }
}

variable "engine_version" {
  description = "Aurora engine version."
  type        = string
}

variable "instance_class" {
  description = "Provisioned instance class; null means Serverless v2."
  type        = string
  default     = null
}

variable "instances" {
  description = "Instances in the cluster: 1 writer + readers (each reader in another AZ is a failover target)."
  type        = number

  validation {
    condition     = var.instances >= 1 && var.instances <= 15
    error_message = "instances must be between 1 and 15."
  }
}

variable "acu_min" {
  description = "Serverless v2 minimum ACUs (0 allows auto-pause)."
  type        = number
  default     = 0.5
}

variable "acu_max" {
  description = "Serverless v2 maximum ACUs."
  type        = number
  default     = 16

  validation {
    condition     = var.acu_max >= 1 && var.acu_max <= 256
    error_message = "acu_max must be between 1 and 256."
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
  description = "CMK; null uses the AWS managed key."
  type        = string
  default     = null
}

variable "backup_retention_days" {
  description = "Continuous backup (PITR) retention."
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
