output "kms_key_arns" {
  value = try(module.kms[0].key_arns, {})
}

output "cloudtrail_bucket" {
  value = module.baseline.cloudtrail_bucket
}
