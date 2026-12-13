variable "name" {
  description = "Name prefix."
  type        = string
}

variable "manage_account_controls" {
  description = "Whether this environment owns the account-wide singletons (trail, detectors, recorder)."
  type        = bool
}

variable "guardduty_enabled" {
  description = "Enable GuardDuty threat detection."
  type        = bool
  default     = true
}

variable "config_enabled" {
  description = "Record resource configuration with AWS Config (needed for compliance evidence)."
  type        = bool
  default     = false
}

variable "security_hub_enabled" {
  description = "Enable Security Hub."
  type        = bool
  default     = false
}

variable "security_hub_standard_arns" {
  description = "Security Hub standards to subscribe to."
  type        = list(string)
  default     = []
}

variable "trail_retention_days" {
  description = "Days to keep CloudTrail and Config history."
  type        = number
  default     = 365

  validation {
    condition     = var.trail_retention_days >= 90
    error_message = "Keep at least 90 days of audit history."
  }
}

variable "logs_kms_key_arn" {
  description = "CMK for the trail; null uses SSE-S3."
  type        = string
  default     = null
}

variable "tags" {
  description = "Extra tags."
  type        = map(string)
  default     = {}
}
