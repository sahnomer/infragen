variable "static_sites" {
  description = "Static sites served by CloudFront from private S3 buckets."
  type        = list(string)
}
