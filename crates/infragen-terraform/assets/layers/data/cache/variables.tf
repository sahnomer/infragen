variable "cache" {
  description = "Cache (cache decision)."
  type = object({
    serverless = bool
    node_type  = string
    replicas   = number
    multi_az   = bool
  })
}
