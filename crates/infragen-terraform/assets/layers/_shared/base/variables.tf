variable "region" {
  description = "AWS region of this environment."
  type        = string

  validation {
    condition     = can(regex("^[a-z]{2}(-[a-z]+)+-[0-9]$", var.region))
    error_message = "region must look like eu-west-1."
  }
}

variable "environment" {
  description = "Environment name."
  type        = string

  validation {
    condition     = can(regex("^[a-z][a-z0-9-]{1,15}$", var.environment))
    error_message = "environment must be lowercase kebab-case, at most 16 characters."
  }
}

variable "account_id" {
  description = "AWS account this environment lives in (enforced by allowed_account_ids)."
  type        = string

  validation {
    condition     = can(regex("^[0-9]{12}$", var.account_id))
    error_message = "account_id must be 12 digits."
  }
}

variable "name_prefix" {
  description = "Resource name prefix from org.naming, e.g. acme-shop-prod."
  type        = string
}

variable "ssm_prefix" {
  description = "Root of the cross-layer SSM parameters, e.g. /acme/shop/prod."
  type        = string

  validation {
    condition     = startswith(var.ssm_prefix, "/") && !endswith(var.ssm_prefix, "/")
    error_message = "ssm_prefix must start with / and must not end with /."
  }
}

variable "default_tags" {
  description = "Tags applied to every resource through the provider (mandatory org tags included)."
  type        = map(string)

  validation {
    condition     = alltrue([for k in ["Project", "Environment", "ManagedBy"] : contains(keys(var.default_tags), k)])
    error_message = "default_tags must include Project, Environment and ManagedBy."
  }
}
