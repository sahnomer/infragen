variable "platform" {
  description = "Compute platform (compute-platform decision)."
  type        = string

  validation {
    condition     = contains(["lambda", "ecs-fargate", "eks"], var.platform)
    error_message = "platform must be lambda, ecs-fargate or eks."
  }
}

variable "services" {
  description = "Workloads, sized by infragen from declared traffic."
  type = map(object({
    kind            = string
    cpu             = number
    memory_mb       = number
    port            = optional(number)
    min             = number
    max             = number
    public          = bool
    timeout_seconds = number
    consumes        = optional(string)
    publishes       = list(string)
    databases       = list(string)
    tables          = list(string)
    buckets         = list(string)
    cache           = bool
    schedule        = optional(string)
    route           = optional(string)
  }))

  validation {
    condition     = alltrue([for s in values(var.services) : contains(["container-service", "serverless-api", "worker", "batch"], s.kind)])
    error_message = "kind must be container-service, serverless-api, worker or batch."
  }

  validation {
    condition     = alltrue([for s in values(var.services) : s.min <= s.max])
    error_message = "min must not exceed max."
  }
}

variable "database_ports" {
  description = "Port per database."
  type        = map(number)
  default     = {}
}

variable "data_parameters" {
  description = "Parameters published by the data layer that this layer reads."
  type        = list(string)
  default     = []
}

variable "edge_parameters" {
  description = "Parameters published by the edge layer that this layer reads."
  type        = list(string)
  default     = []
}

variable "image_tag" {
  description = "Image tag deployed by Terraform (the application pipeline usually takes over)."
  type        = string
  default     = "bootstrap"
}

variable "log_retention_days" {
  description = "Application log retention."
  type        = number
}

variable "tracing" {
  description = "Enable distributed tracing (X-Ray)."
  type        = bool
  default     = false
}
