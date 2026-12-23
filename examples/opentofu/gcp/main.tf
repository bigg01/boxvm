# A VM on Google Compute Engine that is ready for `boxvm host add --prepared`.
# Costs money until you run `tofu destroy`.

terraform {
  required_version = ">= 1.8"
  required_providers {
    google = {
      source  = "hashicorp/google"
      version = "~> 8.12"
    }
  }
}

variable "project" {
  type = string
}

variable "ssh_public_key" {
  description = "Your public SSH key, such as the content of ~/.ssh/id_ed25519.pub"
  type        = string
}

variable "ssh_from" {
  description = "Network that may connect with SSH, such as 203.0.113.7/32"
  type        = string
}

variable "region" {
  type    = string
  default = "europe-west3"
}

variable "zone" {
  type    = string
  default = "europe-west3-a"
}

variable "machine_type" {
  description = "Must support nested virtualization, such as n2; e2 does not"
  type        = string
  default     = "n2-standard-2"
}

variable "disk_gb" {
  type    = number
  default = 60
}

provider "google" {
  project = var.project
  region  = var.region
  zone    = var.zone
}

# Its own network: the default one is open for SSH from everywhere.
resource "google_compute_network" "boxvm" {
  name                    = "boxvm"
  auto_create_subnetworks = false
}

resource "google_compute_subnetwork" "boxvm" {
  name          = "boxvm"
  network       = google_compute_network.boxvm.id
  ip_cidr_range = "10.90.0.0/24"
}

resource "google_compute_firewall" "ssh" {
  name          = "boxvm-ssh"
  network       = google_compute_network.boxvm.id
  source_ranges = [var.ssh_from]
  target_tags   = ["boxvm"]

  allow {
    protocol = "tcp"
    ports    = ["22"]
  }
}

# Stays the same when the VM is stopped and started.
resource "google_compute_address" "boxvm" {
  name = "boxvm"
}

# Without a service account, so it gets no access to your project.
resource "google_compute_instance" "boxvm" {
  name                      = "boxvm"
  machine_type              = var.machine_type
  tags                      = ["boxvm"]
  allow_stopping_for_update = true

  advanced_machine_features {
    enable_nested_virtualization = true # sandboxes are VMs in this VM
  }

  boot_disk {
    initialize_params {
      image = "ubuntu-os-cloud/ubuntu-2404-lts-amd64"
      size  = var.disk_gb
    }
  }

  network_interface {
    subnetwork = google_compute_subnetwork.boxvm.id
    access_config {
      nat_ip = google_compute_address.boxvm.address
    }
  }

  metadata = {
    enable-oslogin         = "FALSE"
    block-project-ssh-keys = "TRUE"
    user-data = templatefile("${path.module}/../cloud-init.yaml.tftpl", {
      ssh_key = trimspace(var.ssh_public_key)
      script  = file("${path.module}/../../../assets/prepare-host.sh")
    })
  }

  # A newer image must not replace the VM: that would delete all sandboxes.
  lifecycle {
    ignore_changes = [boot_disk[0].initialize_params[0].image]
  }
}

output "address" {
  value = google_compute_address.boxvm.address
}
