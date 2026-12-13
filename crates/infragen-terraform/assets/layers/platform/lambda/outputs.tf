output "function_names" {
  value = { for k, f in module.function : k => f.function_name }
}
