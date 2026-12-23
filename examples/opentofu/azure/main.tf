# A VM on Microsoft Azure that is ready for `boxvm host add --prepared`.
# Costs money until you run `tofu destroy`.

terraform {
  required_version = ">= 1.8"
  required_providers {
    azurerm = {
      source  = "hashicorp/azurerm"
      version = "~> 5.16"
    }
  }
}

variable "ssh_public_key" {
  description = "Your public SSH key, such as the content of ~/.ssh/id_ed25519.pub"
  type        = string
}

variable "ssh_from" {
  description = "Network that may connect with SSH, such as 203.0.113.7/32"
  type        = string
}

variable "location" {
  type    = string
  default = "westeurope"
}

variable "size" {
  description = "Must support nested virtualization, such as the Dsv5 and Dsv6 series"
  type        = string
  default     = "Standard_D2s_v5"
}

variable "disk_gb" {
  type    = number
  default = 60
}

# The subscription comes from ARM_SUBSCRIPTION_ID.
provider "azurerm" {
  features {}
}

resource "azurerm_resource_group" "boxvm" {
  name     = "boxvm"
  location = var.location
}

resource "azurerm_virtual_network" "boxvm" {
  name                = "boxvm"
  resource_group_name = azurerm_resource_group.boxvm.name
  location            = azurerm_resource_group.boxvm.location
  address_space       = ["10.90.0.0/16"]
}

resource "azurerm_subnet" "boxvm" {
  name                 = "boxvm"
  resource_group_name  = azurerm_resource_group.boxvm.name
  virtual_network_name = azurerm_virtual_network.boxvm.name
  address_prefixes     = ["10.90.0.0/24"]
}

resource "azurerm_public_ip" "boxvm" {
  name                = "boxvm"
  resource_group_name = azurerm_resource_group.boxvm.name
  location            = azurerm_resource_group.boxvm.location
  allocation_method   = "Static"
}

resource "azurerm_network_security_group" "boxvm" {
  name                = "boxvm"
  resource_group_name = azurerm_resource_group.boxvm.name
  location            = azurerm_resource_group.boxvm.location

  security_rule {
    name                       = "ssh"
    priority                   = 1000
    direction                  = "Inbound"
    access                     = "Allow"
    protocol                   = "Tcp"
    source_address_prefix      = var.ssh_from
    source_port_range          = "*"
    destination_address_prefix = "*"
    destination_port_range     = "22"
  }
}

resource "azurerm_network_interface" "boxvm" {
  name                = "boxvm"
  resource_group_name = azurerm_resource_group.boxvm.name
  location            = azurerm_resource_group.boxvm.location

  ip_configuration {
    name                          = "boxvm"
    subnet_id                     = azurerm_subnet.boxvm.id
    private_ip_address_allocation = "Dynamic"
    public_ip_address_id          = azurerm_public_ip.boxvm.id
  }
}

resource "azurerm_network_interface_security_group_association" "boxvm" {
  network_interface_id      = azurerm_network_interface.boxvm.id
  network_security_group_id = azurerm_network_security_group.boxvm.id
}

# Without an identity, so it gets no access to your subscription.
resource "azurerm_linux_virtual_machine" "boxvm" {
  name                  = "boxvm"
  resource_group_name   = azurerm_resource_group.boxvm.name
  location              = azurerm_resource_group.boxvm.location
  size                  = var.size
  admin_username        = "azureuser"
  network_interface_ids = [azurerm_network_interface.boxvm.id]

  # Never reachable without the firewall rule.
  depends_on = [azurerm_network_interface_security_group_association.boxvm]

  admin_ssh_key {
    username   = "azureuser"
    public_key = trimspace(var.ssh_public_key)
  }

  os_disk {
    caching              = "ReadWrite"
    storage_account_type = "Premium_LRS"
    disk_size_gb         = var.disk_gb
  }

  source_image_reference {
    publisher = "Canonical"
    offer     = "ubuntu-24_04-lts"
    sku       = "server"
    version   = "latest"
  }

  custom_data = base64encode(templatefile("${path.module}/../cloud-init.yaml.tftpl", {
    ssh_key = trimspace(var.ssh_public_key)
    script  = file("${path.module}/../../../assets/prepare-host.sh")
  }))

  # A newer script must not replace the VM: that would delete all sandboxes.
  lifecycle {
    ignore_changes = [custom_data]
  }
}

output "address" {
  value = azurerm_public_ip.boxvm.ip_address
}
