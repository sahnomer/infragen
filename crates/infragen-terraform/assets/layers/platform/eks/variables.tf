variable "eks" {
  description = "EKS cluster (compute-platform decision)."
  type = object({
    kubernetes_version  = string
    namespace           = string
    node_instance_types = list(string)
    node_min            = number
    node_max            = number
    public_access_cidrs = list(string)
    access_entries      = optional(any, {})
  })
}
