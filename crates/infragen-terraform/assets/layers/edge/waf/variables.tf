variable "waf_rate_limit_per_5_minutes" {
  description = "Per-IP request limit (derived from peak RPS with headroom)."
  type        = number
}
