# A VM on Proxmox VE for `boxvm host add`, which then installs what is missing.
#
# export PROXMOX_VE_ENDPOINT=https://pve.example.com:8006/
# export PROXMOX_VE_API_TOKEN='boxvm@pve!cli=00000000-0000-0000-0000-000000000000'

terraform {
  required_version = ">= 1.8"
  required_providers {
    proxmox = {
      source  = "bpg/proxmox"
      version = "~> 0.127"
    }
  }
}

variable "node" {
  description = "Name of the Proxmox node. Its CPU must allow nested virtualization"
  type        = string
}

variable "ssh_public_key" {
  description = "Your public SSH key, such as the content of ~/.ssh/id_ed25519.pub"
  type        = string
}

variable "address" {
  description = "Address of the VM, such as 192.168.1.50/24"
  type        = string
}

variable "gateway" {
  description = "Its gateway, such as 192.168.1.1"
  type        = string
}

variable "dns" {
  description = "DNS servers. Default: those of the node"
  type        = list(string)
  default     = null
}

variable "cores" {
  type    = number
  default = 4
}

variable "memory_mb" {
  type    = number
  default = 8192
}

variable "disk_gb" {
  type    = number
  default = 60
}

variable "storage" {
  description = "Storage for the disk"
  type        = string
  default     = "local-lvm"
}

variable "image_storage" {
  description = "Storage for the Ubuntu image; its content types must include Import"
  type        = string
  default     = "local"
}

variable "bridge" {
  type    = string
  default = "vmbr0"
}

provider "proxmox" {}

resource "proxmox_download_file" "ubuntu" {
  node_name    = var.node
  datastore_id = var.image_storage
  content_type = "import"
  file_name    = "boxvm-tofu-ubuntu-24.04.qcow2"
  url          = "https://cloud-images.ubuntu.com/noble/current/noble-server-cloudimg-amd64.img"
  overwrite    = false # keep it when a newer one appears
}

resource "proxmox_virtual_environment_vm" "boxvm" {
  name            = "boxvm"
  node_name       = var.node
  tags            = ["boxvm"]
  on_boot         = true
  stop_on_destroy = true # the image has no guest agent
  scsi_hardware   = "virtio-scsi-pci"
  boot_order      = ["scsi0"]

  cpu {
    type  = "host" # needed: sandboxes are VMs in this VM
    cores = var.cores
  }

  memory {
    dedicated = var.memory_mb
  }

  disk {
    interface    = "scsi0"
    datastore_id = var.storage
    import_from  = proxmox_download_file.ubuntu.id
    size         = var.disk_gb
    discard      = "on"
  }

  network_device {
    bridge = var.bridge
  }

  operating_system {
    type = "l26"
  }

  serial_device {}

  vga {
    type = "serial0"
  }

  initialization {
    datastore_id = var.storage

    dynamic "dns" {
      for_each = var.dns == null ? [] : [1]
      content {
        servers = var.dns
      }
    }

    ip_config {
      ipv4 {
        address = var.address
        gateway = var.gateway
      }
    }

    user_account {
      username = "root"
      keys     = [trimspace(var.ssh_public_key)]
    }
  }

  # A newer image must not replace the disk: that would delete all sandboxes.
  lifecycle {
    ignore_changes = [disk[0].import_from]
  }
}

output "address" {
  value = split("/", var.address)[0]
}
