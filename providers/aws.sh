# title: Amazon EC2
# needs: aws
# note: Uses your `aws` login and default VPC. Costs money until you delete it; when stopped, only for the disk.
# option: type=m8i.large | Instance type; only Intel types such as m8i, m7i, c8i and r8i can run VMs
# option: region= | Default: the one from your aws configuration
# option: disk=60 | Disk in GB
# option: ssh_from= | Network that may connect, such as 203.0.113.7/32. Default: your current address
set -eu
aws() { command aws ${OPT_region:+--region "$OPT_region"} --output text "$@"; }
address() { aws ec2 describe-instances --instance-ids "$1" --query 'Reservations[0].Instances[0].PublicIpAddress'; }
case $1 in
create)
  from=${OPT_ssh_from:-$(curl -fsS https://checkip.amazonaws.com)/32}
  sg=$(aws ec2 create-security-group --group-name "boxvm-$BOXVM_NAME" --description "SSH for boxvm host $BOXVM_NAME" --query GroupId)
  id=
  trap '[ -z "$id" ] || { aws ec2 terminate-instances --instance-ids "$id"; aws ec2 wait instance-terminated --instance-ids "$id"; } >&2; aws ec2 delete-security-group --group-id "$sg" >&2' EXIT
  aws ec2 authorize-security-group-ingress --group-id "$sg" --protocol tcp --port 22 --cidr "$from" >&2
  id=$(aws ec2 run-instances --instance-type "$OPT_type" --cpu-options NestedVirtualization=enabled \
    --image-id resolve:ssm:/aws/service/canonical/ubuntu/server/24.04/stable/current/amd64/hvm/ebs-gp3/ami-id \
    --security-group-ids "$sg" --user-data "file://$BOXVM_USER_DATA" --metadata-options HttpTokens=required \
    --block-device-mappings "DeviceName=/dev/sda1,Ebs={VolumeSize=$OPT_disk,VolumeType=gp3,Encrypted=true}" \
    --tag-specifications "ResourceType=instance,Tags=[{Key=Name,Value=boxvm-$BOXVM_NAME},{Key=boxvm,Value=$BOXVM_NAME}]" \
    --query 'Instances[0].InstanceId')
  aws ec2 wait instance-running --instance-ids "$id" >&2
  ip=$(address "$id")
  [ "$ip" != None ] || { echo "the instance has no public address; does your default subnet assign one?" >&2; exit 1; }
  trap - EXIT
  echo "{\"id\": \"$id/$sg\", \"address\": \"$ip\", \"host_key\": true}" ;;
start)
  aws ec2 start-instances --instance-ids "${2%/*}" >&2
  aws ec2 wait instance-running --instance-ids "${2%/*}" >&2
  echo "{\"address\": \"$(address "${2%/*}")\"}" ;;
stop) aws ec2 stop-instances --instance-ids "${2%/*}" >&2 ;;
status) aws ec2 describe-instances --instance-ids "${2%/*}" --query 'Reservations[0].Instances[0].State.Name' ;;
delete)
  aws ec2 terminate-instances --instance-ids "${2%/*}" >&2
  aws ec2 wait instance-terminated --instance-ids "${2%/*}" >&2
  aws ec2 delete-security-group --group-id "${2#*/}" >&2 ;;
esac
