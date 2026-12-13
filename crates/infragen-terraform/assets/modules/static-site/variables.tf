variable "bucket_name" {
  description = "Bucket holding the site."
  type        = string
}

variable "price_class" {
  description = "CloudFront price class."
  type        = string
  default     = "PriceClass_100"
}

variable "tags" {
  description = "Extra tags."
  type        = map(string)
  default     = {}
}
