variable "name" {
  description = "Service name."
  type        = string
}

variable "cluster_name" {
  description = "ECS cluster name."
  type        = string
}

variable "cluster_arn" {
  description = "ECS cluster ARN."
  type        = string
}

variable "image" {
  description = "Container image (repository:tag)."
  type        = string
}

variable "cpu" {
  description = "Task CPU units."
  type        = number

  validation {
    condition     = contains([256, 512, 1024, 2048, 4096, 8192, 16384], var.cpu)
    error_message = "cpu must be a valid Fargate size (256 to 16384)."
  }
}

variable "memory" {
  description = "Task memory (MiB)."
  type        = number
}

variable "port" {
  description = "Container port for HTTP services; null for workers."
  type        = number
  default     = null
}

variable "run_as_service" {
  description = "Run continuously as an ECS service; false creates only the task definition (scheduled jobs)."
  type        = bool
  default     = true
}

variable "min_count" {
  description = "Minimum running tasks."
  type        = number
}

variable "max_count" {
  description = "Maximum running tasks."
  type        = number
}

variable "cpu_target" {
  description = "Target average CPU utilisation (percent)."
  type        = number
  default     = 60
}

variable "queue_name" {
  description = "Queue the worker consumes; switches scaling to queue depth."
  type        = string
  default     = null
}

variable "messages_per_task" {
  description = "Target visible messages per task for queue-depth scaling."
  type        = number
  default     = 20
}

variable "vpc_id" {
  description = "VPC ID."
  type        = string
}

variable "subnet_ids" {
  description = "Private subnets."
  type        = list(string)
}

variable "ingress_security_group_id" {
  description = "Load balancer security group allowed to reach the container port."
  type        = string
  default     = null
}

variable "target_group_arn" {
  description = "Target group to register with (created by the edge layer)."
  type        = string
  default     = null
}

variable "environment" {
  description = "Plain environment variables."
  type        = map(string)
  default     = {}
}

variable "secrets" {
  description = "Environment variables resolved from Secrets Manager (name => valueFrom)."
  type        = map(string)
  default     = {}
}

variable "secret_arns" {
  description = "Secrets the execution role may read."
  type        = list(string)
  default     = []
}

variable "kms_key_arns" {
  description = "CMKs protecting those secrets."
  type        = list(string)
  default     = []
}

variable "task_policy_statements" {
  description = "Least-privilege statements for the application role."
  type = list(object({
    sid       = string
    actions   = list(string)
    resources = list(string)
  }))
  default = []
}

variable "log_retention_days" {
  description = "Application log retention."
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
