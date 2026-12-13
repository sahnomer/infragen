variable "name" {
  description = "Web ACL name."
  type        = string
}

variable "resource_arns" {
  description = "ALB or API Gateway stage ARNs to protect."
  type        = list(string)
}

variable "managed_rule_groups" {
  description = "AWS managed rule groups, in priority order."
  type        = list(string)
  default = [
    "AWSManagedRulesCommonRuleSet",
    "AWSManagedRulesKnownBadInputsRuleSet",
    "AWSManagedRulesSQLiRuleSet",
    "AWSManagedRulesAmazonIpReputationList",
  ]
}

variable "rate_limit_per_5_minutes" {
  description = "Requests per client IP per 5 minutes before blocking."
  type        = number
  default     = 2000

  validation {
    condition     = var.rate_limit_per_5_minutes >= 10
    error_message = "WAF rate limits start at 10 requests per 5 minutes."
  }
}

variable "log_retention_days" {
  description = "WAF log retention."
  type        = number
  default     = 90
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
