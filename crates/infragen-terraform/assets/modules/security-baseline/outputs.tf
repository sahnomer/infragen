output "cloudtrail_bucket" {
  value = try(aws_s3_bucket.trail[0].id, null)
}

output "guardduty_detector_id" {
  value = try(aws_guardduty_detector.this[0].id, null)
}
