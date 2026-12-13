output "rds_endpoints" {
  value = { for k, db in module.rds : k => db.endpoint }
}
