variable "name" {
  description = "Cluster name."
  type        = string
}

variable "kubernetes_version" {
  description = "Kubernetes minor version."
  type        = string
  default     = "1.34"

  validation {
    condition     = can(regex("^1\\.[0-9]+$", var.kubernetes_version))
    error_message = "kubernetes_version must look like 1.34."
  }
}

variable "vpc_id" {
  description = "VPC ID."
  type        = string
}

variable "subnet_ids" {
  description = "Private subnets for nodes and the control plane ENIs."
  type        = list(string)
}

variable "public_access_cidrs" {
  description = "CIDRs allowed to reach the public API endpoint; empty makes the endpoint private-only."
  type        = list(string)
  default     = []
}

variable "access_entries" {
  description = "Cluster access entries (IAM principal => policy associations), passed to the EKS module."
  type        = any
  default     = {}
}

variable "node_instance_types" {
  description = "Graviton instance types for the managed node group."
  type        = list(string)
}

variable "node_min" {
  description = "Minimum nodes."
  type        = number
}

variable "node_max" {
  description = "Maximum nodes."
  type        = number
}

variable "workloads" {
  description = "Pod Identity role per Kubernetes service account."
  type = map(object({
    namespace = string
    statements = list(object({
      sid       = string
      actions   = list(string)
      resources = list(string)
    }))
  }))
  default = {}
}

variable "kms_key_arn" {
  description = "CMK for secrets envelope encryption; null lets the module create one."
  type        = string
  default     = null
}

variable "log_retention_days" {
  description = "Control-plane log retention."
  type        = number
  default     = 90
}

variable "logs_kms_key_arn" {
  description = "CMK for the control-plane log group."
  type        = string
  default     = null
}

variable "tags" {
  description = "Extra tags."
  type        = map(string)
  default     = {}
}
