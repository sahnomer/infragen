variable "cmk_purposes" {
  description = "Create one customer managed key per purpose (empty = AWS managed keys)."
  type        = list(string)
  default     = []
}

variable "manage_account_controls" {
  description = "Whether this environment owns the account-wide controls (single-account: primary only)."
  type        = bool
}

variable "guardduty_enabled" {
  description = "Enable GuardDuty."
  type        = bool
}

variable "config_enabled" {
  description = "Enable AWS Config recording."
  type        = bool
}

variable "security_hub_enabled" {
  description = "Enable Security Hub."
  type        = bool
}

variable "security_hub_standards" {
  description = "Security Hub standards as <name>/v/<version>."
  type        = list(string)
  default     = []
}

variable "trail_retention_days" {
  description = "Audit log retention."
  type        = number
  default     = 365
}
