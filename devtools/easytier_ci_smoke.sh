#!/usr/bin/env bash
set -Eeuo pipefail
repo=$(pwd -P)
scratch="${RUNNER_TEMP:?run this on the disposable Linux CI runner}/uuyc-easytier-smoke"
pkg="$scratch/probe"
if [[ "${1:-}" == build ]]; then
  mkdir -p "$pkg/src/fixture"
  cp devtools/easytier_ci_peer.rs "$pkg/src/main.rs"
  cp examples/fixture/local_p2p_16x16.vp8 "$pkg/src/fixture/"
  cp Cargo.lock "$pkg/Cargo.lock"
  cat >"$pkg/Cargo.toml" <<EOF
[package]
name = "uuyc-container-probe"
version = "0.1.0"
edition = "2024"
[dependencies]
anyhow = "1.0"
bytes = "1.11.1"
tokio = { version = "1.49", features = ["rt", "macros", "time", "sync"] }
webrtc = { path = "$repo/vendor/webrtc" }
[patch.crates-io]
dtls = { path = "$repo/vendor/dtls" }
interceptor = { path = "$repo/vendor/interceptor" }
rtcp = { path = "$repo/vendor/rtcp" }
turn = { path = "$repo/vendor/turn" }
webrtc-ice = { path = "$repo/vendor/webrtc-ice" }
webrtc-sctp = { path = "$repo/vendor/webrtc-sctp" }
webrtc-srtp = { path = "$repo/vendor/webrtc-srtp" }
webrtc-util = { path = "$repo/vendor/webrtc-util" }
[profile.dev]
debug = 0
incremental = false
EOF
  rustup toolchain install 1.100.1 --profile minimal --no-self-update
  cargo +1.100.1 build --manifest-path "$pkg/Cargo.toml"
  exit
fi
[[ "${1:-}" == exercise ]]
binaries="$scratch/image"
handoff="$scratch/handoff"
mkdir -p "$binaries" "$handoff"
asset=easytier-linux-x86_64-v2.6.4.zip
curl --retry 3 --max-time 90 --fail --silent --show-error --location \
  --output "$scratch/$asset" "https://github.com/EasyTier/EasyTier/releases/download/v2.6.4/$asset"
printf '%s  %s\n' 61b659eaedba658fa66fe47d17e1426cdd77e5d02fa15fed447bb4357c09dfd6 "$scratch/$asset" | sha256sum --check
unzip -q "$scratch/$asset" -d "$scratch/upstream"
for name in easytier-core easytier-cli; do
  src=$(find "$scratch/upstream" -type f -name "$name")
  install -m 0755 "$src" "$binaries/$name"
done
install -m 0755 "$pkg/target/debug/uuyc-container-probe" "$binaries/probe"
install -m 0644 devtools/overlay_pairing_probe.py "$binaries/overlay_pairing_probe.py"
cat >"$binaries/Dockerfile" <<'EOF'
FROM ubuntu:24.04
RUN apt-get update && apt-get install -y --no-install-recommends iproute2 python3 && rm -rf /var/lib/apt/lists/*
COPY easytier-core easytier-cli /usr/bin/
COPY probe /usr/local/bin/uuyc-container-probe
COPY overlay_pairing_probe.py /opt/overlay_pairing_probe.py
EOF
docker build -q -t uuyc-easytier-ci:smoke "$binaries"
if [[ ! -c /dev/net/tun ]]; then
  sudo modprobe tun || true
  [[ -c /dev/net/tun ]] || sudo mknod -m 0666 /dev/net/tun c 10 200
fi
a=uuyc-easytier-a
b=uuyc-easytier-b
c=uuyc-easytier-c
net=uuyc-easytier-private
cleanup() {
  docker rm -f "$a" "$b" "$c" >/dev/null 2>&1 || true
  docker network rm "$net" >/dev/null 2>&1 || true
}
trap cleanup EXIT
docker network create --internal --subnet 172.28.96.0/24 "$net"
[[ $(docker network inspect -f '{{.Internal}}' "$net") == true ]]
secret=$(openssl rand -hex 24)
echo "::add-mask::$secret"
boot() {
  local node=$1 ip=$2 vpn=$3; shift 3
  docker run -d --name "$node" --hostname "$node" --network "$net" --ip "$ip" \
    --cap-drop=ALL --cap-add=NET_ADMIN --device=/dev/net/tun \
    --security-opt=no-new-privileges --mount "type=bind,src=$handoff,dst=/handoff" \
    uuyc-easytier-ci:smoke easytier-core -i "$vpn/24" \
    --network-name uuyc-ci --network-secret "$secret" --rpc-portal 127.0.0.1:15888 \
    -l tcp://0.0.0.0:11010 "$@"
}
boot "$a" 172.28.96.10 10.252.66.10
boot "$b" 172.28.96.11 10.252.66.11 -p tcp://172.28.96.10:11010
[[ $(docker exec "$a" readlink /proc/self/ns/net) != "$(docker exec "$b" readlink /proc/self/ns/net)" ]]
echo "PASS independent container network namespaces on a private Docker network"
preflight_good=false
for _ in $(seq 1 35); do
  if docker exec "$a" ip -j route get 10.252.66.11 from 10.252.66.10 >"$scratch/a-route.json" 2>/dev/null &&
     docker exec "$b" ip -j route get 10.252.66.10 from 10.252.66.11 >"$scratch/b-route.json" 2>/dev/null &&
     docker exec "$a" easytier-cli --rpc-portal 127.0.0.1:15888 --output json peer list >"$scratch/a-peers.json" 2>/dev/null &&
     docker exec "$b" easytier-cli --rpc-portal 127.0.0.1:15888 --output json peer list >"$scratch/b-peers.json" 2>/dev/null &&
     python3 - "$scratch" "$handoff" <<'PY'
import json, pathlib, sys
scratch, handoff = map(pathlib.Path, sys.argv[1:])
for side, local, remote in [('a', '10.252.66.10', '10.252.66.11'), ('b', '10.252.66.11', '10.252.66.10')]:
    rows = json.loads((scratch / f'{side}-peers.json').read_text())
    if rows and all('result' in row for row in rows):
        rows = [item for row in rows for item in row['result']]
    me, = [row for row in rows if row.get('ipv4') == local and row.get('cost') == 'Local']
    peer, = [row for row in rows if row.get('ipv4') == remote and row.get('cost') == 'p2p']
    route, = json.loads((scratch / f'{side}-route.json').read_text())
    assert route['dev'] not in ('lo', 'eth0') and route['dst'] == remote, route
    assert route.get('from', route.get('prefsrc')) == local
    (handoff / f'{side}.json').write_text(json.dumps(dict(device_id='ci-peer', provider='easytier',
        local_id=str(me['id']), remote_id=str(peer['id']), local_ip=local, remote_ip=remote)))
PY
  then
    preflight_good=true
    break
  fi
  sleep 1
done
if [[ "$preflight_good" != true ]]; then
  docker ps -a --filter "name=uuyc-easytier"
  for node in "$a" "$b"; do
    docker logs --tail 20 "$node" || true
    docker exec "$node" ip -brief address || true
  done
  for report in "$scratch"/{a,b}-{route,peers}.json; do
    echo "test-only snapshot: $(basename "$report")"
    if [[ -f "$report" ]]; then head -c 8192 "$report"; fi
    echo
  done
  exit 1
fi
echo "PASS kernel selects each peer's EasyTier interface and EasyTier reports p2p in both directions"
status=0
for side in a b; do
  node="uuyc-easytier-$side"
  discovery=$(docker exec "$node" python3 /opt/overlay_pairing_probe.py --discover)
  if ! grep -q '^easytier:' <<<"$discovery"; then status=1; fi
  printf '%s\n' "$discovery"
  docker exec "$node" python3 /opt/overlay_pairing_probe.py --pairing "/handoff/$side.json" \
    --selected-device-id=ci-peer || status=1
done
uid_gid="$(id -u):$(id -g)"
# A non-root process shares the runner's UID/GID on the temporary handoff mount.
# EasyTier retains NET_ADMIN only inside its own namespace; the media probe does not need it.
for round in 1 2 3; do
  mkdir "$handoff/$round"
  timeout 25 docker exec --user "$uid_gid" "$a" /usr/local/bin/uuyc-container-probe host "/handoff/$round" \
    10.252.66.10 10.252.66.11 >"$scratch/host.log" 2>&1 & host=$!
  timeout 25 docker exec --user "$uid_gid" "$b" /usr/local/bin/uuyc-container-probe viewer "/handoff/$round" \
    10.252.66.11 10.252.66.10 >"$scratch/viewer.log" 2>&1 & viewer=$!
  round_status=0
  wait "$host" || round_status=1
  wait "$viewer" || round_status=1
  cat "$scratch/host.log" "$scratch/viewer.log"
  [[ "$round_status" == 0 ]]
  echo "PASS overlay VP8 round $round"
done
mkdir "$handoff/mismatch"
sed -E '/^a=candidate:/s/10\.252\.66\.10/172.28.96.10/g' "$handoff/1/offer" >"$handoff/mismatch/offer"
reject=0
timeout 25 docker exec --user "$uid_gid" "$b" /usr/local/bin/uuyc-container-probe viewer /handoff/mismatch \
  10.252.66.11 10.252.66.10 >"$scratch/reject.log" 2>&1 || reject=$?
[[ "$reject" == 1 && ! -e "$handoff/mismatch/answer" ]]
grep -q 'unexpected candidate outside the approved overlay IP' "$scratch/reject.log"
echo "PASS rejected non-overlay candidate without answering (no underlay fallback)"
[[ "$status" == 0 ]]

# Incorrect saved identity and wrong selected device must be rejected against live provider status.
python3 - "$handoff" <<'PY'
import json, pathlib, sys
home = pathlib.Path(sys.argv[1])
bad = json.loads((home / 'a.json').read_text())
bad['remote_id'] = 'wrong-test-identity'
(home / 'wrong-id.json').write_text(json.dumps(bad))
PY
if docker exec "$a" python3 /opt/overlay_pairing_probe.py --pairing /handoff/wrong-id.json \
  --selected-device-id=ci-peer >"$scratch/wrong-id.log" 2>&1; then
  echo "expected wrong overlay identity to fail"; exit 1
fi
grep -q 'EasyTier peer identity/address changed' "$scratch/wrong-id.log"
if docker exec "$a" python3 /opt/overlay_pairing_probe.py --pairing /handoff/a.json \
  --selected-device-id=other-ci-device >"$scratch/wrong-device.log" 2>&1; then
  echo "expected wrong device selection to fail"; exit 1
fi
grep -q 'pairing belongs to a different UU device' "$scratch/wrong-device.log"
echo "PASS stale overlay identity and mismatched UU device rejected using live EasyTier status"

boot "$c" 172.28.96.12 10.252.66.12 -p tcp://172.28.96.10:11010 tcp://172.28.96.11:11010
[[ $(for node in "$a" "$b" "$c"; do docker exec "$node" readlink /proc/self/ns/net; done | sort -u | wc -l) == 3 ]]
live_p2p() {
  docker exec "$1" easytier-cli --rpc-portal 127.0.0.1:15888 --output json peer list | \
  python3 -c 'import sys, json
rows = json.load(sys.stdin)
if rows and all("result" in r for r in rows):
    rows = [r for v in rows for r in v["result"]]
want = set(sys.argv[1:])
online = {r.get("ipv4") for r in rows if r.get("cost") == "p2p"}
sys.exit(0 if want <= online else 1)' "${@:2}"
}
ready3=false
for _ in $(seq 1 25); do
  if live_p2p "$a" 10.252.66.11 10.252.66.12 &&
     live_p2p "$b" 10.252.66.10 10.252.66.12 &&
     live_p2p "$c" 10.252.66.10 10.252.66.11; then ready3=true; break; fi
  sleep 1
done
[[ "$ready3" == true ]]
echo "PASS three independent EasyTier containers with P2P across all three edges"

start_edge() {
  local name=$1 host=$2 viewer=$3 local_ip=$4 remote_ip=$5
  timeout 25 docker exec --user "$uid_gid" "$host" /usr/local/bin/uuyc-container-probe host "/handoff/$name" \
    "$local_ip" "$remote_ip" >"$scratch/$name-host.log" 2>&1 &
  tx=$!
  timeout 25 docker exec --user "$uid_gid" "$viewer" /usr/local/bin/uuyc-container-probe viewer "/handoff/$name" \
    "$remote_ip" "$local_ip" >"$scratch/$name-viewer.log" 2>&1 &
  rx=$!
}
finish_edge() {
  local name=$1 host=$2 viewer=$3 host_ret=0 viewer_ret=0
  wait "$host" || host_ret=$?
  wait "$viewer" || viewer_ret=$?
  cat "$scratch/$name-host.log" "$scratch/$name-viewer.log"
  [[ "$host_ret" == 0 && "$viewer_ret" == 0 && -f "$handoff/$name/received" ]]
}
for edge in ab ac bc; do mkdir "$handoff/$edge"; touch "$handoff/$edge/hold"; done
start_edge ab "$a" "$b" 10.252.66.10 10.252.66.11; abtx=$tx; abrx=$rx
start_edge ac "$a" "$c" 10.252.66.10 10.252.66.12; actx=$tx; acrx=$rx
start_edge bc "$b" "$c" 10.252.66.11 10.252.66.12; bctx=$tx; bcrx=$rx
group_ready=false
for _ in $(seq 1 80); do
  if [[ -f "$handoff/ab/verified" && -f "$handoff/ac/verified" && -f "$handoff/bc/verified" ]]; then
    group_ready=true
    break
  fi
  sleep 0.1
done
for edge in ab ac bc; do printf release >"$handoff/$edge/release.tmp"; mv "$handoff/$edge/"{release.tmp,release}; done
edge_errors=0
finish_edge ab "$abtx" "$abrx" || edge_errors=1
finish_edge ac "$actx" "$acrx" || edge_errors=1
finish_edge bc "$bctx" "$bcrx" || edge_errors=1
[[ "$group_ready" == true && "$edge_errors" == 0 ]]
echo "PASS three overlapping verified VP8 sessions (AB, AC and BC)"

# Remove B's real Ethernet link inside its namespace only. A/C must still stream.
docker exec "$b" ip link set dev eth0 down
docker exec "$b" ip -j link show dev eth0 | python3 -c 'import json,sys; assert "UP" not in json.load(sys.stdin)[0]["flags"]'
mkdir "$handoff/isolated" "$handoff/healthy"
start_edge isolated "$a" "$b" 10.252.66.10 10.252.66.11; itx=$tx; irx=$rx
start_edge healthy "$a" "$c" 10.252.66.10 10.252.66.12
finish_edge healthy "$tx" "$rx"
bad_host=0; bad_viewer=0
wait "$itx" || bad_host=$?
wait "$irx" || bad_viewer=$?
cat "$scratch/isolated-host.log" "$scratch/isolated-viewer.log"
[[ "$bad_host" == 1 && "$bad_viewer" == 1 && ! -e "$handoff/isolated/received" && ! -e "$handoff/isolated/verified" ]]
grep -q 'container media test timed out' "$scratch/isolated-host.log"
echo "PASS isolated B cannot receive or fall back; independent A-C session still works"

# Bring back the same link, with no EasyTier daemon restart. This verifies a new session,
# not migration or automatic recovery of the original interrupted WebRTC session.
docker exec "$b" ip link set dev eth0 up
joined=false
for _ in $(seq 1 30); do
  if live_p2p "$a" 10.252.66.11 && live_p2p "$b" 10.252.66.10; then joined=true; break; fi
  sleep 1
done
[[ "$joined" == true ]]
mkdir "$handoff/restored"
start_edge restored "$a" "$b" 10.252.66.10 10.252.66.11
finish_edge restored "$tx" "$rx"
echo "PASS fresh A-B session after link restore, without restarting EasyTier"
