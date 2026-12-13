variable "dynamodb_tables" {
  description = "DynamoDB tables (on-demand, PITR, encrypted)."
  type        = list(string)
}

variable "deletion_protection" {
  description = "Protect tables against deletion."
  type        = bool
}
