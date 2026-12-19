#!/usr/bin/env python3
"""Linux developer proof: select an explicitly approved overlay, read-only."""
from dataclasses import dataclass
import argparse
from ipaddress import ip_address
import json
from pathlib import Path
import re
import selectors
import subprocess
import sys
import time

MAX_JSON = 512 * 1024
TIMEOUT = 3.0
ROOTS = (Path("/usr/bin"), Path("/usr/sbin"))
PROBES = {
    "tailscale": ("tailscale", "status", "--json"),
    "easytier": ("easytier-cli", "--rpc-portal", "127.0.0.1:15888",
                 "--output", "json", "peer", "list"),
}
TOKEN = re.compile(r"[A-Za-z0-9_.:-]{1,128}\Z")
IFNAME = re.compile(r"[A-Za-z0-9_.:-]{1,15}\Z")


class Reject(ValueError):
    """Absent, invalid or ambiguous pairing. Never fall back to another path."""


def token(value):
    if isinstance(value, str) and TOKEN.fullmatch(value):
        return value
    raise Reject("invalid identity")


def address(value):
    if not isinstance(value, str) or "%" in value:
        raise Reject("invalid IP address")
    ip = ip_address(value)
    if ip.is_unspecified or ip.is_multicast or ip.is_loopback or ip.is_link_local:
        raise Reject("non-overlay IP kind")
    if getattr(ip, "ipv4_mapped", None) or ip.is_reserved:
        raise Reject("non-overlay IP kind")
    return ip


def only(items, message):
    items = list(items)
    if len(items) != 1:
        raise Reject(message)
    return items[0]


def obj(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise Reject("duplicate JSON key")
        result[key] = value
    return result


def json_body(data):
    if len(data) > MAX_JSON:
        raise Reject("oversized JSON")
    return json.loads(data, object_pairs_hook=obj)


def trusted_binary(name):
    for root in ROOTS:
        try:
            candidate = (root / name).resolve(strict=True)
            stat = candidate.stat()
        except OSError:
            continue
        if (
            candidate.parent in ROOTS
            and candidate.is_file()
            and stat.st_uid == 0
            and stat.st_mode & 0o111
            and not stat.st_mode & 0o022
        ):
            return candidate
    raise Reject(f"{name} not installed in a trusted system directory")


def read_command(command):
    """Fixed read-only argv, sanitized environment and bounded stdout/time."""
    exe = trusted_binary(command[0])
    deadline = time.monotonic() + TIMEOUT
    with subprocess.Popen(
        (str(exe), *command[1:]),
        stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
        cwd=exe.parent, env={"LANG": "C", "LC_ALL": "C", "PATH": "/usr/bin:/usr/sbin"},
    ) as process:
        try:
            data = bytearray()
            with selectors.DefaultSelector() as sel:
                sel.register(process.stdout, selectors.EVENT_READ)
                while True:
                    remaining = deadline - time.monotonic()
                    if remaining <= 0 or not sel.select(remaining):
                        raise Reject("local status query timed out")
                    block = process.stdout.read1(16384)
                    if not block:
                        break
                    data.extend(block)
                    if len(data) > MAX_JSON:
                        raise Reject("oversized local status")
            if process.wait(timeout=max(0, deadline - time.monotonic())):
                raise Reject("local status unavailable")
            return json_body(data)
        except subprocess.TimeoutExpired as exc:
            raise Reject("local status query timed out") from exc
        finally:
            if process.poll() is None:
                process.kill()


@dataclass(frozen=True)
class ApprovedPairing:
    """An operator-supplied, previously confirmed record; never auto-generated."""
    device_id: str
    provider: str
    local_id: str
    local_ip: str
    remote_id: str
    remote_ip: str


@dataclass(frozen=True)
class Endpoint:
    provider: str
    interface_index: int
    interface: str
    local_ip: str
    remote_ip: str
    overlay_path: str = "unknown"


def aliases(row):
    return {address(a) for a in (row.get("TailscaleIPs") or [])}


def tailscale_candidates(snapshot, pairing, local, remote):
    if snapshot.get("BackendState") != "Running":
        raise Reject("Tailscale is not running")
    node = snapshot.get("Self") or {}
    if node.get("ID") != pairing.local_id or local not in aliases(node):
        raise Reject("local Tailscale identity/IP changed")
    peers = (snapshot.get("Peer") or {}).values()
    # An identical address on multiple rows is ambiguous even if only one row
    # has the requested identity. Likewise reject duplicate stable IDs.
    peer = only(
        [p for p in peers if p.get("ID") == pairing.remote_id or remote in aliases(p)],
        "ambiguous or missing Tailscale peer",
    )
    if (peer.get("ID") != pairing.remote_id or remote not in aliases(peer)
            or peer.get("Online") is not True):
        raise Reject("Tailscale peer identity/address changed or is offline")
    cur_addr = peer.get("CurAddr")
    relay = peer.get("Relay")
    if isinstance(cur_addr, str) and cur_addr.strip():
        return "direct"
    if isinstance(relay, str) and relay.strip():
        return "relay"
    return "unknown"


def easy_instances(snapshot):
    if not isinstance(snapshot, list):
        raise Reject("invalid EasyTier report")
    # Mixed/ambiguous status output is not accepted.
    if all(isinstance(row, dict) and "result" in row for row in snapshot):
        return [row["result"] for row in snapshot]
    if all(isinstance(row, dict) and "cost" in row for row in snapshot):
        return [snapshot]
    raise Reject("invalid EasyTier report")


def easytier_candidates(snapshot, pairing, local, remote):
    if local.version != 4 or remote.version != 4:
        raise Reject("EasyTier pairing probe only supports IPv4 overlay addresses")
    scopes = easy_instances(snapshot)
    scope = only(
        [
            rows for rows in scopes
            if any(row.get("cost") == "Local" and row.get("ipv4") == str(local) for row in rows)
        ],
        "ambiguous or missing EasyTier local address",
    )
    self_row = only([row for row in scope if row.get("cost") == "Local"], "ambiguous EasyTier local identity")
    if self_row.get("id") != pairing.local_id:
        raise Reject("EasyTier local identity changed")
    peer = only(
        [r for r in scope if r.get("cost") != "Local" and
         (r.get("id") == pairing.remote_id or r.get("ipv4") == str(remote))],
        "ambiguous or missing EasyTier peer",
    )
    if peer.get("id") != pairing.remote_id or peer.get("ipv4") != str(remote):
        raise Reject("EasyTier peer identity/address changed")
    cost = peer.get("cost")
    relay = re.fullmatch(r"relay\(([1-9][0-9]{0,8})\)", cost or "") if isinstance(cost, str) else None
    if cost != "p2p" and not (relay and int(relay[1]) > 1):
        raise Reject("EasyTier has no usable route to that peer")
    return cost


def select_endpoint(pairing, selected_device_id, snapshot, interfaces):
    # No provider status string, peer alias, or display hostname can determine
    # a UU ID. The supplied mapping must be explicitly created out-of-band.
    if token(selected_device_id) != token(pairing.device_id):
        raise Reject("the approved pairing belongs to a different UU device")
    if token(pairing.local_id) == token(pairing.remote_id):
        raise Reject("local and remote identities must differ")
    local, remote = address(pairing.local_ip), address(pairing.remote_ip)
    if local == remote or local.version != remote.version:
        raise Reject("local/remote IPs must differ and use the same family")
    if pairing.provider == "tailscale":
        overlay_path = tailscale_candidates(snapshot, pairing, local, remote)
    elif pairing.provider == "easytier":
        overlay_path = easytier_candidates(snapshot, pairing, local, remote)
    else:
        raise Reject("unsupported provider")
    index, name = active_interface(local, interfaces)
    return Endpoint(pairing.provider, index, name, str(local), str(remote), overlay_path)


def same_ip(raw, expected):
    try:
        return address(raw) == expected
    except (ValueError, TypeError):
        return False


def active_interface(local, interfaces):
    interface = only(
        [link for link in interfaces if "UP" in link.get("flags", []) and
         any(same_ip(a.get("local"), local)
             and not a.get("tentative") and not a.get("dadfailed") and not a.get("deprecated")
             and not {"tentative", "dadfailed", "deprecated"}.intersection(a.get("flags", []))
             and a.get("preferred_life_time", 1) not in (0, "0")
             for a in link.get("addr_info", []))],
        "overlay IP is not assigned to exactly one active interface",
    )
    index = interface.get("ifindex")
    name = interface.get("ifname")
    if type(index) is not int or index <= 0 or not isinstance(name, str) or not IFNAME.fullmatch(name):
        raise Reject("invalid active interface")
    return index, name


def discover_adapters(snapshots, interfaces):
    """Join provider self-address reports with active local OS interfaces."""
    candidates = []
    ts = snapshots.get("tailscale") or {}
    if ts.get("BackendState") == "Running":
        for ip in aliases(ts.get("Self") or {}):
            candidates.append(("tailscale", ip))
    if "easytier" in snapshots:
        for scope in easy_instances(snapshots["easytier"]):
            for row in scope:
                if row.get("cost") == "Local" and row.get("ipv4"):
                    candidates.append(("easytier", address(row["ipv4"])))
    found = []
    for provider, ip in candidates:
        if sum(candidate_ip == ip for _, candidate_ip in candidates) != 1:
            continue
        try:
            index, name = active_interface(ip, interfaces)
        except Reject:
            continue
        found.append((provider, index, name))
    return sorted(set(found))


def verify_route(endpoint, routes):
    route = only(routes, "no unique local route for the approved peer")
    expected_local = address(endpoint.local_ip)
    expected_remote = address(endpoint.remote_ip)
    if (not same_ip(route.get("dst"), expected_remote)
            or route.get("dev") != endpoint.interface
            or not same_ip(route.get("from", route.get("prefsrc")), expected_local)
            or route.get("type", "unicast") != "unicast"):
        raise Reject("the approved peer is not routed through the selected overlay interface")
    return endpoint


def verify_remote_candidates(endpoint, sdp):
    """Preflight only. Future WebRTC glue must also verify the nominated pair."""
    if len(sdp) > 32768 or any(line.startswith("m=application") for line in sdp.splitlines()):
        raise Reject("expected a bounded media-only SDP")
    expected_remote = address(endpoint.remote_ip)
    candidates = 0
    for line in sdp.splitlines():
        if not line.startswith("a=candidate:"):
            continue
        fields = line.removeprefix("a=candidate:").split()
        if (len(fields) < 8 or fields[1] != "1" or fields[2].lower() != "udp"
                or not same_ip(fields[4], expected_remote) or fields[6:8] != ["typ", "host"]
                or not fields[5].isascii() or not fields[5].isdecimal()
                or not 1 <= int(fields[5]) <= 65535):
            raise Reject("SDP candidate is outside the approved peer endpoint")
        candidates += 1
    if not 1 <= candidates <= 16:
        raise Reject("missing or excessive candidate count")


def probe_selected(pairing, device_id):
    command = PROBES.get(pairing.provider)
    if command is None:
        raise Reject("unsupported provider")
    snapshot = read_command(command)
    links = read_command(("ip", "-j", "address", "show", "up"))
    endpoint = select_endpoint(pairing, device_id, snapshot, links)
    # Local kernel query for a single explicitly enrolled IP. Sends no packet.
    family = "-6" if ":" in endpoint.remote_ip else "-4"
    routes = read_command(("ip", "-j", family, "route", "get", endpoint.remote_ip,
                           "from", endpoint.local_ip))
    return verify_route(endpoint, routes)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--discover", action="store_true", help="show active locally verified overlay interfaces")
    mode.add_argument("--pairing", type=Path, help="operator-confirmed local JSON record")
    parser.add_argument("--selected-device-id")
    args = parser.parse_args()
    try:
        if args.discover:
            if args.selected_device_id is not None:
                parser.error("--discover does not take a selected device")
            links = read_command(("ip", "-j", "address", "show", "up"))
            snapshots = {}
            for provider, command in PROBES.items():
                try:
                    snapshot = read_command(command)
                    discover_adapters({provider: snapshot}, links)
                    snapshots[provider] = snapshot
                except (OSError, ValueError, AttributeError, TypeError):
                    print(f"{provider}: local status unavailable", file=sys.stderr)
            for provider, index, name in discover_adapters(snapshots, links):
                print(f"{provider}: {name} (ifindex {index})")
            return
        if args.selected_device_id is None:
            parser.error("--pairing requires --selected-device-id")
        with args.pairing.open("rb") as source:
            pairing = ApprovedPairing(**json_body(source.read(MAX_JSON + 1)))
        endpoint = probe_selected(pairing, args.selected_device_id)
    except (OSError, ValueError, KeyError, TypeError, AttributeError) as exc:
        # Do not dump stderr, account/device ID, raw CLI JSON or SDP.
        detail = str(exc) if isinstance(exc, Reject) else "invalid local status or pairing"
        parser.exit(1, f"Pairing not usable: {detail}\n")
    print(
        f"{endpoint.provider}: exact enrolled peer route via {endpoint.interface} verified "
        f"(overlay path: {endpoint.overlay_path}); no network session started"
    )


if __name__ == "__main__":
    main()
