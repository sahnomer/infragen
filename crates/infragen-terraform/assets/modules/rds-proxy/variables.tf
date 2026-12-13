variable "name" {
  description = "Proxy name."
  type        = string
}

variable "engine" {
  description = "postgres or mysql."
  type        = string
}

variable "db_identifier" {
  description = "DB instance or cluster identifier."
  type        = string
}

variable "cluster" {
  description = "Whether db_identifier is an Aurora cluster."
  type        = bool
}

variable "port" {
  description = "Database port."
  type        = number
}

variable "secret_arn" {
  description = "Secrets Manager secret with the database credentials."
  type        = string
}

variable "kms_key_arn" {
  description = "CMK protecting the secret, if any."
  type        = string
  default     = null
}

variable "vpc_id" {
  description = "VPC ID."
  type        = string
}

variable "subnet_ids" {
  description = "Private subnets."
  type        = list(string)
}

variable "db_security_group_id" {
  description = "Database security group (ingress from the proxy is added to it)."
  type        = string
}

variable "tags" {
  description = "Extra tags."
  type        = map(string)
  default     = {}
}
