variable "api" {
  description = "API Gateway (edge decision)."
  type = object({
    name                   = string
    protocol               = string
    lambda_function_name   = string
    throttling_rate_limit  = number
    throttling_burst_limit = number
    tracing                = bool
  })
}
