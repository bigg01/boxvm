# title: Proxmox VE
# needs: curl jq
# env: PROXMOX_URL PROXMOX_TOKEN
# note: Set PROXMOX_URL=https://pve.example.com:8006 and PROXMOX_TOKEN='user@pam!name=secret', plus PROXMOX_CACERT=FILE for a private certificate. The node's CPU must allow nested virtualization.
# option: ip= | Address for the VM, such as 192.168.1.50/24 (required)
# option: gateway= | Its gateway, such as 192.168.1.1 (required)
# option: cores=4 | CPU cores
# option: memory=8192 | Memory in MiB
# option: disk=60 | Disk in GB
# option: node= | Default: the first node
# option: storage=local-lvm | Storage for the disk
# option: image_storage=local | Storage for the Ubuntu image; its content types must include "import"
# option: bridge=vmbr0 | Network bridge
set -eu
api() { # METHOD PATH [curl options]; the token goes through stdin, so that `ps` does not show it
  m=$1 p=$2; shift 2
  printf 'header = "Authorization: PVEAPIToken=%s"\n' "$PROXMOX_TOKEN" |
    curl -sS --fail-with-body -K - ${PROXMOX_CACERT:+--cacert "$PROXMOX_CACERT"} -X "$m" "${PROXMOX_URL%/}/api2/json$p" "$@" || { echo >&2; echo "Proxmox: $m $p failed" >&2; return 1; }
}
finish() { # wait for the task whose id is on stdin
  t=$(jq -r .data)
  while s=$(api GET "/nodes/$node/tasks/$t/status") && [ "$(echo "$s" | jq -r .data.status)" = running ]; do sleep 1; done
  [ "$(echo "$s" | jq -r .data.exitstatus)" = OK ] || { echo "Proxmox: $(echo "$s" | jq -r '.data.type + ": " + .data.exitstatus')" >&2; return 1; }
}
if [ "$1" != create ]; then
  node=${2%/*} vm=/nodes/${2%/*}/qemu/${2#*/}
fi
case $1 in
create)
  [ -n "$OPT_ip" ] && [ -n "$OPT_gateway" ] || { echo "options ip and gateway are required" >&2; exit 1; }
  node=${OPT_node:-$(api GET /nodes | jq -r '.data[0].node')}
  image=boxvm-ubuntu-24.04.qcow2
  if ! api GET "/nodes/$node/storage/$OPT_image_storage/content" | jq -e --arg f "/$image" 'any(.data[]; .volid | endswith($f))' >/dev/null; then
    echo "downloading the Ubuntu image to $OPT_image_storage" >&2
    r=$(api POST "/nodes/$node/storage/$OPT_image_storage/download-url" -d content=import -d filename=$image -d url=https://cloud-images.ubuntu.com/noble/current/noble-server-cloudimg-amd64.img)
    echo "$r" | finish
  fi
  id=$(api GET /cluster/nextid | jq -r .data)
  key=$(jq -rn --arg k "$BOXVM_PUBLIC_KEY" '$k | @uri') # the API wants it encoded twice
  r=$(api POST "/nodes/$node/qemu" -d "vmid=$id" -d "name=boxvm-$BOXVM_NAME" -d cpu=host -d "cores=$OPT_cores" -d "memory=$OPT_memory" -d ostype=l26 \
    -d scsihw=virtio-scsi-single --data-urlencode "scsi0=$OPT_storage:0,import-from=$OPT_image_storage:import/$image,discard=on" -d boot=order%3Dscsi0 \
    --data-urlencode "ide2=$OPT_storage:cloudinit" -d serial0=socket --data-urlencode "net0=virtio,bridge=$OPT_bridge" \
    -d ciuser=root --data-urlencode "sshkeys=$key" --data-urlencode "ipconfig0=ip=$OPT_ip,gw=$OPT_gateway" -d tags=boxvm)
  echo "$r" | finish
  trap 'api DELETE "/nodes/$node/qemu/$id" >&2' EXIT
  api PUT "/nodes/$node/qemu/$id/resize" -d disk=scsi0 -d "size=${OPT_disk}G" >/dev/null
  r=$(api POST "/nodes/$node/qemu/$id/status/start"); echo "$r" | finish
  trap - EXIT
  echo "{\"id\": \"$node/$id\", \"address\": \"${OPT_ip%/*}\"}" ;;
start) r=$(api POST "$vm/status/start"); echo "$r" | finish; echo '{}' ;;
stop) r=$(api POST "$vm/status/shutdown" -d forceStop=1 -d timeout=60); echo "$r" | finish ;;
status) api GET "$vm/status/current" | jq -r .data.status ;;
delete)
  # The number may have been given to another VM in the meantime.
  [ "$(api GET "$vm/config" | jq -r .data.name)" = "boxvm-$BOXVM_NAME" ] || { echo "VM $2 is not boxvm-$BOXVM_NAME" >&2; exit 1; }
  if [ "$(api GET "$vm/status/current" | jq -r .data.status)" = running ]; then r=$(api POST "$vm/status/stop"); echo "$r" | finish; fi
  r=$(api DELETE "$vm?purge=1"); echo "$r" | finish ;;
esac
