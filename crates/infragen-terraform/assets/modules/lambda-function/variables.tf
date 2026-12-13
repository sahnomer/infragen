variable "name" {
  description = "Short workload name."
  type        = string
}

variable "function_name" {
  description = "Full function name."
  type        = string
}

variable "runtime" {
  description = "Lambda runtime."
  type        = string
  default     = "python3.13"
}

variable "memory_mb" {
  description = "Memory (also scales CPU)."
  type        = number

  validation {
    condition     = var.memory_mb >= 128 && var.memory_mb <= 10240
    error_message = "memory_mb must be between 128 and 10240."
  }
}

variable "timeout_seconds" {
  description = "Function timeout."
  type        = number

  validation {
    condition     = var.timeout_seconds >= 1 && var.timeout_seconds <= 900
    error_message = "timeout_seconds must be between 1 and 900."
  }
}

variable "reserved_concurrency" {
  description = "Concurrency cap (protects the database); -1 for unreserved."
  type        = number
  default     = -1
}

variable "queue_arn" {
  description = "SQS queue to consume; null for HTTP functions."
  type        = string
  default     = null
}

variable "vpc_id" {
  description = "VPC ID."
  type        = string
}

variable "subnet_ids" {
  description = "Private subnets."
  type        = list(string)
}

variable "environment" {
  description = "Environment variables (no secrets: read them from Secrets Manager at runtime)."
  type        = map(string)
  default     = {}
}

variable "policy_statements" {
  description = "Least-privilege statements for the function role."
  type = list(object({
    sid       = string
    actions   = list(string)
    resources = list(string)
  }))
  default = []
}

variable "tracing" {
  description = "Active X-Ray tracing."
  type        = bool
  default     = false
}

variable "kms_key_arn" {
  description = "CMK for environment variables; null uses the AWS managed key."
  type        = string
  default     = null
}

variable "log_retention_days" {
  description = "Log retention."
  type        = number
  default     = 30
}

variable "logs_kms_key_arn" {
  description = "CMK for the log group; null uses the AWS managed key."
  type        = string
  default     = null
}

variable "tags" {
  description = "Extra tags."
  type        = map(string)
  default     = {}
}
