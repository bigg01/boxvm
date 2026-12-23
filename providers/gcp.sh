# title: Google Compute Engine
# needs: gcloud
# note: Uses your `gcloud` login and default network. Costs money until you delete it; when stopped, only for the disk.
# option: type=n2-standard-2 | Machine type; Intel types such as n2 and n4 can run VMs, e2 cannot
# option: zone=europe-west3-a | Zone
# option: project= | Default: the one from your gcloud configuration
# option: disk=60 | Disk in GB
set -eu
gce() { gcloud compute instances "$@" --zone "$OPT_zone" ${OPT_project:+--project "$OPT_project"} --quiet; }
address() { gce describe "$1" --format 'value(networkInterfaces[0].accessConfigs[0].natIP)'; }
case $1 in
create)
  id=boxvm-$BOXVM_NAME
  # The machine gets no access to your project.
  gce create "$id" --machine-type "$OPT_type" --enable-nested-virtualization \
    --image-family ubuntu-2404-lts-amd64 --image-project ubuntu-os-cloud --boot-disk-size "${OPT_disk}GB" \
    --metadata-from-file "user-data=$BOXVM_USER_DATA" --labels "boxvm=$BOXVM_NAME" --no-service-account --no-scopes >&2
  echo "{\"id\": \"$id\", \"address\": \"$(address "$id")\", \"host_key\": true}" ;;
start) gce start "$2" >&2; echo "{\"address\": \"$(address "$2")\"}" ;;
stop) gce stop "$2" >&2 ;;
status) gce describe "$2" --format 'value(status)' ;;
delete) gce delete "$2" >&2 ;;
esac
