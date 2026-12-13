variable "slo" {
  description = "Alarm thresholds derived from the availability target."
  type = object({
    error_rate_threshold_pct = number
    latency_p99_ms           = number
  })
}

variable "edge_parameters" {
  description = "Edge-layer parameters to read."
  type        = list(string)
  default     = []
}

variable "public_services" {
  description = "Services behind the load balancer."
  type        = list(string)
  default     = []
}

variable "lambda_functions" {
  description = "Lambda workloads."
  type        = list(string)
  default     = []
}

variable "ecs_services" {
  description = "Long-running ECS services."
  type        = list(string)
  default     = []
}

variable "databases" {
  description = "Relational databases."
  type = map(object({
    cluster    = bool
    storage_gb = number
  }))
  default = {}
}

variable "queues" {
  description = "Work queues."
  type        = list(string)
  default     = []
}

variable "monthly_budget_usd" {
  description = "Monthly budget (AWS Budgets alerts at 80% actual / 100% forecast)."
  type        = number
}

variable "alarm_emails" {
  description = "On-call e-mail addresses."
  type        = list(string)
  default     = []
}

variable "managed_prometheus" {
  description = "Create an AMP workspace (observability decision)."
  type        = bool
  default     = false
}
