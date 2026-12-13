variable "name" {
  description = "Name prefix."
  type        = string
}

variable "environment" {
  description = "Environment name (budget cost filter)."
  type        = string
}

variable "error_rate_threshold_pct" {
  description = "5xx percentage that pages (14.4x the error budget)."
  type        = number

  validation {
    condition     = var.error_rate_threshold_pct > 0 && var.error_rate_threshold_pct <= 100
    error_message = "error_rate_threshold_pct must be in (0, 100]."
  }
}

variable "latency_p99_ms" {
  description = "p99 latency alarm threshold."
  type        = number
}

variable "alb_arn_suffix" {
  description = "ALB to alarm on (null when there is none)."
  type        = string
  default     = null
}

variable "target_group_arn_suffixes" {
  description = "Target groups to watch for unhealthy hosts."
  type        = map(string)
  default     = {}
}

variable "api_gateway" {
  description = "API Gateway to alarm on."
  type = object({
    http  = bool
    id    = string
    name  = string
    stage = string
  })
  default = null
}

variable "lambda_function_names" {
  description = "Functions to alarm on."
  type        = list(string)
  default     = []
}

variable "ecs_cluster_name" {
  description = "ECS cluster."
  type        = string
  default     = null
}

variable "ecs_service_names" {
  description = "ECS services to alarm on."
  type        = list(string)
  default     = []
}

variable "databases" {
  description = "Databases to alarm on."
  type = map(object({
    identifier = string
    cluster    = bool
    storage_gb = number
  }))
  default = {}
}

variable "queue_names" {
  description = "Work queues (backlog age)."
  type        = list(string)
  default     = []
}

variable "dlq_names" {
  description = "Dead-letter queues (any message alarms)."
  type        = list(string)
  default     = []
}

variable "manage_budget" {
  description = "Create the AWS Budgets budget."
  type        = bool
  default     = true
}

variable "monthly_budget_usd" {
  description = "Monthly budget for this environment."
  type        = number

  validation {
    condition     = var.monthly_budget_usd > 0
    error_message = "monthly_budget_usd must be positive."
  }
}

variable "alarm_emails" {
  description = "Email subscribers (confirm the subscription e-mail after apply)."
  type        = list(string)
  default     = []
}

variable "managed_prometheus" {
  description = "Create an Amazon Managed Service for Prometheus workspace."
  type        = bool
  default     = false
}

variable "kms_key_arn" {
  description = "CMK for SNS and Prometheus; null uses AWS managed keys."
  type        = string
  default     = null
}

variable "tags" {
  description = "Extra tags."
  type        = map(string)
  default     = {}
}
