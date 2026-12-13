variable "prefix" {
  description = "Parameter path prefix, e.g. /acme/shop/prod/network."
  type        = string

  validation {
    condition     = startswith(var.prefix, "/") && !endswith(var.prefix, "/")
    error_message = "prefix must start with / and must not end with /."
  }
}

variable "values" {
  description = "Non-secret values to publish. Lists must be joined with commas first."
  type        = map(string)
}

variable "tags" {
  description = "Extra tags."
  type        = map(string)
  default     = {}
}
