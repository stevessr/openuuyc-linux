# Local overlay pairing probe (Linux development only)

This read-only development tool does not query UU, connect to a remote peer,
start any service, join a mesh, or pair to peers automatically. A future UI
would pass the ID of an already-selected device from the existing device-list
flow, not a session identifier or account token. Leave official connection
handling unchanged. Both endpoints must separately authorize the future
view-only independent session.

Discover active local interfaces, without pinging or scanning the network:

    python3 devtools/overlay_pairing_probe.py --discover

The probe joins exact self IPs from the two locally installed CLI services
to interfaces reported as UP by the kernel. An address on no active
interface, multiple matching interfaces, or ambiguous provider self reports
is not labeled. Provider status is not a proof of the underlying transport
or the remote device's identity.

Test an administrator/operator-confirmed local pairing record by specifying
its path and the exact currently selected device ID:

    python3 devtools/overlay_pairing_probe.py --pairing /path/to/local-pairing.json --selected-device-id=example-uu-device

Example values only (create the record from the two endpoints you control):

    {
      "device_id": "example-uu-device",
      "provider": "tailscale",
      "local_id": "nLocalExample",
      "local_ip": "100.90.0.2",
      "remote_id": "nRemoteExample",
      "remote_ip": "100.90.0.3"
    }

The data source is the system-installed CLI; Tailscale uses the stable `ID`
from `Self` and the peer entry, not display names or rotating map keys.
For `"provider":"easytier"`, IDs are the CLI's current node/peer IDs,
which can change and are not cryptographic identity, and only IPv4 overlay
addresses are supported. An ID or address change invalidates the selected
pair; confirm both sides again. EasyTier targets only its default explicitly
local CLI RPC endpoint; custom endpoints and nonstandard executable paths are
not inferred. Local interface, route, and SDP address comparisons use
canonical IP equality (excluding `tentative`, `dadfailed`, and `deprecated`
local addresses). Only the chosen peer's address is checked with a local
`ip route get` lookup, which sends no network packet. The probe reports the
provider's lower-layer overlay path (`p2p`/`relay(N)` for EasyTier;
`direct`/`relay`/`unknown` for Tailscale) so relayed overlay routes are not
mistaken for direct links.

Note on vendored WebRTC SDP candidates: even with `a=rtcp-mux`, the vendored
`webrtc` crate emits a mirror `component=2` RTCP host candidate alongside
`component=1`. Transport glue targeting this probe's component-1-only
candidate predicate must verify that any locally generated `component=2` line
strictly mirrors an authorized `component=1` host socket and strip it before
sending (see `examples/local_p2p_loopback.rs`).

Fixture test:

    PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s devtools -p test_overlay_pairing_probe.py -v

Before a real session, the two peers must separately authorize and exchange
the full fresh offer/answer (including WebRTC DTLS fingerprints) over a
trusted authenticated channel. Do not authenticate a peer from this JSON
alone. The candidate predicate in the probe is an isolated preflight, not a
full SDP parser or live WebRTC policy. Future transport glue must recheck
live addresses and route, enforce a host-only exact candidate set through
setup, and verify the actual selected ICE pair before starting media. Do
not enable remote keyboard/mouse, clipboard, terminal, or file services in
the first experiment. Validate one real two-device view-only stream before
any multi-peer implementation. Official UU signaling and VIP/grant checks
must remain separate and unchanged.
