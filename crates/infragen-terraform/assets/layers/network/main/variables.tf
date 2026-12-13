variable "cidr" {
  description = "VPC CIDR block (from environments[].cidr)."
  type        = string
}

variable "az_count" {
  description = "Availability zones (az-layout decision)."
  type        = number

  validation {
    condition     = contains([1, 2, 3], var.az_count)
    error_message = "az_count must be 1, 2 or 3."
  }
}

variable "nat_strategy" {
  description = "none, single or per-az (nat-egress decision)."
  type        = string
}

variable "gateway_endpoints" {
  description = "Gateway endpoints (vpc-endpoints decision)."
  type        = list(string)
}

variable "interface_endpoints" {
  description = "Interface endpoints (vpc-endpoints decision)."
  type        = list(string)
}

variable "flow_log_retention_days" {
  description = "Flow log retention."
  type        = number
}
