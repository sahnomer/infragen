variable "alb" {
  description = "Application Load Balancer (edge decision)."
  type = object({
    name                = string
    internet_facing     = bool
    certificate_arn     = string
    deletion_protection = bool
    services = map(object({
      port              = number
      priority          = number
      path_patterns     = list(string)
      health_check_path = optional(string, "/healthz")
    }))
  })
}
