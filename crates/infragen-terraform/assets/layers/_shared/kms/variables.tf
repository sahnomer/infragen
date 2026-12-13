variable "cmk_purposes" {
  description = "Purposes with a customer managed key (empty = AWS managed keys)."
  type        = list(string)
  default     = []
}
