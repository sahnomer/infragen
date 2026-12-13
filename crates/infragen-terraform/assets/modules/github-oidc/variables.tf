variable "repository" {
  description = "GitHub repository (owner/name) allowed to assume the roles."
  type        = string

  validation {
    condition     = can(regex("^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$", var.repository))
    error_message = "repository must be owner/name."
  }
}

variable "environments" {
  description = "Environments deployed from this account (one plan and one apply role each)."
  type        = list(string)
}

variable "project" {
  description = "Project slug, part of the CI role names (github-<project>-<env>-plan|apply)."
  type        = string
}

variable "role_name_prefixes" {
  description = "Name prefixes of the IAM roles the apply role may manage (one per environment)."
  type        = list(string)
}

variable "state_bucket_arn" {
  description = "Terraform state bucket."
  type        = string
}

variable "create_provider" {
  description = "Create the GitHub OIDC provider (one per account)."
  type        = bool
  default     = true
}

variable "tags" {
  description = "Extra tags."
  type        = map(string)
  default     = {}
}
