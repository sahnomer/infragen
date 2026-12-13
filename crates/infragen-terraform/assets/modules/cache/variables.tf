variable "name" {
  description = "Cache name."
  type        = string
}

variable "serverless" {
  description = "Use ElastiCache Serverless (pay per use) instead of fixed nodes."
  type        = bool
}

variable "node_type" {
  description = "Node type for the replication group."
  type        = string
  default     = "cache.t4g.small"
}

variable "replicas" {
  description = "Read replicas (failover targets) in addition to the primary."
  type        = number
  default     = 1
}

variable "multi_az" {
  description = "Automatic failover to a replica in another AZ."
  type        = bool
  default     = true
}

variable "vpc_id" {
  description = "VPC ID."
  type        = string
}

variable "subnet_ids" {
  description = "Isolated subnets for the cache."
  type        = list(string)
}

variable "kms_key_arn" {
  description = "CMK; null uses the AWS managed key."
  type        = string
  default     = null
}

variable "tags" {
  description = "Extra tags."
  type        = map(string)
  default     = {}
}
