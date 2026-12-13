output "aurora_endpoints" {
  value = { for k, db in module.aurora : k => db.endpoint }
}
