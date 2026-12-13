variable "backup" {
  description = "AWS Backup plan (backup-dr decision)."
  type = object({
    daily_retention_days   = number
    monthly_retention_days = number
    dr_region              = optional(string)
    vault_lock             = bool
  })
}
