variable "name" {
  description = "Cluster name."
  type        = string
}

variable "container_insights" {
  description = "enhanced, enabled or disabled."
  type        = string
  default     = "enabled"

  validation {
    condition     = contains(["enhanced", "enabled", "disabled"], var.container_insights)
    error_message = "container_insights must be enhanced, enabled or disabled."
  }
}

variable "tags" {
  description = "Extra tags."
  type        = map(string)
  default     = {}
}
