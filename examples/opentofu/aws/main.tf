# A VM on Amazon EC2 that is ready for `boxvm host add --prepared`.
# Costs money until you run `tofu destroy`.

terraform {
  required_version = ">= 1.8"
  required_providers {
    aws = {
      source  = "hashicorp/aws"
      version = "~> 6.75"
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

variable "region" {
  type    = string
  default = "eu-central-1"
}

variable "instance_type" {
  description = "Must support nested virtualization, such as m8i, m7i, c8i or r8i"
  type        = string
  default     = "m8i.large"
}

variable "disk_gb" {
  type    = number
  default = 60
}

provider "aws" {
  region = var.region
}

data "aws_ssm_parameter" "ubuntu" {
  name = "/aws/service/canonical/ubuntu/server/24.04/stable/current/amd64/hvm/ebs-gp3/ami-id"
}

# In the default network of your account.
resource "aws_security_group" "boxvm" {
  name_prefix = "boxvm-"
  description = "SSH for boxvm"

  ingress {
    description = "SSH"
    protocol    = "tcp"
    from_port   = 22
    to_port     = 22
    cidr_blocks = [var.ssh_from]
  }

  egress {
    protocol    = "-1"
    from_port   = 0
    to_port     = 0
    cidr_blocks = ["0.0.0.0/0"]
  }
}

resource "aws_instance" "boxvm" {
  ami                    = data.aws_ssm_parameter.ubuntu.insecure_value
  instance_type          = var.instance_type
  vpc_security_group_ids = [aws_security_group.boxvm.id]
  tags                   = { Name = "boxvm" }

  cpu_options {
    nested_virtualization = "enabled" # sandboxes are VMs in this VM
  }

  metadata_options {
    http_tokens = "required"
  }

  root_block_device {
    volume_type = "gp3"
    volume_size = var.disk_gb
    encrypted   = true
  }

  user_data = templatefile("${path.module}/../cloud-init.yaml.tftpl", {
    ssh_key = trimspace(var.ssh_public_key)
    script  = file("${path.module}/../../../assets/prepare-host.sh")
  })

  # A newer image or script must not replace the VM: that would delete all sandboxes.
  lifecycle {
    ignore_changes = [ami, user_data]
  }
}

# Stays the same when the VM is stopped and started.
resource "aws_eip" "boxvm" {
  instance = aws_instance.boxvm.id
}

output "address" {
  value = aws_eip.boxvm.public_ip
}
