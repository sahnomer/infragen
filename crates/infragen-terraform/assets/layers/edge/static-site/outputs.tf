output "static_site_domains" {
  value = { for k, s in module.static_site : k => s.distribution_domain_name }
}
