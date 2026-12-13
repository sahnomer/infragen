module "static_site" {
  for_each = toset(var.static_sites)
  source   = "../../../modules/static-site"

  bucket_name = "${var.name_prefix}-${each.key}-${var.account_id}"
}
