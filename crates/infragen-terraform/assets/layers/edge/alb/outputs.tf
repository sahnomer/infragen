output "alb_dns_name" {
  description = "Point your DNS record (alias) here."
  value       = module.alb.dns_name
}
