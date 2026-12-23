# title: Microsoft Azure
# needs: az
# note: Uses your `az` login and a resource group of its own. Costs money until you delete it; when stopped, only for the disk and address.
# option: type=Standard_D2s_v5 | VM size; the Dsv5 and Esv5 series can run VMs
# option: location=westeurope | Region
# option: disk=60 | Disk in GB
set -eu
address() { az vm show -d -g "$1" -n vm --query publicIps -o tsv; }
case $1 in
create)
  id=boxvm-$BOXVM_NAME
  [ "$(az group exists -n "$id")" = false ] || { echo "resource group $id already exists" >&2; exit 1; }
  az group create -n "$id" -l "$OPT_location" --tags "boxvm=$BOXVM_NAME" -o none >&2
  trap 'az group delete -n "$id" --yes --no-wait >&2' EXIT
  az vm create -g "$id" -n vm --image Ubuntu2404 --size "$OPT_type" --os-disk-size-gb "$OPT_disk" \
    --admin-username azureuser --ssh-key-values "$BOXVM_PUBLIC_KEY" --custom-data "$BOXVM_USER_DATA" \
    --public-ip-sku Standard --nsg-rule SSH -o none >&2
  ip=$(address "$id")
  trap - EXIT
  echo "{\"id\": \"$id\", \"address\": \"$ip\", \"host_key\": true}" ;;
start) az vm start -g "$2" -n vm -o none >&2; echo "{\"address\": \"$(address "$2")\"}" ;;
stop) az vm deallocate -g "$2" -n vm -o none >&2 ;; # a VM that is only shut down still costs money
status) az vm show -d -g "$2" -n vm --query powerState -o tsv ;;
delete)
  # Never delete a group that is not ours.
  [ "$(az group show -n "$2" --query tags.boxvm -o tsv)" = "$BOXVM_NAME" ] || { echo "resource group $2 is not tagged as created by boxvm" >&2; exit 1; }
  az group delete -n "$2" --yes >&2 ;;
esac
