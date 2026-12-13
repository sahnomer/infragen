variable "name" {
  description = "Vault and plan name."
  type        = string
}

variable "daily_retention_days" {
  description = "Retention of daily recovery points."
  type        = number

  validation {
    condition     = var.daily_retention_days >= 1
    error_message = "daily_retention_days must be at least 1."
  }
}

variable "monthly_retention_days" {
  description = "Retention of monthly recovery points; 0 disables the monthly rule."
  type        = number
  default     = 0
}

variable "dr_region" {
  description = "Region of the copy vault; null disables cross-region copies."
  type        = string
  default     = null
}

variable "vault_lock" {
  description = "Vault Lock: recovery points cannot be deleted before min retention."
  type        = bool
  default     = false
}

variable "kms_key_arn" {
  description = "CMK for the vault; null uses the AWS managed key."
  type        = string
  default     = null
}

variable "tags" {
  description = "Extra tags."
  type        = map(string)
  default     = {}
}
