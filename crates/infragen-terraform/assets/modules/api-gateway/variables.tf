variable "name" {
  description = "API name."
  type        = string
}

variable "protocol" {
  description = "HTTP (HTTP API) or REST (REST API, supports WAF)."
  type        = string

  validation {
    condition     = contains(["HTTP", "REST"], var.protocol)
    error_message = "protocol must be HTTP or REST."
  }
}

variable "lambda_function_name" {
  description = "Function the REST API proxies to (created by the platform layer)."
  type        = string
}

variable "stage_name" {
  description = "REST API stage name."
  type        = string
  default     = "live"
}

variable "throttling_rate_limit" {
  description = "Steady-state requests per second across the API."
  type        = number
}

variable "throttling_burst_limit" {
  description = "Burst bucket size."
  type        = number
}

variable "tracing" {
  description = "Enable X-Ray tracing on the REST stage."
  type        = bool
  default     = false
}

variable "log_retention_days" {
  description = "Access log retention."
  type        = number
  default     = 30
}

variable "logs_kms_key_arn" {
  description = "CMK for the access log group; null uses the AWS managed key."
  type        = string
  default     = null
}

variable "tags" {
  description = "Extra tags."
  type        = map(string)
  default     = {}
}
