variable "name" {
  description = "Load balancer name (max 32 characters)."
  type        = string

  validation {
    condition     = length(var.name) <= 32
    error_message = "ALB names are limited to 32 characters."
  }
}

variable "account_id" {
  description = "Account ID (used in the log bucket name)."
  type        = string
}

variable "internet_facing" {
  description = "Internet-facing (public subnets) or internal."
  type        = bool
}

variable "vpc_id" {
  description = "VPC ID."
  type        = string
}

variable "vpc_cidr" {
  description = "VPC CIDR (egress to targets)."
  type        = string
}

variable "subnet_ids" {
  description = "Public subnets for an internet-facing ALB, private subnets otherwise."
  type        = list(string)
}

variable "ingress_cidrs" {
  description = "Client CIDRs allowed to reach the listeners."
  type        = list(string)
  default     = ["0.0.0.0/0"]
}

variable "certificate_arn" {
  description = "ACM certificate for the HTTPS listener."
  type        = string

  validation {
    condition     = can(regex("^arn:aws[a-z-]*:acm:", var.certificate_arn))
    error_message = "certificate_arn must be an ACM certificate ARN."
  }
}

variable "services" {
  description = "Target group per service."
  type = map(object({
    port              = number
    priority          = number
    path_patterns     = list(string)
    health_check_path = optional(string, "/healthz")
  }))
}

variable "deletion_protection" {
  description = "Protect the ALB against deletion."
  type        = bool
  default     = true
}

variable "log_retention_days" {
  description = "Access log retention."
  type        = number
  default     = 90
}

variable "tags" {
  description = "Extra tags."
  type        = map(string)
  default     = {}
}
