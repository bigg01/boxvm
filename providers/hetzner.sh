# title: Hetzner dedicated server
# needs: curl jq
# env: ROBOT_USER ROBOT_PASSWORD
# note: For a dedicated server you already have, with your SSH key on it. Hetzner Cloud servers cannot run VMs. Set ROBOT_USER and ROBOT_PASSWORD to your Robot web service login. boxvm does not order or cancel servers.
# option: server= | Server number from Robot (required)
set -eu
robot() { printf 'user = "%s:%s"\n' "$ROBOT_USER" "$ROBOT_PASSWORD" | curl -sS --fail-with-body -K - "https://robot-ws.your-server.de$1"; }
case $1 in
create)
  [ -n "$OPT_server" ] || { echo "option server is required" >&2; exit 1; }
  robot "/server/$OPT_server" | jq -c '{id: (.server.server_number | tostring), address: .server.server_ip, own_key: true}' ;;
status) robot "/server/$2" | jq -r .server.status ;;
delete) echo "boxvm forgets the server; it keeps running and you keep paying for it. Cancel it in Robot." >&2 ;;
*) echo "use Robot to turn a dedicated server on or off" >&2; exit 1 ;;
esac
