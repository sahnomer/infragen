variable "buckets" {
  description = "Application S3 buckets (private, versioned, encrypted, TLS-only)."
  type        = list(string)
}
