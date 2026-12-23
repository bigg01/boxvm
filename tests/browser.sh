#!/usr/bin/env bash
# Tests the image of the browser profile without network. Build it first: make image-browser
podman run --rm --network none --security-opt seccomp=unconfined "${BROWSER_IMAGE:-ghcr.io/bigg01/boxvm-browser:latest}" bash -c '
  bad=0; check() { if [[ "$3" == *"$2"* ]]; then echo "ok    browser: $1"; else echo "FAIL  browser: $1: expected $2, got: ${3:0:500}"; bad=1; fi; }
  greet() { (sleep 1) | boxvm-screen | head -c 11; }
  check "the screen answers" "RFB 003.008" "$(greet 2>&1)"; check "and again, on the same screen" "RFB 003.008 1" "$(greet 2>&1) $(pgrep -xc Xtigervnc)"
  check "no port is open" none "$(cat /proc/net/tcp /proc/net/tcp6 | awk "\$4 == \"0A\"" | grep . || echo none)"
  browse file:///etc/hostname & for _ in $(seq 40); do grep -qs hostname ~/.config/chromium/Default/History && break; sleep .5; done
  check "an address opens" hostname "$(grep -aos "file:///etc/hostname" ~/.config/chromium/Default/History* | head -1; tail -3 ~/.screen/chromium.log)"
  exit $bad'
