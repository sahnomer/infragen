variable "name" {
  description = "Name prefix for the VPC and its resources."
  type        = string
}

variable "cidr" {
  description = "VPC CIDR block (/16 to /22)."
  type        = string

  validation {
    condition     = can(cidrhost(var.cidr, 0)) && tonumber(split("/", var.cidr)[1]) >= 16 && tonumber(split("/", var.cidr)[1]) <= 22
    error_message = "cidr must be a valid IPv4 CIDR between /16 and /22."
  }
}

variable "azs" {
  description = "Availability zones to spread subnets across."
  type        = list(string)

  validation {
    condition     = length(var.azs) >= 1 && length(var.azs) <= 3
    error_message = "Between one and three availability zones are supported."
  }
}

variable "nat_strategy" {
  description = "none, single (one shared NAT gateway) or per-az."
  type        = string

  validation {
    condition     = contains(["none", "single", "per-az"], var.nat_strategy)
    error_message = "nat_strategy must be none, single or per-az."
  }
}

variable "gateway_endpoints" {
  description = "Gateway VPC endpoints (free), e.g. s3, dynamodb."
  type        = list(string)
  default     = ["s3", "dynamodb"]
}

variable "interface_endpoints" {
  description = "Interface VPC endpoints, e.g. ecr.api, logs, sts."
  type        = list(string)
  default     = []
}

variable "flow_log_retention_days" {
  description = "Retention for VPC flow logs (rejected traffic)."
  type        = number
  default     = 30
}

variable "logs_kms_key_arn" {
  description = "Customer managed key for log groups; null uses the AWS managed key."
  type        = string
  default     = null
}

variable "tags" {
  description = "Extra tags (provider default_tags already carry the mandatory ones)."
  type        = map(string)
  default     = {}
}
