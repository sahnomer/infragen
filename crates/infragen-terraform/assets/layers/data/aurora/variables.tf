variable "aurora_clusters" {
  description = "Aurora clusters (database decision: aurora-*). instance_class null = Serverless v2."
  type = map(object({
    engine                = string
    engine_version        = string
    instance_class        = optional(string)
    instances             = number
    acu_min               = optional(number, 0.5)
    acu_max               = optional(number, 16)
    backup_retention_days = number
    deletion_protection   = bool
    proxy                 = bool
  }))
}
