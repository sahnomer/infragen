variable "name" {
  description = "Alias prefix."
  type        = string
}

variable "purposes" {
  description = "One key per purpose."
  type        = list(string)

  validation {
    condition     = alltrue([for p in var.purposes : contains(["data", "logs", "backup"], p)])
    error_message = "Supported purposes: data, logs, backup."
  }
}

variable "deletion_window_in_days" {
  description = "Waiting period before a scheduled key deletion completes."
  type        = number
  default     = 30

  validation {
    condition     = var.deletion_window_in_days >= 7 && var.deletion_window_in_days <= 30
    error_message = "deletion_window_in_days must be between 7 and 30."
  }
}

variable "tags" {
  description = "Extra tags."
  type        = map(string)
  default     = {}
}
